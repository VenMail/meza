//! [`Embedder`] trait + no-op stub.
//!
//! The real embedder runs **on device** (ADR 0009: bge-small-en-v1.5 INT8)
//! so that the server never sees plaintext. This trait exists here only so
//! server-side tests and the M2 dev gateway can simulate the client's
//! behavior end-to-end. Production code paths on the server MUST NOT call
//! an embedder — they receive `Embedding` values inside `MemoryNote` from
//! the client, already computed over redacted text.

use async_trait::async_trait;

use crate::types::Embedding;
use crate::Result;

/// Produces [`Embedding`]s from redacted text.
///
/// Server-side implementations are **test-only**. The production embedder
/// lives in the Flutter/Rust-bridge client bundle.
#[async_trait]
pub trait Embedder: Send + Sync {
    /// Model version label that will be stamped onto every embedding this
    /// embedder produces. Travels with the note so rolling migrations can
    /// tell which vectors need re-embedding.
    fn model_version(&self) -> &str;

    /// Embed a single redacted string. Input must already have run through
    /// the redaction pipeline (ADR 0010); this trait does not enforce that
    /// invariant — the caller does.
    async fn embed(&self, redacted_text: &str) -> Result<Embedding>;
}

/// A deterministic no-op embedder for tests. Produces a fixed-length
/// zero vector tagged `"noop"`. Never use in production — the router
/// and store would happily index garbage.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopEmbedder;

impl NoopEmbedder {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Embedder for NoopEmbedder {
    #[allow(clippy::unnecessary_literal_bound)] // trait signature fixes the lifetime
    fn model_version(&self) -> &str {
        "noop"
    }

    async fn embed(&self, _redacted_text: &str) -> Result<Embedding> {
        Ok(Embedding {
            values: vec![0.0; Embedding::DIM],
            model_version: "noop".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn noop_embedder_returns_fixed_dim_vector() {
        let e = NoopEmbedder::new();
        let v = e.embed("hello").await.unwrap();
        assert_eq!(v.values.len(), Embedding::DIM);
        assert_eq!(v.model_version, "noop");
    }
}
