//! S3 — barge-in spectral subtractor.
//!
//! The goal (`docs/03-voice-ux.md`, ADR 0012): the user starts speaking
//! while Meza is still talking, and the VAD must fire — so TTS can duck
//! to zero in <80 ms — *without* mistaking Meza's own voice for user
//! speech. Full echo cancellation is overkill at our latency budget.
//! What we ship is a narrow-band spectral subtractor: the TTS engine
//! hands us the current output spectrum, we subtract it from the mic
//! signal in coarse frequency bands, and the residual is the user's
//! voice (or silence).
//!
//! This module ships a pure-Rust reference. The client bundle may swap
//! in a SIMD-accelerated implementation for production; both implement
//! the same [`SpectralSubtractor`] trait so the VAD logic above them
//! doesn't care which is active.
//!
//! Design choices that keep this cheap:
//! * 8-band envelope (not a full FFT). Enough to catch the coarse
//!   TTS-signature subtraction without per-frame FFT cost.
//! * Pure-arithmetic: zero native dependencies.
//! * Stateless: each call returns a residual sample; the caller tracks
//!   the VAD state machine. This lets tests poke specific frames
//!   without spinning up a session.

use serde::{Deserialize, Serialize};

/// Configuration for [`SpectralSubtractor::subtract`]. Defaults match the
/// numbers in ADR 0012 (8 bands, gentle over-subtraction).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SubtractionConfig {
    /// How aggressively to subtract the TTS envelope. 1.0 = equal-energy
    /// subtraction; values >1 over-subtract at the cost of clipping
    /// quiet user speech. ADR 0012 uses 1.25.
    pub over_subtraction: f32,
    /// Floor on the residual so we never produce negative energy.
    /// Protects downstream VAD thresholds from going haywire when the
    /// TTS envelope dominates.
    pub floor: f32,
}

impl Default for SubtractionConfig {
    fn default() -> Self {
        Self {
            over_subtraction: 1.25,
            floor: 0.0,
        }
    }
}

/// Subtracts a TTS spectrum from a mic spectrum, producing a residual
/// the VAD consumes. Implementations are expected to be Send + Sync and
/// allocation-light on the hot path.
pub trait SpectralSubtractor: Send + Sync {
    /// Subtract `tts_env` from `mic_env` under `cfg`. Both envelopes
    /// must be the same length. Returns a residual envelope of the
    /// same length.
    fn subtract(&self, mic_env: &[f32], tts_env: &[f32], cfg: SubtractionConfig) -> Vec<f32>;
}

/// 8-band reference implementation. Pure arithmetic; no native deps.
///
/// The input envelopes are expected to be 8 non-negative floats,
/// each in a sensible scale (mean-abs amplitude per band in [0, 1] is
/// typical). If the lengths don't match, the shorter vector is taken
/// as authoritative and extra tail in the longer one is ignored.
#[derive(Debug, Default, Clone, Copy)]
pub struct EightBandSubtractor;

impl EightBandSubtractor {
    pub const BANDS: usize = 8;
}

impl SpectralSubtractor for EightBandSubtractor {
    fn subtract(&self, mic_env: &[f32], tts_env: &[f32], cfg: SubtractionConfig) -> Vec<f32> {
        let n = mic_env.len().min(tts_env.len());
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let residual = mic_env[i] - cfg.over_subtraction * tts_env[i];
            out.push(residual.max(cfg.floor));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtract_of_equal_envelopes_is_zero_floor() {
        let s = EightBandSubtractor;
        let mic = vec![0.5; 8];
        let tts = vec![0.5; 8];
        let out = s.subtract(&mic, &tts, SubtractionConfig::default());
        assert_eq!(out.len(), 8);
        for v in out {
            assert!(v.abs() < f32::EPSILON + 1e-4);
        }
    }

    #[test]
    fn residual_is_floored_not_negative() {
        let s = EightBandSubtractor;
        // Mic is silent; TTS is loud. Residual should floor, not go negative.
        let mic = vec![0.0; 8];
        let tts = vec![0.8; 8];
        let out = s.subtract(
            &mic,
            &tts,
            SubtractionConfig {
                over_subtraction: 1.25,
                floor: 0.0,
            },
        );
        for v in out {
            assert!(v >= 0.0);
        }
    }

    #[test]
    fn user_voice_during_tts_produces_positive_residual() {
        let s = EightBandSubtractor;
        // Mic is TTS + extra energy in the low band (user speaking).
        let tts = vec![0.5; 8];
        let mut mic = vec![0.5; 8];
        mic[0] += 0.3;
        mic[1] += 0.2;
        let out = s.subtract(
            &mic,
            &tts,
            SubtractionConfig {
                over_subtraction: 1.0,
                floor: 0.0,
            },
        );
        // At over_subtraction = 1.0 the residual equals the extra energy,
        // so VAD thresholds should see signal in the low bands.
        assert!(out[0] > 0.0);
        assert!(out[1] > 0.0);
    }

    #[test]
    fn over_subtraction_can_suppress_weak_leak() {
        let s = EightBandSubtractor;
        let mic = vec![0.55; 8]; // small leak above TTS
        let tts = vec![0.50; 8];
        let out_gentle = s.subtract(
            &mic,
            &tts,
            SubtractionConfig {
                over_subtraction: 1.0,
                floor: 0.0,
            },
        );
        let out_aggressive = s.subtract(
            &mic,
            &tts,
            SubtractionConfig {
                over_subtraction: 1.25,
                floor: 0.0,
            },
        );
        // Aggressive subtraction wipes the small leak; gentle keeps it.
        assert!(out_gentle[0] > 0.0);
        assert!(out_aggressive[0].abs() < 1e-4);
    }

    #[test]
    fn mismatched_length_uses_shorter_window() {
        let s = EightBandSubtractor;
        let mic = vec![0.1; 4];
        let tts = vec![0.1; 8];
        let out = s.subtract(&mic, &tts, SubtractionConfig::default());
        assert_eq!(out.len(), 4);
    }
}
