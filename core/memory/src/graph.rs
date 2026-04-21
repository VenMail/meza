//! [`PeopleGraph`] trait + in-memory reference implementation.
//!
//! The people graph tracks *relationships between entities mentioned in
//! memories* (ADR 0008: Apache AGE over Postgres). It is strictly
//! **non-PII** — nodes are opaque person-ids minted on-device, edges
//! carry relationship *kinds* (`"partner"`, `"coworker"`), never names
//! or contact details.
//!
//! This crate ships the trait and an **in-memory reference
//! implementation** that is feature-complete for the gateway, the dev
//! harnesses, and tests. The AGE-backed implementation drops in behind
//! the same trait at deployment time without changing any caller.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use mezaam_proto::UserId;

/// Opaque person identifier. Minted on-device; stable across devices for
/// the same user. Carries no PII — the client holds the name↔id map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PersonId(pub Uuid);

impl PersonId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for PersonId {
    fn default() -> Self {
        Self::new()
    }
}

/// Allowlist of relationship `kind` strings the server will accept. The
/// allowlist is primarily enforced on-device; this is defense-in-depth.
/// Additions require an ADR.
pub const ALLOWED_EDGE_KINDS: &[&str] = &[
    "partner", "spouse", "parent", "child", "sibling",
    "friend", "close_friend", "coworker", "mentor", "mentee",
    "neighbor", "relative", "acquaintance",
];

/// A directed edge between two people.
///
/// `kind` is drawn from [`ALLOWED_EDGE_KINDS`] and checked at upsert
/// time. The server treats it as an opaque short string — it is NOT PII,
/// but it must pass the allowlist so freeform text cannot leak upward.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonEdge {
    pub from: PersonId,
    pub to: PersonId,
    pub kind: String,
    /// Edge strength in [0.0, 1.0]. NULL = unspecified. M4 populates this
    /// from the closeness scorer; M2 accepts it as metadata.
    #[serde(default)]
    pub strength: Option<f32>,
}

/// Trait for the people-graph backend. See ADR 0008 for the AGE design.
#[async_trait]
pub trait PeopleGraph: Send + Sync {
    /// Idempotent upsert. Re-upserting the same `(from, to, kind)` triple
    /// is a no-op; strength is overwritten.
    async fn upsert_edge(&self, user: UserId, edge: PersonEdge) -> Result<()>;

    /// Fetch all edges where `person` is either endpoint.
    async fn edges_for(&self, user: UserId, person: PersonId) -> Result<Vec<PersonEdge>>;

    /// Neighbors up to N hops. Returns deduped person ids (excluding the
    /// source). `hops = 0` returns empty; `hops = 1` returns direct
    /// edges; higher does a breadth-first walk.
    async fn neighbors(
        &self,
        user: UserId,
        person: PersonId,
        hops: u8,
    ) -> Result<Vec<PersonId>>;

    /// Hard-delete every node and edge for this user. Called by the
    /// forget pipeline when the user asks to forget everything.
    async fn forget_user(&self, user: UserId) -> Result<()>;
}

/// In-memory reference implementation. Production swaps to Apache AGE
/// behind the same trait.
#[derive(Default)]
pub struct InMemoryPeopleGraph {
    inner: Arc<RwLock<HashMap<UserId, Vec<PersonEdge>>>>,
}

impl InMemoryPeopleGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Count edges for a user (tests + diagnostics).
    #[must_use]
    pub fn edge_count(&self, user: UserId) -> usize {
        self.inner.read().get(&user).map_or(0, Vec::len)
    }
}

#[async_trait]
impl PeopleGraph for InMemoryPeopleGraph {
    async fn upsert_edge(&self, user: UserId, edge: PersonEdge) -> Result<()> {
        if !ALLOWED_EDGE_KINDS.iter().any(|k| *k == edge.kind) {
            return Err(crate::MemoryError::Backend(format!(
                "edge kind not in allowlist: {}",
                edge.kind
            )));
        }
        if edge.from == edge.to {
            return Err(crate::MemoryError::Backend(
                "self-edge not allowed".into(),
            ));
        }
        if let Some(s) = edge.strength {
            if !(0.0..=1.0).contains(&s) {
                return Err(crate::MemoryError::Backend(format!(
                    "strength {s} out of [0,1]"
                )));
            }
        }

        let mut guard = self.inner.write();
        let bucket = guard.entry(user).or_default();
        // Idempotent: match on (from, to, kind).
        if let Some(existing) = bucket
            .iter_mut()
            .find(|e| e.from == edge.from && e.to == edge.to && e.kind == edge.kind)
        {
            existing.strength = edge.strength;
        } else {
            bucket.push(edge);
        }
        Ok(())
    }

    async fn edges_for(&self, user: UserId, person: PersonId) -> Result<Vec<PersonEdge>> {
        let guard = self.inner.read();
        let Some(bucket) = guard.get(&user) else {
            return Ok(vec![]);
        };
        Ok(bucket
            .iter()
            .filter(|e| e.from == person || e.to == person)
            .cloned()
            .collect())
    }

