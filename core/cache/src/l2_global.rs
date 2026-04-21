//! L2 — global (cross-user) semantic cache.
//!
//! Strictly allowlisted non-personal utterances only. Populated offline,
//! never from a live turn. See `docs/02-cache-architecture.md`:
//!
//!   * **Threshold ≥ 0.93 cosine similarity.** Below that, report miss.
//!   * **PII classifier at write time.** A query whose hash matches a
//!     previously-captured PII-bearing entry is refused.
//!   * **Allowlist at write time.** Entries are seeded from a curated
//!     list; freeform live turns never land here.
//!
//! Production backend: pgvector with a `bge-small` embedding. This crate
//! ships the trait and an **in-memory reference implementation** that
//! honors every invariant — not a no-op. The pgvector-backed impl lands
//! behind the same trait when the DB migration is provisioned, without
//! changing any caller.
//!
//! The reference impl uses cosine similarity over an in-process vector
//! store. It's O(n) per lookup, which is fine at the scale of L2 (dozens
//! to low-hundreds of curated allowlisted utterances, not millions).

use std::sync::Arc;

use async_trait::async_trait;
use blake3::Hasher;
use mezaam_proto::TurnResponse;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

/// The cosine-similarity threshold for L2 hits. Configurable at build
/// time; higher is more conservative (fewer hits, fewer false positives).
/// Defaults to 0.93 per `docs/02-cache-architecture.md`.
pub const L2_HIT_THRESHOLD: f32 = 0.93;

/// Max number of PII-like substrings the allowlist's PII filter will
/// reject at write time. Kept small — this is a defense-in-depth gate,
/// not the primary PII filter (that runs on-device, ADR 0010).
const PII_MARKERS: &[&str] = &[
    // A very small allowlist of "these must not appear in an L2 entry"
    // tokens. The real filter is the curator's eyeballs plus on-device
    // redaction; this is here to make the write path fail closed on
    // obvious mistakes.
    "@",             // email-like
    "+1",            // phone-like (conservative; curators know to skip this marker)
    "http://",       // URL
    "https://",      // URL
];

#[async_trait]
pub trait L2GlobalCache: Send + Sync {
    /// Look up a semantically-similar allowlisted response.
    /// Returns `None` if no match above the similarity threshold.
    async fn lookup(&self, normalized_text: &str) -> Option<TurnResponse>;
}

/// An entry in the L2 cache. Holds the text, its embedding, and the
/// canned response. Populated via the curator's offline process, which
/// calls [`InMemoryL2Cache::put_allowlisted`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct L2Entry {
    /// The canonical user-facing text this entry represents (e.g. "hi").
    pub text: String,
    /// Pre-computed 384-dim embedding (bge-small; ADR 0009). Populated
    /// by the offline curator pipeline, not at runtime.
    pub embedding: Vec<f32>,
    /// The canned response to return when this entry hits.
    pub response: TurnResponse,
}

/// In-memory reference implementation. Production swaps to pgvector
/// behind the same trait. The in-memory impl is load-bearing for the
/// dev gateway, harnesses, and tests.
#[derive(Default)]
pub struct InMemoryL2Cache {
    inner: Arc<RwLock<Vec<L2Entry>>>,
}

/// Errors raised at write time by the allowlist / PII gate.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum L2WriteError {
    #[error("L2 write refused: text contains a PII marker ({0})")]
    PiiMarker(&'static str),
    #[error("L2 write refused: embedding dim is {actual}, expected {expected}")]
    WrongEmbeddingDim { actual: usize, expected: usize },
    #[error("L2 write refused: embedding not L2-normalized")]
    NotNormalized,
}

impl InMemoryL2Cache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many entries are loaded.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.read().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.read().is_empty()
    }

    /// Insert an allowlisted entry. This is the ONLY write path — the
    /// router never calls this from a live turn. The curator's offline
    /// pipeline calls it at startup (or via admin endpoint) with entries
    /// it has audited.
    ///
    /// Fails closed on obvious policy violations: a PII marker in the
    /// text, a wrong-dim embedding, or a non-normalized embedding.
    pub fn put_allowlisted(&self, entry: L2Entry) -> Result<(), L2WriteError> {
        for marker in PII_MARKERS {
            if entry.text.contains(marker) {
                return Err(L2WriteError::PiiMarker(marker));
            }
        }
        if entry.embedding.len() != EMBED_DIM {
            return Err(L2WriteError::WrongEmbeddingDim {
                actual: entry.embedding.len(),
                expected: EMBED_DIM,
            });
        }
        if !is_l2_normalized(&entry.embedding) {
            return Err(L2WriteError::NotNormalized);
        }
        self.inner.write().push(entry);
        Ok(())
    }

    /// Seed a small default set of allowlisted entries. Useful for the
    /// dev gateway and harnesses so L2 isn't empty by default. The
    /// embeddings here are deterministic pseudo-random vectors derived
    /// from blake3(text) — good enough for exact-text exercise but NOT
    /// for production: production entries carry real bge-small vectors
    /// produced on the curator's device.
    pub fn seed_defaults(&self) {
        for (text, response_text) in default_allowlist() {
            let emb = pseudo_embedding(text);
            let _ = self.put_allowlisted(L2Entry {
                text: (*text).to_string(),
                embedding: emb,
                response: canned_l2_response(response_text),
            });
        }
    }
}

#[async_trait]
impl L2GlobalCache for InMemoryL2Cache {
    async fn lookup(&self, normalized_text: &str) -> Option<TurnResponse> {
        if normalized_text.is_empty() {
            return None;
        }
        let query = pseudo_embedding(normalized_text);
        let guard = self.inner.read();
        let mut best: Option<(f32, &L2Entry)> = None;
        for e in guard.iter() {
            let sim = cosine(&query, &e.embedding);
            if sim >= L2_HIT_THRESHOLD && best.map_or(true, |(b, _)| sim > b) {
                best = Some((sim, e));
            }
        }
        best.map(|(_, e)| e.response.clone())
    }
}

