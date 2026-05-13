//! S1 — hotword assembly.
//!
//! Per ADR 0012, the Zipformer-Small decoder prefixes its prefix-search
//! with a small vocabulary of user-specific hotwords assembled per turn.
//! The input to this module is the M2 memory spine: the user's
//! [`PeopleGraph`](mezaam_memory::PeopleGraph) supplies display-handle
//! candidates, and the [`L3UserCache`](mezaam_cache::L3UserCache) is the
//! *other* side of the same loop (cached topic entities become hotwords
//! on the next turn).
//!
//! What lives here is the ASSEMBLY path and the budget enforcement. The
//! sources are injected — a test can plug in a stub provider; production
//! plugs in a provider backed by the real graph.
//!
//! Invariants:
//! * Total hotword count is clamped to [`HotwordBudget::max_total`].
//! * Person handles are **not** plaintext names on the server — they are
//!   client-held aliases (ADR 0008's "display_handle" column). A
//!   production provider resolves ids → handles on-device before the
//!   client calls [`HotwordProvider::hotwords_for`].
//! * This crate does not embed; embeddings that drove the L3 topic list
//!   were computed by the memory spine. We consume the resulting
//!   keyword list as opaque strings.

use std::sync::Arc;

use async_trait::async_trait;
use mezaam_proto::UserId;
use serde::{Deserialize, Serialize};

/// Per-turn budget for the hotword bundle. Enforced by the assembler.
#[derive(Debug, Clone, Copy)]
pub struct HotwordBudget {
    pub max_total: usize,
    /// How many person-handle hotwords to include. Capped at `max_total`.
    pub max_persons: usize,
    /// How many recent-topic hotwords to include.
    pub max_topics: usize,
}

impl Default for HotwordBudget {
    fn default() -> Self {
        Self {
            max_total: 128,
            max_persons: 64,
            max_topics: 32,
        }
    }
}

/// Hotwords assembled for a single turn. Passed to
/// [`crate::StreamingStt::set_hotwords`] before the turn's audio starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotwords {
    /// Flat word list. Duplicates are removed by the assembler. Order is
    /// stable but not meaningful — the decoder treats the set symmetrically.
    pub words: Vec<String>,
    /// Monotonic version stamp that travels with the set. The prefetch
    /// scheduler uses this to detect a stale hotword set after a forget.
    pub memory_version: u64,
}

/// Provides hotword *candidates* sourced from the user's memory spine.
///
/// Implementations do the reads (PeopleGraph, L3 topic list, etc.) and
/// return flat string lists. The assembler turns them into a capped
/// [`Hotwords`] bundle.
#[async_trait]
pub trait HotwordProvider: Send + Sync {
    /// Person-handle candidates for the user, ordered by freshness /
    /// closeness. Empty is legal.
    async fn person_handles(&self, user: UserId) -> Vec<String>;

    /// Topic-entity candidates from the user's recent L3 cache. Empty is
    /// legal; topic-less users are fine.
    async fn recent_topics(&self, user: UserId) -> Vec<String>;

    /// Current monotonic memory version for this user. Carried on the
    /// assembled bundle so downstream layers (prefetch) can detect drift.
    async fn memory_version(&self, user: UserId) -> u64;

    /// Assemble a budgeted [`Hotwords`] bundle. Default implementation
    /// calls the three primitive methods and dedupes under the budget;
    /// custom backends can override for efficiency.
    async fn hotwords_for(&self, user: UserId, budget: HotwordBudget) -> Hotwords {
        let persons = self.person_handles(user).await;
        let topics = self.recent_topics(user).await;
        let ver = self.memory_version(user).await;
        assemble(&persons, &topics, budget, ver)
    }
}

/// [`HotwordProvider`] backed by the M2 memory spine.
///
/// Takes an `Arc<dyn PeopleGraph>` and an `Arc<dyn MemoryStore>` (for the
/// version) and optionally an explicit topic source. Topic-entity
/// extraction from the L3 cache lives in `mezaam_cache` in a follow-up;
/// for now we accept a supplier closure.
pub struct MemoryHotwordProvider {
    people: Arc<dyn mezaam_memory::PeopleGraph>,
    store: Arc<dyn mezaam_memory::MemoryStore>,
    // Topics supplier: returns a fresh list per call. Kept as a trait
    // object rather than a closure so tests can mock it.
    topics: Arc<dyn TopicSource>,
    // Provides display handles for opaque person ids. In production this
    // is the on-device alias table (ADR 0008's "display_handle"). Stubbed
    // to empty here — the server-side variant of this provider never has
    // plaintext handles and returns an empty list; handles are merged by
    // the client when it finalizes the bundle.
    handles: Arc<dyn HandleSource>,
}

impl MemoryHotwordProvider {
    #[must_use]
    pub fn new(
        people: Arc<dyn mezaam_memory::PeopleGraph>,
        store: Arc<dyn mezaam_memory::MemoryStore>,
        topics: Arc<dyn TopicSource>,
        handles: Arc<dyn HandleSource>,
    ) -> Self {
        Self {
            people,
            store,
            topics,
            handles,
        }
    }
}

