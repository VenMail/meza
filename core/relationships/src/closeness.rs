//! Closeness scoring.
//!
//! The score is a weighted blend of four normalized signals, per ADR 0013:
//!
//! | Signal        | Weight | Source                                      |
//! |---------------|--------|---------------------------------------------|
//! | Recency (R)   | 0.35   | days since last interaction, exp-decayed    |
//! | Depth (D)     | 0.35   | mean emotional-valence / self-disclosure    |
//! | Reciprocity (P)| 0.20  | both-sides initiation pattern               |
//! | Consistency (C)| 0.10  | variance of inter-contact gaps              |
//!
//! Depth and reciprocity come from the interaction log produced by the
//! on-device classifier (never the server). The scoring function itself
//! is pure — no I/O, no async — so it can run anywhere.

use serde::{Deserialize, Serialize};

/// Decay constant for recency, in days. `R = exp(-days / TAU_RECENCY)`.
/// 30 days means recency halves roughly every 21 days and contributes
/// meaningfully for ~3 months.
pub const TAU_RECENCY_DAYS: f32 = 30.0;

/// Decay constant for consistency, in days. Applied to the variance of
/// inter-contact gaps: `C = exp(-var / TAU_CONSISTENCY²)`.
pub const TAU_CONSISTENCY_DAYS: f32 = 30.0;

pub const W_RECENCY: f32 = 0.35;
pub const W_DEPTH: f32 = 0.35;
pub const W_RECIPROCITY: f32 = 0.20;
pub const W_CONSISTENCY: f32 = 0.10;

/// Inputs to [`score`]. All fields are in their normalized form: the
/// on-device interaction classifier produces `depth ∈ [0, 1]` and the
/// scheduler aggregates `inter_contact_gaps_days` from the last N
/// interactions (see [`crate::WINDOW_INTERACTIONS`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Signals {
    /// Days since the most recent interaction with this person. `None`
    /// means no interactions on record — closeness is 0.
    pub days_since_last: Option<f32>,
    /// Mean depth signal from recent interactions, in [0, 1]. Clamped
    /// into range by [`score`].
    pub depth_mean: f32,
    /// Whether both sides have initiated at least once in the trailing
    /// window (see ADR 0013). 1.0 = two-sided, 0.5 = one-sided, 0 = none.
    pub reciprocity_indicator: f32,
    /// Inter-contact gaps in days. Needs ≥ 3 entries for consistency to
    /// be meaningful; below that, consistency contributes 0.
    pub inter_contact_gaps_days: Vec<f32>,
}

/// Bounded closeness score and a breakdown of its components. Surfaced
/// in the gateway response so the UI can explain itself if asked.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClosenessScore {
    pub value: f32,
    pub recency: f32,
    pub depth: f32,
    pub reciprocity: f32,
    pub consistency: f32,
}

impl ClosenessScore {
    pub const ZERO: Self = Self {
        value: 0.0,
        recency: 0.0,
        depth: 0.0,
        reciprocity: 0.0,
        consistency: 0.0,
    };
}

/// Compute closeness from signals. Pure — no I/O, no allocation beyond
/// the input `Vec` view.
#[must_use]
pub fn score(s: &Signals) -> ClosenessScore {
    let recency = match s.days_since_last {
        None => 0.0,
        Some(d) => {
            let d = d.max(0.0);
            (-d / TAU_RECENCY_DAYS).exp().clamp(0.0, 1.0)
        }
    };

    let depth = s.depth_mean.clamp(0.0, 1.0);
    let reciprocity = s.reciprocity_indicator.clamp(0.0, 1.0);

    let consistency = if s.inter_contact_gaps_days.len() < 3 {
        0.0
    } else {
        let var = variance(&s.inter_contact_gaps_days);
        (-var / (TAU_CONSISTENCY_DAYS * TAU_CONSISTENCY_DAYS))
            .exp()
            .clamp(0.0, 1.0)
    };

    let value = (W_RECENCY * recency
        + W_DEPTH * depth
        + W_RECIPROCITY * reciprocity
        + W_CONSISTENCY * consistency)
        .clamp(0.0, 1.0);

    ClosenessScore {
        value,
        recency,
        depth,
        reciprocity,
        consistency,
    }
}

