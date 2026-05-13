//! Score fusion for hybrid search.
//!
//! The three backends (full-text, trigram, semantic) each produce a raw score
//! on different scales. This module normalises them and combines into a single
//! relevance score in [0.0, 1.0].
//!
//! ## Weights (tuned empirically for short subject-line queries)
//!
//! | Backend   | Weight | Rationale                                          |
//! |-----------|--------|----------------------------------------------------|
//! | Full-text | 0.50   | Exact token match is the strongest signal          |
//! | Fuzzy     | 0.30   | Trigram tolerates typos and acronyms               |
//! | Semantic  | 0.20   | Meaning-aware but noisier for short queries        |
//!
//! The weights sum to 1.0. Each backend score is normalised to [0.0, 1.0]
//! before weighting:
//! - `ts_rank` from Postgres returns values in [0.0, 1.0] (already normalised).
//! - `similarity()` from pg_trgm returns [0.0, 1.0].
//! - Cosine *distance* from pgvector is in [0.0, 2.0]; we convert to similarity
//!   via `1.0 - distance / 2.0`.

const W_FTS: f32 = 0.50;
const W_TRGM: f32 = 0.30;
const W_VEC: f32 = 0.20;

/// Fuse three individual backend scores into a single relevance score.
///
/// Any missing score (backend not used or returned no hit) should be passed
/// as `None`; its weight is redistributed proportionally across present backends.
pub fn fuse(fts: Option<f32>, trgm: Option<f32>, vec: Option<f32>) -> f32 {
    let mut total_weight = 0.0_f32;
    let mut total_score = 0.0_f32;

    if let Some(s) = fts {
        total_score += s.clamp(0.0, 1.0) * W_FTS;
        total_weight += W_FTS;
    }
    if let Some(s) = trgm {
        total_score += s.clamp(0.0, 1.0) * W_TRGM;
        total_weight += W_TRGM;
    }
    if let Some(s) = vec {
        // pgvector returns cosine *distance* in [0, 2]; normalise to similarity.
        let sim = (1.0 - s / 2.0).clamp(0.0, 1.0);
        total_score += sim * W_VEC;
        total_weight += W_VEC;
    }

    if total_weight == 0.0 {
        return 0.0;
    }

    // Redistribute weight: scale so the present backends span the full [0,1].
    total_score / total_weight
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perfect_fts_hit_scores_high() {
        let score = fuse(Some(1.0), None, None);
        assert!(
            (score - 1.0).abs() < 1e-4,
            "perfect fts should score 1.0, got {score}"
        );
    }

    #[test]
    fn all_zeros_scores_zero() {
        // fts=0, trgm=0, vec distance=2 (max distance → zero similarity)
        let score = fuse(Some(0.0), Some(0.0), Some(2.0));
        assert!(score < 1e-4, "expected ~0 but got {score}");
    }

    #[test]
    fn hybrid_perfect_match_scores_one() {
        let score = fuse(Some(1.0), Some(1.0), Some(0.0)); // vec dist=0 → sim=1
        assert!((score - 1.0).abs() < 1e-4, "got {score}");
    }

    #[test]
    fn missing_backends_redistribute_weight() {
        // fts only, perfect match
        let fts_only = fuse(Some(1.0), None, None);
        // trgm only, perfect match
        let trgm_only = fuse(None, Some(1.0), None);
        // Both should normalise to 1.0 (missing weight redistributed).
        assert!((fts_only - 1.0).abs() < 1e-4);
        assert!((trgm_only - 1.0).abs() < 1e-4);
    }

    #[test]
    fn vec_distance_normalised() {
        // cosine distance = 0 → perfect similarity → contributes W_VEC to score
        let score = fuse(None, None, Some(0.0));
        assert!((score - 1.0).abs() < 1e-4);

        // cosine distance = 2.0 → zero similarity
        let score = fuse(None, None, Some(2.0));
        assert!(score < 1e-4);
    }
}