#[async_trait]
impl HotwordProvider for MemoryHotwordProvider {
    async fn person_handles(&self, user: UserId) -> Vec<String> {
        // Server doesn't know plaintext handles; the HandleSource is
        // expected to resolve them on-device, via `PeopleGraph` for the
        // ordering. Leaving the server-side call here as a no-op read so
        // the contract is visible.
        let _ = self
            .people
            .edges_for(user, mezaam_memory::PersonId::default())
            .await
            .ok();
        self.handles.handles_for(user).await
    }

    async fn recent_topics(&self, user: UserId) -> Vec<String> {
        self.topics.topics_for(user).await
    }

    async fn memory_version(&self, user: UserId) -> u64 {
        self.store.memory_version(user).await.unwrap_or(0)
    }
}

/// Source of short topic-entity strings (from the L3 topic list in
/// production). Kept as a trait so tests can inject deterministic data
/// and the production impl can live in `mezaam_cache` without
/// `core/stt` depending on it.
#[async_trait]
pub trait TopicSource: Send + Sync {
    async fn topics_for(&self, user: UserId) -> Vec<String>;
}

/// Source of display-handle candidates. In production this is the
/// on-device alias table; in tests it is a canned list.
#[async_trait]
pub trait HandleSource: Send + Sync {
    async fn handles_for(&self, user: UserId) -> Vec<String>;
}

/// Pure assembly. Clamps to the budget, dedupes while preserving order.
///
/// Dedup rule: the first appearance wins, across the concatenated
/// (persons, topics) sequence. Persons are listed first because name
/// misrecognitions are the single biggest drop in perceived quality.
#[must_use]
fn assemble(
    persons: &[String],
    topics: &[String],
    budget: HotwordBudget,
    memory_version: u64,
) -> Hotwords {
    let p_cap = persons.len().min(budget.max_persons);
    let t_cap = topics.len().min(budget.max_topics);

    let mut out: Vec<String> = Vec::with_capacity(p_cap + t_cap);
    for s in persons.iter().take(p_cap) {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            out.push(s.clone());
        }
    }
    for s in topics.iter().take(t_cap) {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            out.push(s.clone());
        }
    }
    if out.len() > budget.max_total {
        out.truncate(budget.max_total);
    }
    Hotwords {
        words: out,
        memory_version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubProvider {
        persons: Vec<String>,
        topics: Vec<String>,
        version: u64,
    }

    #[async_trait]
    impl HotwordProvider for StubProvider {
        async fn person_handles(&self, _user: UserId) -> Vec<String> {
            self.persons.clone()
        }
        async fn recent_topics(&self, _user: UserId) -> Vec<String> {
            self.topics.clone()
        }
        async fn memory_version(&self, _user: UserId) -> u64 {
            self.version
        }
    }

    #[tokio::test]
    async fn budget_clamps_persons_and_topics() {
        let p = StubProvider {
            persons: (0..200).map(|i| format!("person{i}")).collect(),
            topics: (0..200).map(|i| format!("topic{i}")).collect(),
            version: 7,
        };
        let hw = p
            .hotwords_for(
                UserId::new(),
                HotwordBudget {
                    max_total: 20,
                    max_persons: 10,
                    max_topics: 10,
                },
            )
            .await;
        assert_eq!(hw.words.len(), 20);
        assert_eq!(hw.memory_version, 7);
        // First 10 should be persons.
        assert!(hw.words[..10].iter().all(|w| w.starts_with("person")));
    }

    #[tokio::test]
    async fn persons_come_before_topics() {
        let p = StubProvider {
            persons: vec!["Kemi".into(), "Ade".into()],
            topics: vec!["Lisbon".into()],
            version: 1,
        };
        let hw = p
            .hotwords_for(UserId::new(), HotwordBudget::default())
            .await;
        assert_eq!(hw.words, vec!["Kemi", "Ade", "Lisbon"]);
    }

    #[tokio::test]
    async fn duplicates_are_removed_case_insensitively() {
        let p = StubProvider {
            persons: vec!["Kemi".into(), "kemi".into(), "KEMI".into()],
            topics: vec!["Kemi".into(), "Lisbon".into()],
            version: 0,
        };
        let hw = p
            .hotwords_for(UserId::new(), HotwordBudget::default())
            .await;
        assert_eq!(hw.words, vec!["Kemi", "Lisbon"]);
    }

    #[tokio::test]
    async fn memory_version_travels_with_bundle() {
        let p = StubProvider {
            persons: vec![],
            topics: vec![],
            version: 42,
        };
        let hw = p
            .hotwords_for(UserId::new(), HotwordBudget::default())
            .await;
        assert!(hw.words.is_empty());
        assert_eq!(hw.memory_version, 42);
    }
}
