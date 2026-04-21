//! S1 — streaming STT trait and a deterministic mock.
//!
//! Real implementation (Zipformer-Small via sherpa-onnx) lives in the
//! Flutter client bundle. This crate only ships the trait and a mock so
//! the gateway, router, prefetch scheduler, and tests can exercise the
//! audio pipeline without model weights.

use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::hotwords::Hotwords;

/// Runtime configuration for a streaming STT session.
#[derive(Debug, Clone)]
pub struct SttConfig {
    /// Audio sample rate in Hz. Zipformer-Small expects 16000.
    pub sample_rate_hz: u32,
    /// Maximum active hotwords per turn. Clamps the [`Hotwords`] bundle
    /// to keep the decoder's prefix search bounded. See ADR 0012.
    pub max_hotwords_per_turn: usize,
    /// Emit partial hypotheses this often, in milliseconds. Lower = more
    /// work for the prefetch scheduler; higher = staler predictions.
    pub partial_hypothesis_interval_ms: u32,
}

impl Default for SttConfig {
    fn default() -> Self {
        Self {
            sample_rate_hz: 16_000,
            max_hotwords_per_turn: 128,
            partial_hypothesis_interval_ms: 120,
        }
    }
}

/// A chunk of mic samples fed to the decoder. The decoder may emit zero
/// or more [`PartialHypothesis`]es in response.
#[derive(Debug, Clone)]
pub struct SttSample {
    /// Mono PCM at `SttConfig::sample_rate_hz`. f32 in [-1.0, 1.0].
    pub pcm: Vec<f32>,
    /// Monotonic timestamp in milliseconds since session start.
    pub capture_ms: u64,
}

/// A partial or final hypothesis from the streaming decoder.
///
/// `is_final` turns represent the decoder's commitment for the last VAD-
/// bounded span; `confidence` is in [0.0, 1.0]. Partial hypotheses are
/// fed into the [`mezaam_router::PrefetchScheduler`] so the cache path
/// can warm before the user finishes speaking.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PartialHypothesis {
    pub text: String,
    pub is_final: bool,
    pub confidence: f32,
    /// Milliseconds since the start of this utterance. Useful for the
    /// barge-in path (a low-confidence partial that arrives after TTS has
    /// ducked gets discarded).
    pub elapsed_ms: u64,
}

/// STT-level errors. Intentionally coarse: the client layer maps these
/// to user-visible copy in `docs/03-voice-ux.md`.
#[derive(Debug, thiserror::Error)]
pub enum SttError {
    /// The session was cancelled by a barge-in or user action. Callers
    /// should stop forwarding samples and await a fresh session.
    #[error("stt cancelled")]
    Cancelled,
    /// The decoder rejected a sample (wrong sample rate, too large, etc.).
    #[error("stt sample rejected: {0}")]
    SampleRejected(String),
    /// Backend failure — the decoder crashed or timed out. Caller should
    /// fall back to the platform-native STT per ADR 0012.
    #[error("stt backend: {0}")]
    Backend(String),
}

/// A streaming STT session.
///
/// Implementations are expected to be Send + Sync and cheap to clone.
/// The real `ZipformerStt` is constructed once per session in the Flutter
/// client; [`MockStreamingStt`] constructs trivially.
#[async_trait]
pub trait StreamingStt: Send + Sync {
    /// Provider name. Emitted as an OTel span attribute.
    fn name(&self) -> &'static str;

    /// Configure hotwords for the NEXT utterance. Must be cheap (<1 ms):
    /// the client calls this on the pause edge, right before audio
    /// resumes. The decoder is expected to prepend a prefix search over
    /// these words at its first acoustic frame.
    async fn set_hotwords(&self, hotwords: &Hotwords) -> Result<(), SttError>;

    /// Feed a sample. Returns any partial/final hypotheses the decoder
    /// emitted between the last call and now. A single call may return
    /// zero hypotheses (decoder still warming) or several (a VAD-bounded
    /// span closed).
    async fn feed(&self, sample: &SttSample) -> Result<Vec<PartialHypothesis>, SttError>;

    /// Force the decoder to flush its current utterance as final. Called
    /// when VAD closes. Returns the final hypothesis if any.
    async fn finalize(&self) -> Result<Option<PartialHypothesis>, SttError>;
}

