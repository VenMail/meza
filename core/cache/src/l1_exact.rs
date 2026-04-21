//! L1 — exact-match KV cache.
//!
//! Keyed on `blake3(user_id || normalized_text || context_window_hash)`.
//! Production uses Redis; M1 ships an in-memory implementation for tests
//! and local dev. Both implement the [`L1ExactCache`] trait so the router
//! is agnostic.
//!
//! See `docs/02-cache-architecture.md`.

use async_trait::async_trait;
use mezaam_proto::{TurnRequest, TurnResponse, UserId};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;

#[async_trait]
pub trait L1ExactCache: Send + Sync {
    async fn get(&self, key: &str) -> Option<TurnResponse>;
    async fn put(&self, key: String, value: TurnResponse);
    /// Invalidate all entries for a user. Called on `forget` commands.
    async fn purge_user(&self, user: UserId);
}

/// Stable cache key for L1. Exposed so tests and L3 can share the derivation.
#[must_use]
pub fn l1_key(req: &TurnRequest) -> String {
    let mut h = blake3::Hasher::new();
    h.update(req.user_id.0.as_bytes());
    h.update(b"\0");
    h.update(req.text.as_bytes());
    h.update(b"\0");
    h.update(req.context_window_hash.as_bytes());
    h.finalize().to_hex().to_string()
}

#[derive(Default, Clone)]
pub struct InMemoryExactCache {
    // Map key -> (user, response). Tracking user enables purge-by-user.
    inner: Arc<RwLock<HashMap<String, (UserId, TurnResponse)>>>,
}

impl InMemoryExactCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Internal helper to tag a put with the user for later purge. Router uses
    /// this variant; the trait put is kept minimal for future Redis swap.
    #[allow(clippy::unused_async)] // matches the async signature used by real Redis-backed impls
    pub async fn put_with_user(&self, key: String, user: UserId, value: TurnResponse) {
        let mut g = self.inner.write();
        g.insert(key, (user, value));
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.read().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.read().is_empty()
    }
}

#[async_trait]
impl L1ExactCache for InMemoryExactCache {
    async fn get(&self, key: &str) -> Option<TurnResponse> {
        self.inner.read().get(key).map(|(_, v)| v.clone())
    }

    async fn put(&self, key: String, value: TurnResponse) {
        // Default put has no user attribution; callers who want purge-by-user
        // should use `put_with_user`.
        let mut g = self.inner.write();
        g.insert(key, (UserId::new(), value));
    }

    async fn purge_user(&self, user: UserId) {
        let mut g = self.inner.write();
        g.retain(|_, (u, _)| *u != user);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_proto::{LayerHit, TokenCounts};

    fn fake_response() -> TurnResponse {
        TurnResponse {
            text: "hello there".into(),
            layer_hit: LayerHit::L5Fast,
            cost_usd: 0.0001,
            tokens: Some(TokenCounts {
                input: 10,
                output: 5,
            }),
            provider: Some("mock".into()),
            memory_version: None,
        }
    }

    #[tokio::test]
    async fn put_then_get_hits() {
        let cache = InMemoryExactCache::new();
        let user = UserId::new();
        let req = TurnRequest {
            user_id: user,
            text: "hi".into(),
            context_window_hash: String::new(),
            memory_version: 0,
        };
        let key = l1_key(&req);
        cache
            .put_with_user(key.clone(), user, fake_response())
            .await;
        let got = cache.get(&key).await.expect("hit");
        assert_eq!(got.text, "hello there");
    }

    #[tokio::test]
    async fn purge_user_drops_only_that_users_entries() {
        let cache = InMemoryExactCache::new();
        let alice = UserId::new();
        let bob = UserId::new();
        let req_a = TurnRequest {
            user_id: alice,
            text: "hi".into(),
            context_window_hash: String::new(),
            memory_version: 0,
        };
        let req_b = TurnRequest {
            user_id: bob,
            ..req_a.clone()
        };
        cache
            .put_with_user(l1_key(&req_a), alice, fake_response())
            .await;
        cache
            .put_with_user(l1_key(&req_b), bob, fake_response())
            .await;
        cache.purge_user(alice).await;
        assert!(cache.get(&l1_key(&req_a)).await.is_none());
        assert!(cache.get(&l1_key(&req_b)).await.is_some());
    }

    #[test]
    fn key_is_deterministic_and_context_sensitive() {
        let user = UserId::new();
        let req1 = TurnRequest {
            user_id: user,
            text: "hi".into(),
            context_window_hash: "ctx-a".into(),
            memory_version: 0,
        };
        let req2 = TurnRequest {
            user_id: user,
            text: "hi".into(),
            context_window_hash: "ctx-b".into(),
            memory_version: 0,
        };
        assert_eq!(l1_key(&req1), l1_key(&req1));
        assert_ne!(l1_key(&req1), l1_key(&req2));
    }
}
