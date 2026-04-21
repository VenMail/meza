//! Server-side redaction invariant guard.
//!
//! The *real* redaction pipeline runs on-device (ADR 0010: Presidio + distilled
//! BERT NER). The server never sees plaintext. What this module provides is the
//! opposite: a small, pure-Rust "did the client actually redact?" verifier the
//! [`crate::MemoryStore::capture`] path (and the gateway HTTP handler) can call
//! before touching storage.
//!
//! Philosophy: the server cannot re-run redaction because it cannot see
//! plaintext. Therefore the invariant is a *policy* check on the metadata
//! attached to an incoming note — not a detection pass. See
//! `docs/13-m2-scope.md` §1.3 and §3.
//!
//! The checks here are intentionally conservative. They reject obvious
//! violations (a zero-length ciphertext, an embedding of the wrong
//! dimension, a label that looks PII-shaped) and leave everything else to
//! the `redacted = true` signed assertion from the client.

use crate::types::{Embedding, MemoryNote};

/// Outcome of checking a [`MemoryNote`] against the server-side redaction
/// invariant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedactionCheck {
    /// The note passes every server-visible invariant check.
    Ok,
    /// Client did not mark the note as redacted. Reject — this is the
    /// primary invariant from ADR 0010.
    NotMarkedRedacted,
    /// Ciphertext is empty or too small to plausibly contain content.
    /// A real note carries at minimum a 16-byte Poly1305 tag plus content.
    SuspiciousCiphertext,
    /// Embedding dimension does not match [`Embedding::DIM`]. Points to a
    /// client bug or a model mismatch; reject rather than store a garbage
    /// vector the HNSW index cannot compare.
    WrongEmbeddingDim,
    /// Embedding is not L2-normalized (we promised ADR 0009). The cosine-
    /// distance collapse in `MemoryStore::retrieve` assumes normalized
    /// inputs; storing a non-normalized vector silently corrupts ranking.
    EmbeddingNotNormalized,
    /// A label contains a pattern that looks like PII (email, phone, long
    /// digit run). Labels are not PII by policy — reject so a bad client
    /// cannot smuggle raw text into the searchable metadata.
    LabelLooksLikePII { offending_label: String },
}

impl RedactionCheck {
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }
}

/// Minimum plausible ciphertext length in bytes: Poly1305 auth tag (16) +
/// at least 1 byte of content. Anything shorter cannot have round-tripped
/// an XChaCha20-Poly1305 encrypt.
const MIN_CIPHERTEXT_BYTES: usize = 17;

/// Tolerance for the L2-norm check. Floating-point round-trip over the FFI
/// boundary can drift a bit; 1e-3 is generous enough to accept real clients
/// while still catching a missing normalization step.
const L2_NORM_TOLERANCE: f32 = 1e-3;

/// Verify a [`MemoryNote`] against the server-side invariants.
///
/// This is called by [`crate::MemoryStore::capture`] implementations (and
/// by the gateway handler as a belt-and-braces). It is pure — no I/O, no
/// allocation beyond the returned variant — so it is cheap to call on the
/// hot path.
#[must_use]
pub fn check(note: &MemoryNote) -> RedactionCheck {
    if !note.redacted {
        return RedactionCheck::NotMarkedRedacted;
    }
    if note.content_ciphertext.len() < MIN_CIPHERTEXT_BYTES {
        return RedactionCheck::SuspiciousCiphertext;
    }
    if note.embedding.values.len() != Embedding::DIM {
        return RedactionCheck::WrongEmbeddingDim;
    }
    if !is_unit_norm(&note.embedding.values) {
        return RedactionCheck::EmbeddingNotNormalized;
    }
    for label in &note.labels {
        if label_looks_like_pii(label) {
            return RedactionCheck::LabelLooksLikePII {
                offending_label: label.clone(),
            };
        }
    }
    RedactionCheck::Ok
}

fn is_unit_norm(v: &[f32]) -> bool {
    let sum_sq: f32 = v.iter().map(|x| x * x).sum();
    (sum_sq.sqrt() - 1.0).abs() <= L2_NORM_TOLERANCE
}

/// Heuristic: reject labels that look like raw PII. Labels are supposed to
/// be short, non-personal tags like `"trip"` or `"birthday"` — see
/// `docs/13-m2-scope.md`. The checks here are deliberately over-broad; the
/// client allowlist is the real enforcement.
fn label_looks_like_pii(label: &str) -> bool {
    if label.contains('@') {
        return true;
    }
    let digit_run = label
        .chars()
        .fold((0usize, 0usize), |(cur, best), c| {
            if c.is_ascii_digit() {
                (cur + 1, best.max(cur + 1))
            } else {
                (0, best)
            }
        })
        .1;
    if digit_run >= 6 {
        return true;
    }
    // Long labels are suspect — our labels are short tags.
    if label.chars().count() > 64 {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Embedding;

    fn normalized_unit_vec() -> Vec<f32> {
        let mut v = vec![0.0; Embedding::DIM];
        v[0] = 1.0;
        v
    }

    fn good_note() -> MemoryNote {
        MemoryNote {
            content_ciphertext: vec![0u8; 32],
            content_nonce: [0; 24],
            embedding: Embedding {
                values: normalized_unit_vec(),
                model_version: "bge-small-en-v1.5".into(),
            },
            redacted: true,
            labels: vec!["trip".into(), "birthday".into()],
        }
    }

    #[test]
    fn good_note_passes() {
        assert_eq!(check(&good_note()), RedactionCheck::Ok);
    }

    #[test]
    fn not_marked_redacted_fails() {
        let mut n = good_note();
        n.redacted = false;
        assert_eq!(check(&n), RedactionCheck::NotMarkedRedacted);
    }

    #[test]
    fn tiny_ciphertext_fails() {
        let mut n = good_note();
        n.content_ciphertext = vec![1, 2, 3];
        assert_eq!(check(&n), RedactionCheck::SuspiciousCiphertext);
    }

    #[test]
    fn wrong_dim_fails() {
        let mut n = good_note();
        n.embedding.values = vec![1.0, 0.0, 0.0];
        assert_eq!(check(&n), RedactionCheck::WrongEmbeddingDim);
    }

    #[test]
    fn non_normalized_embedding_fails() {
        let mut n = good_note();
        n.embedding.values = vec![0.5; Embedding::DIM]; // ~9.8, way off 1.0
        assert_eq!(check(&n), RedactionCheck::EmbeddingNotNormalized);
    }

    #[test]
    fn email_like_label_fails() {
        let mut n = good_note();
        n.labels.push("alice@example.com".into());
        match check(&n) {
            RedactionCheck::LabelLooksLikePII { offending_label } => {
                assert_eq!(offending_label, "alice@example.com");
            }
            other => panic!("expected LabelLooksLikePII, got {other:?}"),
        }
    }

    #[test]
    fn long_digit_run_label_fails() {
        let mut n = good_note();
        n.labels.push("order-1234567".into());
        assert!(matches!(
            check(&n),
            RedactionCheck::LabelLooksLikePII { .. }
        ));
    }

    #[test]
    fn short_ok_labels_pass() {
        let mut n = good_note();
        n.labels = vec!["y2024".into(), "flight-a1".into()];
        assert_eq!(check(&n), RedactionCheck::Ok);
    }
}
