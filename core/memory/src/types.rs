//! Shared types for the memory spine.

use mezaam_proto::UserId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Opaque memory identifier. Stable across devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryId(pub Uuid);

impl MemoryId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for MemoryId {
    fn default() -> Self {
        Self::new()
    }
}

/// A 384-dim vector from `bge-small-en-v1.5` (ADR 0009). L2-normalized.
///
/// Stored inline in the DB via pgvector. The embedder's version label
/// travels with the note so rolling-upgrade migrations can tell which
/// vectors need re-embedding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Embedding {
    pub values: Vec<f32>,
    pub model_version: String,
}

impl Embedding {
    pub const DIM: usize = 384;
}

/// A note being captured by [`crate::MemoryStore::capture`].
///
/// The server never sees plaintext — `content_ciphertext` is opaque and
/// `embedding` was computed on-device over redacted text only.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryNote {
    /// XChaCha20-Poly1305 ciphertext of the redacted plaintext, wrapped
    /// with the user's key in Secure Enclave / Android Keystore.
    pub content_ciphertext: Vec<u8>,
    /// Nonce used for `content_ciphertext`. 24 bytes.
    pub content_nonce: [u8; 24],
    /// Embedding of the *redacted* plaintext. Required invariant.
    pub embedding: Embedding,
    /// Set by the on-device pipeline — asserts that the redaction pipeline
    /// ran and that `embedding` was produced over redacted text (ADR 0010).
    pub redacted: bool,
    /// Optional non-PII labels ("trip", "birthday"), each verified against
    /// the redaction allowlist on-device before being sent.
    pub labels: Vec<String>,
}

/// A retrieved snippet, ready for the companion's prompt-assembly step.
///
/// `content_ciphertext` is decrypted on-device by the client before being
/// read. Servers must never decrypt it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySnippet {
    pub memory_id: MemoryId,
    pub content_ciphertext: Vec<u8>,
    pub content_nonce: [u8; 24],
    pub labels: Vec<String>,
    /// Distance score from the query (lower is closer; cosine distance).
    pub score: f32,
}

/// Search parameters for [`crate::MemoryStore::retrieve`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetrievalQuery {
    /// Query embedding, computed on-device over a (redacted) query text.
    pub query_embedding: Embedding,
    /// Maximum number of results. Clamped to 12 server-side (budget).
    pub top_k: usize,
    /// Optional label filter (AND semantics).
    pub labels: Vec<String>,
}

impl RetrievalQuery {
    pub const MAX_TOP_K: usize = 12;
}

/// Scope for [`crate::MemoryStore::forget`]. "Forget is first-class" —
/// every scope is synchronous, every scope purges the L3 cache too.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgetScope {
    /// A specific memory.
    Memory(MemoryId),
    /// All memories with a given label.
    Label(String),
    /// Everything captured in the last N minutes. `Meza, forget the last 5 minutes`.
    RecentMinutes(u32),
    /// Every memory a user ever captured. Hard delete including embeddings.
    EverythingForUser(UserId),
}

/// Receipt returned by forget. Deliberately does NOT surface byte counts —
/// see brief §10. Used internally for cache invalidation and OTel; the UI
/// should render a single plain-language line, never these numbers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForgetReceipt {
    pub memories_purged: u64,
    pub embeddings_purged: u64,
    pub cache_rows_purged: u64,
    /// Opaque memory-version bump that callers should propagate to
    /// [`mezaam_proto::TurnRequest::memory_version`] so the L3 cache
    /// rejects any read keyed under the prior version.
    pub new_memory_version: u64,
}