fn variance(xs: &[f32]) -> f32 {
    if xs.is_empty() {
        return 0.0;
    }
    let mean = xs.iter().sum::<f32>() / (xs.len() as f32);
    let mut sq = 0.0f32;
    for x in xs {
        let d = x - mean;
        sq += d * d;
    }
    sq / (xs.len() as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_interactions_is_zero() {
        let out = score(&Signals::default());
        assert_eq!(out, ClosenessScore::ZERO);
    }

    #[test]
    fn recency_dominates_for_fresh_depthless_contact() {
        let s = Signals {
            days_since_last: Some(0.0),
            depth_mean: 0.0,
            reciprocity_indicator: 0.0,
            inter_contact_gaps_days: vec![],
        };
        let out = score(&s);
        // R = 1.0, rest 0 → 0.35
        assert!((out.value - 0.35).abs() < 1e-6);
        assert!((out.recency - 1.0).abs() < 1e-6);
    }

    #[test]
    fn recency_halves_over_its_tau() {
        let s = Signals {
            days_since_last: Some(TAU_RECENCY_DAYS * std::f32::consts::LN_2),
            depth_mean: 0.0,
            reciprocity_indicator: 0.0,
            inter_contact_gaps_days: vec![],
        };
        let out = score(&s);
        assert!((out.recency - 0.5).abs() < 1e-3);
    }

    #[test]
    fn consistency_requires_three_gaps() {
        let mut s = Signals {
            days_since_last: Some(0.0),
            depth_mean: 0.5,
            reciprocity_indicator: 1.0,
            inter_contact_gaps_days: vec![7.0, 7.0],
        };
        let out = score(&s);
        assert!((out.consistency - 0.0).abs() < 1e-6);
        s.inter_contact_gaps_days = vec![7.0, 7.0, 7.0];
        let out = score(&s);
        // var = 0 → exp(0) = 1
        assert!((out.consistency - 1.0).abs() < 1e-6);
    }

    #[test]
    fn score_is_bounded_in_zero_to_one() {
        let s = Signals {
            days_since_last: Some(0.0),
            depth_mean: 1.0,
            reciprocity_indicator: 1.0,
            inter_contact_gaps_days: vec![7.0, 7.0, 7.0, 7.0],
        };
        let out = score(&s);
        assert!((out.value - 1.0).abs() < 1e-6);
    }

    #[test]
    fn depth_and_reciprocity_clamp_out_of_range_inputs() {
        let s = Signals {
            days_since_last: Some(0.0),
            depth_mean: 2.0,             // will clamp to 1.0
            reciprocity_indicator: -1.0, // will clamp to 0.0
            inter_contact_gaps_days: vec![],
        };
        let out = score(&s);
        assert!((out.depth - 1.0).abs() < 1e-6);
        assert!((out.reciprocity - 0.0).abs() < 1e-6);
    }

    #[test]
    fn one_sided_reciprocity_is_half() {
        let s = Signals {
            days_since_last: Some(0.0),
            depth_mean: 0.0,
            reciprocity_indicator: 0.5,
            inter_contact_gaps_days: vec![],
        };
        let out = score(&s);
        // recency 0.35 + reciprocity 0.5*0.20 = 0.35 + 0.10 = 0.45
        assert!((out.value - 0.45).abs() < 1e-6);
    }

    #[test]
    fn weights_sum_to_one() {
        assert!((W_RECENCY + W_DEPTH + W_RECIPROCITY + W_CONSISTENCY - 1.0).abs() < 1e-6);
    }
}