    async fn neighbors(
        &self,
        user: UserId,
        person: PersonId,
        hops: u8,
    ) -> Result<Vec<PersonId>> {
        if hops == 0 {
            return Ok(vec![]);
        }
        let guard = self.inner.read();
        let Some(bucket) = guard.get(&user) else {
            return Ok(vec![]);
        };

        let mut visited: HashSet<PersonId> = HashSet::new();
        visited.insert(person);
        let mut frontier: Vec<PersonId> = vec![person];

        for _ in 0..hops {
            let mut next: Vec<PersonId> = Vec::new();
            for cur in &frontier {
                for e in bucket {
                    let other = if e.from == *cur {
                        Some(e.to)
                    } else if e.to == *cur {
                        Some(e.from)
                    } else {
                        None
                    };
                    if let Some(o) = other {
                        if visited.insert(o) {
                            next.push(o);
                        }
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }

        visited.remove(&person);
        Ok(visited.into_iter().collect())
    }

    async fn forget_user(&self, user: UserId) -> Result<()> {
        self.inner.write().remove(&user);
        Ok(())
    }
}

/// Always-empty graph. Kept for tests that want a guaranteed miss.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPeopleGraph;

impl NoopPeopleGraph {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl PeopleGraph for NoopPeopleGraph {
    async fn upsert_edge(&self, _user: UserId, _edge: PersonEdge) -> Result<()> {
        Ok(())
    }
    async fn edges_for(&self, _user: UserId, _person: PersonId) -> Result<Vec<PersonEdge>> {
        Ok(vec![])
    }
    async fn neighbors(
        &self,
        _user: UserId,
        _person: PersonId,
        _hops: u8,
    ) -> Result<Vec<PersonId>> {
        Ok(vec![])
    }
    async fn forget_user(&self, _user: UserId) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(a: PersonId, b: PersonId, kind: &str) -> PersonEdge {
        PersonEdge {
            from: a,
            to: b,
            kind: kind.into(),
            strength: Some(0.5),
        }
    }

    #[tokio::test]
    async fn upsert_and_fetch_edges_for_person() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        g.upsert_edge(user, edge(a, b, "friend")).await.unwrap();
        let edges = g.edges_for(user, a).await.unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].kind, "friend");
    }

    #[tokio::test]
    async fn upsert_rejects_disallowed_kind() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        let err = g
            .upsert_edge(user, edge(a, b, "soulmate"))
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("allowlist"));
    }

    #[tokio::test]
    async fn upsert_is_idempotent_on_kind_triple() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        g.upsert_edge(user, edge(a, b, "friend")).await.unwrap();
        g.upsert_edge(user, edge(a, b, "friend")).await.unwrap();
        assert_eq!(g.edge_count(user), 1);
    }

    #[tokio::test]
    async fn self_edge_rejected() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let err = g.upsert_edge(user, edge(a, a, "friend")).await.unwrap_err();
        assert!(format!("{err}").contains("self-edge"));
    }

    #[tokio::test]
    async fn strength_out_of_range_rejected() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        let mut e = edge(a, b, "friend");
        e.strength = Some(1.5);
        assert!(g.upsert_edge(user, e).await.is_err());
    }

    #[tokio::test]
    async fn neighbors_breadth_first() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        let c = PersonId::new();
        let d = PersonId::new();
        g.upsert_edge(user, edge(a, b, "friend")).await.unwrap();
        g.upsert_edge(user, edge(b, c, "coworker")).await.unwrap();
        g.upsert_edge(user, edge(c, d, "friend")).await.unwrap();

        let one_hop = g.neighbors(user, a, 1).await.unwrap();
        assert_eq!(one_hop, vec![b]);

        let two_hop: HashSet<_> = g.neighbors(user, a, 2).await.unwrap().into_iter().collect();
        assert_eq!(two_hop, HashSet::from([b, c]));

        let three_hop: HashSet<_> = g
            .neighbors(user, a, 3)
            .await
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(three_hop, HashSet::from([b, c, d]));
    }

    #[tokio::test]
    async fn zero_hop_is_empty() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        g.upsert_edge(user, edge(a, b, "friend")).await.unwrap();
        assert!(g.neighbors(user, a, 0).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn forget_user_empties_graph() {
        let g = InMemoryPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        g.upsert_edge(user, edge(a, b, "friend")).await.unwrap();
        g.forget_user(user).await.unwrap();
        assert_eq!(g.edge_count(user), 0);
        assert!(g.edges_for(user, a).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn per_user_isolation() {
        let g = InMemoryPeopleGraph::new();
        let alice = UserId::new();
        let bob = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        g.upsert_edge(alice, edge(a, b, "friend")).await.unwrap();
        assert_eq!(g.edge_count(alice), 1);
        assert_eq!(g.edge_count(bob), 0);
    }

    #[tokio::test]
    async fn noop_still_works_for_tests_that_want_empty() {
        let g = NoopPeopleGraph::new();
        let user = UserId::new();
        let a = PersonId::new();
        let b = PersonId::new();
        g.upsert_edge(
            user,
            PersonEdge {
                from: a,
                to: b,
                kind: "friend".into(),
                strength: None,
            },
        )
        .await
        .unwrap();
        assert!(g.edges_for(user, a).await.unwrap().is_empty());
    }
}
