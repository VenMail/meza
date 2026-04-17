//! L3 — user-scoped semantic cache.
//!
//! Per-user namespace. Every entry stores the `memory_version` it was written
//! at; reads compare against the current version and treat mismatch as a miss.
//! Tag-based invalidation purges affected rows on memory writes.
//!
//! Production backend: pgvector, per-user namespace, threshold ≥0.90.
//! M1 ships a no-op so the router compiles; real backend lands later.

use async_trait::async_trait;
use mezaam_proto::{TurnResponse, UserId};

#[async_trait]
pub trait L3UserCache: Send + Sync {
    /// Look up a user-scoped semantically-similar response.
    ///
    /// Implementations MUST reject entries whose stored `memory_version`
    /// does not match `current_memory_version`.
    async fn lookup(
        &self,
        user: UserId,
        normalized_text: &str,
        current_memory_version: u64,
    ) -> Option<TurnResponse>;
}

/// Placeholder implementation — always misses. Safe default.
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
}