/// Deterministic mock for tests and the dev gateway. Emits a canned
/// final hypothesis after a controllable number of `feed` calls.
pub struct MockStreamingStt {
    name: &'static str,
    canned: String,
    inner: Arc<Mutex<MockInner>>,
}

#[derive(Default)]
struct MockInner {
    /// Number of times `feed` has been called.
    feeds: usize,
    /// Last hotwords set (observable from tests).
    last_hotwords: Option<Hotwords>,
    /// How many feeds before we emit the canned final hypothesis.
    finalize_after: usize,
}

impl MockStreamingStt {
    #[must_use]
    pub fn new(name: &'static str, canned: impl Into<String>) -> Self {
        Self {
            name,
            canned: canned.into(),
            inner: Arc::new(Mutex::new(MockInner {
                feeds: 0,
                last_hotwords: None,
                finalize_after: 3,
            })),
        }
    }

    #[must_use]
    pub fn with_finalize_after(self, n: usize) -> Self {
        self.inner.lock().finalize_after = n;
        self
    }

    /// Snapshot the hotwords the decoder was configured with. For tests
    /// that assert the hotword assembly contract.
    #[must_use]
    pub fn observed_hotwords(&self) -> Option<Hotwords> {
        self.inner.lock().last_hotwords.clone()
    }

    /// Total `feed` calls observed. For tests.
    #[must_use]
    pub fn feed_count(&self) -> usize {
        self.inner.lock().feeds
    }
}

#[async_trait]
impl StreamingStt for MockStreamingStt {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn set_hotwords(&self, hotwords: &Hotwords) -> Result<(), SttError> {
        self.inner.lock().last_hotwords = Some(hotwords.clone());
        Ok(())
    }

    async fn feed(&self, _sample: &SttSample) -> Result<Vec<PartialHypothesis>, SttError> {
        let mut g = self.inner.lock();
        g.feeds += 1;
        if g.feeds == g.finalize_after {
            let text = self.canned.clone();
            return Ok(vec![PartialHypothesis {
                text,
                is_final: true,
                confidence: 0.95,
                elapsed_ms: (g.feeds as u64) * 120,
            }]);
        }
        if g.feeds < g.finalize_after {
            // Emit a low-confidence partial — the prefetch scheduler's
            // ranking path should filter these.
            return Ok(vec![PartialHypothesis {
                text: self.canned.chars().take(4).collect(),
                is_final: false,
                confidence: 0.4,
                elapsed_ms: (g.feeds as u64) * 120,
            }]);
        }
        Ok(vec![])
    }

    async fn finalize(&self) -> Result<Option<PartialHypothesis>, SttError> {
        Ok(Some(PartialHypothesis {
            text: self.canned.clone(),
            is_final: true,
            confidence: 0.9,
            elapsed_ms: (self.inner.lock().feeds as u64) * 120,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotwords::Hotwords;

    fn sample() -> SttSample {
        SttSample {
            pcm: vec![0.0; 1920], // 120 ms at 16 kHz
            capture_ms: 0,
        }
    }

    #[tokio::test]
    async fn mock_emits_final_after_n_feeds() {
        let stt = MockStreamingStt::new("mock", "hey meza").with_finalize_after(2);
        let first = stt.feed(&sample()).await.unwrap();
        assert_eq!(first.len(), 1);
        assert!(!first[0].is_final);
        let second = stt.feed(&sample()).await.unwrap();
        assert_eq!(second.len(), 1);
        assert!(second[0].is_final);
        assert_eq!(second[0].text, "hey meza");
    }

    #[tokio::test]
    async fn set_hotwords_is_observable() {
        let stt = MockStreamingStt::new("mock", "hi");
        let hw = Hotwords {
            words: vec!["Kemi".into(), "Lisbon".into()],
            ..Hotwords::default()
        };
        stt.set_hotwords(&hw).await.unwrap();
        let observed = stt.observed_hotwords().unwrap();
        assert_eq!(observed.words, hw.words);
    }

    #[tokio::test]
    async fn finalize_returns_canned_text() {
        let stt = MockStreamingStt::new("mock", "hey meza");
        let out = stt.finalize().await.unwrap().unwrap();
        assert!(out.is_final);
        assert_eq!(out.text, "hey meza");
    }
}
