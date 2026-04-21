//! Mezaam memory spine — the store that makes retrieval, prefetch, and
//! the L3 user-scoped cache meaningful.
//!
//! **Scope:** M2 ships the traits and an in-memory reference implementation
//! so downstream crates can wire against a real contract. The pgvector +
//! Apache AGE backing ([ADR 0008](../../docs/adr/0008-pgvector-age.md)) lands
//! mid-M2 behind the same trait.
//!
//! **Architectural invariant:** this crate speaks to storage only. It must
//! not import LLM SDKs and must not depend on [`mezaam_router`] — the
//! router depends on us. The fitness function in
//! `.github/workflows/budgets.yml` will fail the build if this invariant
//! is violated.
//!
//! **E2EE invariant:** [`MemoryStore::capture`] only accepts
//! [`MemoryNote`]s whose `redacted` flag is true, meaning redaction
//! ([ADR 0010](../../docs/adr/0010-ondevice-pii-redaction.md)) has run on
//! the client. The server never sees plaintext — `content_ciphertext` is
//! opaque bytes and `embedding` was computed on-device over the redacted
//! plaintext.

pub mod embedder;
pub mod graph;
pub mod redaction;
pub mod store;
pub mod types;

pub use embedder::{Embedder, NoopEmbedder};
pub use graph::{
    InMemoryPeopleGraph, NoopPeopleGraph, PeopleGraph, PersonEdge, PersonId, ALLOWED_EDGE_KINDS,
};
pub use redaction::{check as check_redaction, RedactionCheck};
pub use store::{InMemoryStore, MemoryStore};
pub use types::{
    Embedding, ForgetReceipt, ForgetScope, MemoryId, MemoryNote, MemorySnippet,
    RetrievalQuery,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("capture rejected: note was not marked redacted (ADR 0010)")]
    NotRedacted,
    #[error("capture rejected: ciphertext too small ({0} bytes)")]
    SuspiciousCiphertext(usize),
    #[error("capture rejected: embedding dimension {0}, expected {1}")]
    WrongEmbeddingDim(usize, usize),
    #[error("capture rejected: embedding not L2-normalized (ADR 0009)")]
    EmbeddingNotNormalized,
    #[error("capture rejected: label looks like PII: {0}")]
    LabelLooksLikePII(String),
    #[error("storage backend failure: {0}")]
    Backend(String),
    #[error("not found")]
    NotFound,
}

impl MemoryError {
    /// Convert a [`RedactionCheck`] outcome into the matching error variant.
    /// `Ok` has no error variant; callers should branch on `is_ok` first.
    #[must_use]
    pub fn from_redaction(rc: RedactionCheck) -> Option<Self> {
        match rc {
            RedactionCheck::Ok => None,
            RedactionCheck::NotMarkedRedacted => Some(Self::NotRedacted),
            RedactionCheck::SuspiciousCiphertext => Some(Self::SuspiciousCiphertext(0)),
            RedactionCheck::WrongEmbeddingDim => {
                Some(Self::WrongEmbeddingDim(0, crate::types::Embedding::DIM))
            }
            RedactionCheck::EmbeddingNotNormalized => Some(Self::EmbeddingNotNormalized),
            RedactionCheck::LabelLooksLikePII { offending_label } => {
                Some(Self::LabelLooksLikePII(offending_label))
            }
        }
    }
}

pub type Result<T> = std::result::Result<T, MemoryError>;