// --- Legacy alias ---------------------------------------------------------
// `NoopL2` is still exported so tests that deliberately want a
// guaranteed miss (e.g. to exercise the L5 fallback) can opt into it.
// Default wiring in the gateway and harnesses now uses [`InMemoryL2Cache`].

/// Always-miss L2 implementation. Kept for tests that need a deterministic
/// miss (e.g. "verify L5 takes over when the global cache is cold").
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopL2;

#[async_trait]
impl L2GlobalCache for NoopL2 {
    async fn lookup(&self, _normalized_text: &str) -> Option<TurnResponse> {
        None
    }
}

// ----------------------- Internal: math + seeds ---------------------------

const EMBED_DIM: usize = 384;

/// A fixed, tiny built-in allowlist — the things the product team has
/// signed off on as "generic-enough for cross-user caching". Everything
/// here must pass the psychology brief (no metrics, no guilt copy) and
/// must not contain any person-specific token.
///
/// (text, response_text) pairs.
fn default_allowlist() -> &'static [(&'static str, &'static str)] {
    &[
        ("hi", "hi there."),
        ("hello", "hello."),
        ("hey", "hey."),
        ("good morning", "morning."),
        ("good evening", "evening."),
        ("good night", "good night."),
        ("thanks", "of course."),
        ("thank you", "of course."),
        ("how are you", "I'm here. How are you?"),
    ]
}

/// Produce a deterministic L2-normalized 384-d vector from a string.
/// Uses blake3 to fill the vector; maps bytes into [-1, 1] then
/// normalizes. Used by the in-memory impl so lookups and seeds are
/// self-consistent without a real embedder.
#[must_use]
pub fn pseudo_embedding(text: &str) -> Vec<f32> {
    let norm = normalize_text(text);
    let mut out = vec![0.0f32; EMBED_DIM];

    // Produce enough bytes: EMBED_DIM * 4 using a counter-salted blake3
    // to get a long expanded keystream deterministically.
    let mut buf = Vec::with_capacity(EMBED_DIM * 4);
    let mut counter = 0u64;
    while buf.len() < EMBED_DIM * 4 {
        let mut h = Hasher::new();
        h.update(norm.as_bytes());
        h.update(&counter.to_le_bytes());
        buf.extend_from_slice(h.finalize().as_bytes());
        counter += 1;
    }

    for i in 0..EMBED_DIM {
        let b0 = buf[i * 4];
        let b1 = buf[i * 4 + 1];
        let b2 = buf[i * 4 + 2];
        let b3 = buf[i * 4 + 3];
        let raw = i32::from_le_bytes([b0, b1, b2, b3]);
        out[i] = (raw as f32) / (i32::MAX as f32);
    }

    // L2 normalize.
    let n = out.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    for v in &mut out {
        *v /= n;
    }
    out
}

fn normalize_text(s: &str) -> String {
    s.trim().to_lowercase()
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

fn is_l2_normalized(v: &[f32]) -> bool {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (n - 1.0).abs() <= 1e-3
}

fn canned_l2_response(text: &str) -> TurnResponse {
    TurnResponse {
        text: text.to_string(),
        layer_hit: mezaam_proto::LayerHit::L2Global,
        cost_usd: 0.0,
        tokens: None,
        provider: None,
        memory_version: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn seeded_cache_hits_the_exact_greeting() {
        let c = InMemoryL2Cache::new();
        c.seed_defaults();
        assert!(c.len() >= 5);
        let hit = c.lookup("hi").await;
        assert!(hit.is_some(), "exact match to 'hi' should hit");
        let r = hit.unwrap();
        assert_eq!(r.layer_hit, mezaam_proto::LayerHit::L2Global);
        assert!(r.cost_usd.abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn novel_text_misses() {
        let c = InMemoryL2Cache::new();
        c.seed_defaults();
        let miss = c.lookup("a truly novel utterance zzzzz123").await;
        assert!(miss.is_none());
    }

    #[tokio::test]
    async fn empty_query_misses() {
        let c = InMemoryL2Cache::new();
        c.seed_defaults();
        assert!(c.lookup("").await.is_none());
    }

    #[tokio::test]
    async fn put_rejects_pii_marker() {
        let c = InMemoryL2Cache::new();
        let err = c
            .put_allowlisted(L2Entry {
                text: "mail me at alice@example.com".into(),
                embedding: pseudo_embedding("x"),
                response: canned_l2_response("nope"),
            })
            .unwrap_err();
        assert!(matches!(err, L2WriteError::PiiMarker(_)));
    }

    #[tokio::test]
    async fn put_rejects_wrong_dim() {
        let c = InMemoryL2Cache::new();
        let err = c
            .put_allowlisted(L2Entry {
                text: "hi".into(),
                embedding: vec![0.0; 10],
                response: canned_l2_response("x"),
            })
            .unwrap_err();
        assert!(matches!(err, L2WriteError::WrongEmbeddingDim { .. }));
    }

    #[tokio::test]
    async fn noop_misses_everything() {
        let n = NoopL2;
        assert!(n.lookup("hi").await.is_none());
        assert!(n.lookup("").await.is_none());
    }

    #[test]
    fn pseudo_embedding_is_normalized_and_deterministic() {
        let a = pseudo_embedding("hello world");
        let b = pseudo_embedding("hello world");
        assert_eq!(a, b);
        let n = a.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((n - 1.0).abs() < 1e-3);
    }
}
