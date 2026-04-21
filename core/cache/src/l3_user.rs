//! L3 — user-scoped semantic cache.
//!
//! Per-user namespace. Every entry stores the `memory_version` it was
//! written at; reads compare against the current version and treat a
//! mismatch as a miss. TTL expiry layered on top keeps the cache fresh
//! on the long-tail.
//!
//! See `docs/02-cache-architecture.md` (L3) — threshold ≥ 0.90, per-user
//! namespace, `memory_version` validation, tag-based invalidation on
//! forget.
//!
//! Production backend: pgvector, per-user namespace. This crate ships
//! the trait and an **in-memory reference implementation** that enforces
//! every invariant — not a no-op. The pgvector impl drops in behind the
//! same trait without changing any caller.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use mezaam_proto::{TurnResponse, UserId};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::l2_global::pseudo_embedding;

/// Cosine-similarity threshold for L3 hits (docs/02-cache-architecture.md).
pub const L3_HIT_THRESHOLD: f32 = 0.90;

/// Default per-entry TTL. Long enough that useful repeat-queries hit,
/// short enough that stale caches don't linger past a user's behavior
/// change. Tunable at build time.
pub const L3_DEFAULT_TTL: Duration = Duration::from_secs(60 * 60 * 24); // 24h

#[async_trait]
pub trait L3UserCache: Send + Sync {
    /// Look up a user-scoped semantically-similar response.
    ///
    /// Implementations MUST reject entries whose stored `memory_version`
    /// does not match `current_memory_version`, and MUST NOT return
    /// entries past their TTL.
    async fn lookup(
        &self,
        user: UserId,
        normalized_text: &str,
        current_memory_version: u64,
    ) -> Option<TurnResponse>;

    /// Insert a response for this user. Called by the router on a
    /// successful L5 turn when the intent is cacheable.
    async fn put(
        &self,
        user: UserId,
        normalized_text: &str,
        response: TurnResponse,
        memory_version: u64,
    );

    /// Purge all entries for the user. Called on `forget`.
    async fn purge_user(&self, user: UserId);
}

/// An entry in the L3 cache.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct L3Entry {
    pub normalized_text: String,
    pub embedding: Vec<f32>,
    pub response: TurnResponse,
    /// The user's memory version at write time. Reads reject mismatches.
    pub memory_version: u64,
    /// Seconds-since-epoch when this entry expires.
    pub expires_at_unix: u64,
}

/// In-memory reference implementation. Production swaps to pgvector
/// behind the same trait.
pub struct InMemoryL3Cache {
    ttl: Duration,
    inner: Arc<RwLock<HashMap<UserId, Vec<L3Entry>>>>,
}

impl Default for InMemoryL3Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryL3Cache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            ttl: L3_DEFAULT_TTL,
            inner: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    #[must_use]
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            inner: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.read().values().map(Vec::len).sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.read().values().all(Vec::is_empty)
    }

    fn now_unix() -> u64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}

#[async_trait]
impl L3UserCache for InMemoryL3Cache {
    async fn lookup(
        &self,
        user: UserId,
        normalized_text: &str,
        current_memory_version: u64,
    ) -> Option<TurnResponse> {
        if normalized_text.is_empty() {
            return None;
        }
        let now = Self::now_unix();
        let query = pseudo_embedding(normalized_text);

        let guard = self.inner.read();
        let bucket = guard.get(&user)?;

        let mut best: Option<(f32, &L3Entry)> = None;
        for e in bucket {
            // Reject entries at a stale memory_version — docs/02-cache-*.
            if e.memory_version != current_memory_version {
                continue;
            }
            // Reject expired entries.
            if e.expires_at_unix <= now {
                continue;
            }
            let sim = cosine(&query, &e.embedding);
            if sim >= L3_HIT_THRESHOLD && best.map_or(true, |(b, _)| sim > b) {
                best = Some((sim, e));
            }
        }
        best.map(|(_, e)| {
            let mut r = e.response.clone();
            // Stamp current version on the cloned response so the caller
            // propagates it to the client.
            r.memory_version = Some(current_memory_version);
            r
        })
    }

