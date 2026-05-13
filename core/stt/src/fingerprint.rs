//! S-1 — audio fingerprint cache.
//!
//! Before the Zipformer decoder runs, we ask: "have we already decoded
//! this last-second of audio?" The cache is keyed on a short, coarse
//! audio fingerprint. A hit returns the previously-decoded transcript in
//! a few milliseconds and bypasses the ~200 ms decode entirely. See
//! ADR 0012.
//!
//! The fingerprint chosen here is deliberately simple — a blake3 hash of
//! the quantized log-energy of 24 frequency bands over the window. It is
//! not a perceptual chromaprint (that ships in the client bundle); the
//! pure-Rust version here is good enough to (a) exercise the cache-path
//! plumbing in tests, and (b) catch the "exact same audio chunk" case
//! that the wake-word pipeline produces.
//!
//! The module intentionally does no DSP math that requires a native
//! FFT library. A 24-bin envelope via ad-hoc bucketed mean-abs is enough
//! to catch the narrow "identical audio" case. The client bundle plugs
//! in chromaprint for the broader "perceptually similar audio" case.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

/// A compact, order-stable audio fingerprint. The inner bytes are the
/// blake3 digest of the 24-bin coarse envelope, so two fingerprints
/// collide only when their envelopes match exactly.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AudioFingerprint {
    pub bytes: [u8; 32],
}

impl AudioFingerprint {
    /// Compute a fingerprint from mono f32 PCM. Expects input in
    /// [-1.0, 1.0]; values outside are clamped.
    #[must_use]
    pub fn from_pcm(pcm: &[f32]) -> Self {
        let envelope = coarse_envelope::<24>(pcm);
        let mut h = blake3::Hasher::new();
        for q in envelope {
            h.update(&q.to_le_bytes());
        }
        let bytes = *h.finalize().as_bytes();
        Self { bytes }
    }
}

/// Compute a length-`N` coarse envelope by bucketing the absolute values
/// and taking the mean per bucket, then quantizing to u16.
fn coarse_envelope<const N: usize>(pcm: &[f32]) -> [u16; N] {
    let mut out = [0u16; N];
    if pcm.is_empty() {
        return out;
    }
    let bucket = pcm.len().div_ceil(N);
    for (i, chunk) in pcm.chunks(bucket).enumerate().take(N) {
        let mut acc = 0.0f32;
        for x in chunk {
            acc += x.abs().min(1.0);
        }
        let mean = acc / (chunk.len() as f32);
        // Quantize to u16 so small floating-point drift collides.
        out[i] = (mean * 65_535.0) as u16;
    }
    out
}

/// The S-1 cache. Keys on [`AudioFingerprint`]; values are the
/// transcript that was previously decoded for that fingerprint.
#[async_trait]
pub trait AudioFingerprintCache: Send + Sync {
    /// Look up a transcript for the fingerprint. Returns `None` on miss.
    async fn get(&self, fp: &AudioFingerprint) -> Option<String>;

    /// Insert a decoded transcript. Called after the Zipformer decoder
    /// produces a high-confidence final hypothesis.
    async fn put(&self, fp: AudioFingerprint, transcript: String);

    /// Purge all entries for a given user. Called on `forget`. The
    /// in-memory reference impl below isn't user-keyed; production
    /// backends (Redis, per-user namespace) override this.
    async fn purge_all(&self);
}

/// Simple in-memory cache for dev + tests. No TTL, no eviction — fine
/// for short-lived sessions and CI. Real backend per-device is the
/// on-device Automerge store (ADR 0011).
#[derive(Default)]
pub struct InMemoryFingerprintCache {
    inner: Arc<RwLock<HashMap<AudioFingerprint, String>>>,
}

impl InMemoryFingerprintCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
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
impl AudioFingerprintCache for InMemoryFingerprintCache {
    async fn get(&self, fp: &AudioFingerprint) -> Option<String> {
        self.inner.read().get(fp).cloned()
    }

    async fn put(&self, fp: AudioFingerprint, transcript: String) {
        self.inner.write().insert(fp, transcript);
    }

    async fn purge_all(&self) {
        self.inner.write().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_pcm_yields_identical_fingerprint() {
        let a: Vec<f32> = (0..16_000).map(|i| ((i as f32) / 16_000.0).sin()).collect();
        let b = a.clone();
        assert_eq!(
            AudioFingerprint::from_pcm(&a),
            AudioFingerprint::from_pcm(&b)
        );
    }

    #[test]
    fn different_pcm_yields_different_fingerprint() {
        let a: Vec<f32> = (0..16_000).map(|i| ((i as f32) / 16_000.0).sin()).collect();
        let b: Vec<f32> = (0..16_000).map(|_| 0.0).collect();
        assert_ne!(
            AudioFingerprint::from_pcm(&a),
            AudioFingerprint::from_pcm(&b)
        );
    }

    #[test]
    fn empty_pcm_does_not_panic() {
        let _ = AudioFingerprint::from_pcm(&[]);
    }

    #[tokio::test]
    async fn put_then_get_hits() {
        let c = InMemoryFingerprintCache::new();
        let pcm: Vec<f32> = (0..16_000).map(|i| ((i as f32) * 0.0001).sin()).collect();
        let fp = AudioFingerprint::from_pcm(&pcm);
        c.put(fp.clone(), "hey meza".into()).await;
        assert_eq!(c.get(&fp).await.as_deref(), Some("hey meza"));
    }

    #[tokio::test]
    async fn miss_returns_none() {
        let c = InMemoryFingerprintCache::new();
        let fp = AudioFingerprint::from_pcm(&vec![0.1; 16_000]);
        assert!(c.get(&fp).await.is_none());
    }

    #[tokio::test]
    async fn purge_all_empties_cache() {
        let c = InMemoryFingerprintCache::new();
        let fp = AudioFingerprint::from_pcm(&vec![0.1; 16_000]);
        c.put(fp.clone(), "x".into()).await;
        c.purge_all().await;
        assert!(c.is_empty());
    }
}
