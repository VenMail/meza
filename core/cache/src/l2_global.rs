//! L2 — global (cross-user) semantic cache.
//!
//! Strictly allowlisted non-personal utterances only. Populated offline,
//! never from a live turn. See `docs/02-cache-architecture.md` for the
//! allowlist policy. Implementations must enforce the allowlist at write
//! time with a PII classifier.
//!
//! Production backend: pgvector with a `bge-small` embedding, threshold
//! ≥0.93. M1 ships a no-op implementation so the router compiles and the
//! full ladder can be exercised; real backend lands later in M1/M2.

use async_trait::async_trait;
use mezaam_proto::TurnResponse;

#[async_trait]
pub trait L2GlobalCache: Send + Sync {
    /// Look up a semantically-similar allowlisted response.
    /// Returns `None` if no match above the similarity threshold.
    async fn lookup(&self, normalized_text: &str) -> Option<TurnResponse>;
}

/// Placeholder implementation — always misses. Safe default.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopL2;

#[async_trait]
impl L2GlobalCache for NoopL2 {
    async fn lookup(&self, _normalized_text: &str) -> Option<TurnResponse> {
        None
    }
}