    async fn put(
        &self,
        user: UserId,
        normalized_text: &str,
        response: TurnResponse,
        memory_version: u64,
    ) {
        if normalized_text.is_empty() {
            return;
        }
        let entry = L3Entry {
            normalized_text: normalized_text.to_string(),
            embedding: pseudo_embedding(normalized_text),
            response,
            memory_version,
            expires_at_unix: Self::now_unix().saturating_add(self.ttl.as_secs()),
        };
        let mut guard = self.inner.write();
        let bucket = guard.entry(user).or_default();
        // Idempotent insert: if we already have an entry for this exact
        // text at this version, replace it (freshens TTL).
        if let Some(existing) = bucket
            .iter_mut()
            .find(|e| e.normalized_text == entry.normalized_text && e.memory_version == entry.memory_version)
        {
            *existing = entry;
        } else {
            bucket.push(entry);
        }
    }

    async fn purge_user(&self, user: UserId) {
        self.inner.write().remove(&user);
    }
}

// --- Legacy alias -------------------------------------------------------

/// Always-miss L3 implementation. Kept for tests that deliberately want
/// a deterministic miss (e.g. "verify L5 takes over when the user-scoped
/// cache is cold").
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopL3;

#[async_trait]
impl L3UserCache for NoopL3 {
    async fn lookup(
        &self,
        _user: UserId,
        _normalized_text: &str,
        _current_memory_version: u64,
    ) -> Option<TurnResponse> {
        None
    }

    async fn put(
        &self,
        _user: UserId,
        _normalized_text: &str,
        _response: TurnResponse,
        _memory_version: u64,
    ) {
    }

    async fn purge_user(&self, _user: UserId) {}
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    for i in 0..a.len() {
        dot += a[i] * b[i];
    }
    dot
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_proto::LayerHit;

    fn canned(text: &str) -> TurnResponse {
        TurnResponse {
            text: text.to_string(),
            layer_hit: LayerHit::L5Fast,
            cost_usd: 0.001,
            tokens: None,
            provider: Some("mock".into()),
            memory_version: None,
        }
    }

    #[tokio::test]
    async fn put_then_lookup_hits_within_same_version() {
        let c = InMemoryL3Cache::new();
        let user = UserId::new();
        c.put(user, "hello world", canned("hi"), 5).await;
        let hit = c.lookup(user, "hello world", 5).await;
        assert!(hit.is_some());
        let r = hit.unwrap();
        assert_eq!(r.text, "hi");
        // Memory version stamped on the returned response.
        assert_eq!(r.memory_version, Some(5));
    }

    #[tokio::test]
    async fn version_mismatch_misses() {
        let c = InMemoryL3Cache::new();
        let user = UserId::new();
        c.put(user, "hello", canned("hi"), 5).await;
        // A bump to version 6 invalidates the entry without touching it.
        assert!(c.lookup(user, "hello", 6).await.is_none());
    }

    #[tokio::test]
    async fn per_user_isolation() {
        let c = InMemoryL3Cache::new();
        let alice = UserId::new();
        let bob = UserId::new();
        c.put(alice, "hello", canned("hi-alice"), 1).await;
        assert!(c.lookup(alice, "hello", 1).await.is_some());
        // Bob at the same version must not see alice's entry.
        assert!(c.lookup(bob, "hello", 1).await.is_none());
    }

    #[tokio::test]
    async fn purge_user_empties_bucket() {
        let c = InMemoryL3Cache::new();
        let user = UserId::new();
        c.put(user, "hi", canned("h"), 1).await;
        c.purge_user(user).await;
        assert!(c.lookup(user, "hi", 1).await.is_none());
    }

    #[tokio::test]
    async fn expired_entry_misses() {
        let c = InMemoryL3Cache::with_ttl(Duration::from_secs(0));
        let user = UserId::new();
        c.put(user, "hi", canned("h"), 1).await;
        // TTL = 0 means the entry is already expired at insertion time.
        assert!(c.lookup(user, "hi", 1).await.is_none());
    }

    #[tokio::test]
    async fn noop_misses_and_accepts_put_silently() {
        let n = NoopL3;
        let user = UserId::new();
        n.put(user, "hi", canned("h"), 1).await; // no panic
        assert!(n.lookup(user, "hi", 1).await.is_none());
        n.purge_user(user).await;
    }

    #[tokio::test]
    async fn idempotent_put_replaces_entry() {
        let c = InMemoryL3Cache::new();
        let user = UserId::new();
        c.put(user, "hi", canned("first"), 1).await;
        c.put(user, "hi", canned("second"), 1).await;
        assert_eq!(c.len(), 1);
        let r = c.lookup(user, "hi", 1).await.unwrap();
        assert_eq!(r.text, "second");
    }
}
