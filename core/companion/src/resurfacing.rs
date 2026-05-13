//! Memory resurfacing — M5.
//!
//! Picks a single past memory to surface at an appropriate moment. Follows
//! `docs/04-psychology.md` strictly:
//!
//!   * **Ethical variable reward.** The pick is not random-random — it is
//!     biased toward emotionally relevant + genuinely-old memories so the
//!     user feels "oh, I can't believe you remembered that," not "why is
//!     this popping up."
//!   * **No novelty-for-its-own-sake.** A memory from yesterday is not a
//!     resurface. Minimum age is 14 days.
//!   * **No re-resurface.** A memory shown in the last N days is
//!     suppressed. N defaults to 30.
//!   * **Caps.** At most one resurface per user per day. Session cap is 1
//!     — the companion picks the moment, the UI never asks "show me
//!     another."
//!   * **Respect silence.** If the user is mid-conversation about
//!     something heavy, no resurface. Caller passes a `mood` gate.
//!
//! The engine takes a pre-fetched list of memory candidates (the caller
//! is the Companion, which already retrieves around the current topic)
//! and a small per-user suppression set. Both inputs are small — caps
//! ensure the work here stays O(n) with n ≤ 64.

use std::collections::HashMap;
use std::sync::Arc;

use mezaam_memory::{MemoryId, MemorySnippet};
use mezaam_proto::UserId;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Caller-supplied mood hint. Resurfacing is **skipped** when the user is
/// actively in a heavy moment; the companion computes this from the
/// current intent classifier + recent turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResurfaceMood {
    /// User is in a neutral/positive moment — resurfacing OK.
    Open,
    /// User is being emotional/vulnerable — no surfacing.
    Heavy,
    /// User is giving a direct command — no surfacing.
    Focused,
}

/// Candidate memory with the metadata the ranker needs. The caller
/// populates `age_days` and `emotional_valence` from the on-device
/// classifier; the server never sees plaintext so it cannot derive
/// these itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResurfaceCandidate {
    /// The snippet the Companion already retrieved.
    pub snippet: MemorySnippet,
    /// Days since this memory was captured.
    pub age_days: f32,
    /// On-device classifier output in [0, 1] — higher = more emotionally
    /// loaded (positive or negative).
    pub emotional_valence: f32,
}

#[derive(Debug, Error)]
pub enum ResurfacingError {
    #[error("resurfacing: capacity exceeded — candidates bounded at {0}")]
    TooManyCandidates(usize),
    #[error("resurfacing: per-day cap reached")]
    DailyCapReached,
}

/// Configuration. Constants pinned to psychology brief; see docs/04-*.md.
#[derive(Debug, Clone, Copy)]
pub struct ResurfacingCaps {
    /// A memory below this age is never resurfaced (too fresh).
    pub min_age_days: f32,
    /// A memory we've surfaced within this window is suppressed.
    pub suppression_days: f32,
    /// Per-user per-day cap.
    pub per_day: u32,
    /// Upper bound on candidates per call — keeps cost O(n).
    pub max_candidates: usize,
    /// Minimum emotional valence to qualify. 0.0 means "any memory";
    /// raising it concentrates picks on memories that actually matter.
    pub min_valence: f32,
}

impl Default for ResurfacingCaps {
    fn default() -> Self {
        Self {
            min_age_days: 14.0,
            suppression_days: 30.0,
            per_day: 1,
            max_candidates: 64,
            min_valence: 0.2,
        }
    }
}

/// A picked memory ready for the UI to render. The client renders with
/// Fraunces SOFT axis + emotion cue copy per `docs/11-ui-ux-brief.md`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResurfacePick {
    pub memory_id: MemoryId,
    pub snippet: MemorySnippet,
    pub age_days: f32,
    pub score: f32,
}

/// Per-user resurfacing state — per-day counter + "what we surfaced
/// recently" suppression. Clone-cheap.
#[derive(Clone, Default)]
pub struct ResurfacingState {
    inner: Arc<RwLock<StateInner>>,
}

#[derive(Default)]
struct StateInner {
    per_day: HashMap<UserId, (i64, u32)>, // (day_bucket_utc, count)
    recent: HashMap<(UserId, MemoryId), i64>,
}

impl ResurfacingState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Roll per-day counters into a fresh UTC day bucket. Called by the
    /// workers/scheduler maintenance pass.
    pub fn roll_day(&self, now_unix: i64) {
        let day = day_bucket(now_unix);
        let mut g = self.inner.write();
        for (_, v) in g.per_day.iter_mut() {
            if v.0 != day {
                *v = (day, 0);
            }
        }
    }

    /// Prune entries older than the suppression window.
    pub fn prune_suppressions(&self, cutoff_unix: i64) {
        let mut g = self.inner.write();
        g.recent.retain(|_, at| *at > cutoff_unix);
    }

    fn is_suppressed(
        &self,
        user: UserId,
        memory: MemoryId,
        now_unix: i64,
        window_secs: i64,
    ) -> bool {
        match self.inner.read().recent.get(&(user, memory)) {
            Some(at) => now_unix - at < window_secs,
            None => false,
        }
    }

    fn record(&self, user: UserId, memory: MemoryId, now_unix: i64) {
        let mut g = self.inner.write();
        g.recent.insert((user, memory), now_unix);
    }

    fn per_day_count(&self, user: UserId, now_unix: i64) -> u32 {
        let day = day_bucket(now_unix);
        match self.inner.read().per_day.get(&user) {
            Some((d, n)) if *d == day => *n,
            _ => 0,
        }
    }

    fn bump_per_day(&self, user: UserId, now_unix: i64) {
        let day = day_bucket(now_unix);
        let mut g = self.inner.write();
        let slot = g.per_day.entry(user).or_insert((day, 0));
        if slot.0 != day {
            *slot = (day, 0);
        }
        slot.1 += 1;
    }
}

fn day_bucket(unix: i64) -> i64 {
    unix.div_euclid(86_400)
}

/// Pick a memory to resurface. Returns `Ok(None)` when nothing is
/// appropriate (common case — silence is respected).
pub fn pick(
    user: UserId,
    mood: ResurfaceMood,
    candidates: &[ResurfaceCandidate],
    state: &ResurfacingState,
    caps: ResurfacingCaps,
    now_unix: i64,
) -> Result<Option<ResurfacePick>, ResurfacingError> {
    if candidates.len() > caps.max_candidates {
        return Err(ResurfacingError::TooManyCandidates(caps.max_candidates));
    }
    // Silence rule: heavy / focused moods skip resurfacing entirely.
    if mood != ResurfaceMood::Open {
        return Ok(None);
    }
    if state.per_day_count(user, now_unix) >= caps.per_day {
        return Ok(None); // Silent skip — not an error.
    }

    let suppression_secs = (caps.suppression_days * 86_400.0) as i64;
    let mut best: Option<(f32, &ResurfaceCandidate)> = None;
    for c in candidates {
        if c.age_days < caps.min_age_days {
            continue;
        }
        if c.emotional_valence < caps.min_valence {
            continue;
        }
        if state.is_suppressed(user, c.snippet.memory_id, now_unix, suppression_secs) {
            continue;
        }
        let score = resurface_score(c);
        if best.map_or(true, |(s, _)| score > s) {
            best = Some((score, c));
        }
    }

    let Some((score, pick)) = best else {
        return Ok(None);
    };
    state.record(user, pick.snippet.memory_id, now_unix);
    state.bump_per_day(user, now_unix);
    Ok(Some(ResurfacePick {
        memory_id: pick.snippet.memory_id,
        snippet: pick.snippet.clone(),
        age_days: pick.age_days,
        score,
    }))
}

/// Score a candidate — higher = better surface. Blend:
///
/// * Emotional valence (0.5 weight) — the moment-of-worth-remembering.
/// * Age sweet-spot (0.35 weight) — peak around ~180 days, decay either way.
///   Too fresh → not a "resurface"; too ancient → possibly painful.
/// * Retrieval nearness (0.15 weight) — some topical relevance so the
///   surface doesn't feel random, but weighted low so we're not doing
///   Q&A.
#[must_use]
fn resurface_score(c: &ResurfaceCandidate) -> f32 {
    let valence = c.emotional_valence.clamp(0.0, 1.0);
    let age_sweet = age_sweetspot(c.age_days);
    // MemorySnippet.score is cosine distance in the snippet's own terms —
    // 0 = identical. We invert to "nearness".
    let nearness = (1.0 - c.snippet.score.clamp(0.0, 2.0) * 0.5).clamp(0.0, 1.0);
    0.50 * valence + 0.35 * age_sweet + 0.15 * nearness
}

/// Age sweetspot: Gaussian-ish bump peaking at ~180d, falling off on
/// both sides. Keeps picks in the "meaningful but not raw" band.
fn age_sweetspot(days: f32) -> f32 {
    let peak = 180.0;
    let sigma = 120.0;
    let d = days - peak;
    (-(d * d) / (2.0 * sigma * sigma)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_memory::MemorySnippet;

    fn snip(id: MemoryId, score: f32) -> MemorySnippet {
        MemorySnippet {
            memory_id: id,
            content_ciphertext: vec![0u8; 32],
            content_nonce: [0; 24],
            labels: vec![],
            score,
        }
    }

    fn candidate(age_days: f32, valence: f32, dist: f32) -> ResurfaceCandidate {
        ResurfaceCandidate {
            snippet: snip(MemoryId::new(), dist),
            age_days,
            emotional_valence: valence,
        }
    }

    #[test]
    fn too_fresh_memory_is_skipped() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let cand = candidate(3.0, 0.9, 0.1);
        let out = pick(
            user,
            ResurfaceMood::Open,
            &[cand],
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap();
        assert!(out.is_none());
    }

    #[test]
    fn heavy_mood_returns_none() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let cand = candidate(200.0, 0.8, 0.1);
        let out = pick(
            user,
            ResurfaceMood::Heavy,
            &[cand],
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap();
        assert!(out.is_none());
    }

    #[test]
    fn picks_highest_scoring_candidate() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let weak = candidate(200.0, 0.3, 0.5);
        let strong = candidate(180.0, 0.9, 0.1);
        let picks = vec![weak.clone(), strong.clone()];
        let out = pick(
            user,
            ResurfaceMood::Open,
            &picks,
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap()
        .unwrap();
        assert_eq!(out.memory_id, strong.snippet.memory_id);
    }

    #[test]
    fn per_day_cap_limits_to_one() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let cands = vec![
            candidate(100.0, 0.9, 0.1),
            candidate(200.0, 0.9, 0.1),
            candidate(300.0, 0.9, 0.1),
        ];
        let first = pick(
            user,
            ResurfaceMood::Open,
            &cands,
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap();
        assert!(first.is_some());
        let second = pick(
            user,
            ResurfaceMood::Open,
            &cands,
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap();
        assert!(second.is_none(), "day cap should prevent a second pick");
    }

    #[test]
    fn suppressed_memory_is_not_repicked() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let cand = candidate(180.0, 0.9, 0.1);
        let picks = vec![cand.clone()];
        let _ = pick(
            user,
            ResurfaceMood::Open,
            &picks,
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap();
        // Advance a day so per-day cap doesn't confound this test.
        let later = 2 * 86_400;
        let again = pick(
            user,
            ResurfaceMood::Open,
            &picks,
            &state,
            ResurfacingCaps::default(),
            later,
        )
        .unwrap();
        assert!(again.is_none());
    }

    #[test]
    fn too_many_candidates_is_rejected() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let mut cands = Vec::new();
        for _ in 0..200 {
            cands.push(candidate(200.0, 0.9, 0.1));
        }
        let err = pick(
            user,
            ResurfaceMood::Open,
            &cands,
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap_err();
        assert!(matches!(err, ResurfacingError::TooManyCandidates(_)));
    }

    #[test]
    fn age_sweetspot_is_highest_around_180_days() {
        let at_peak = age_sweetspot(180.0);
        let fresh = age_sweetspot(30.0);
        let ancient = age_sweetspot(2000.0);
        assert!(at_peak > fresh);
        assert!(at_peak > ancient);
        assert!((at_peak - 1.0).abs() < 1e-6);
    }

    #[test]
    fn prune_suppressions_drops_old_rows() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let mem = MemoryId::new();
        state.record(user, mem, 100);
        assert!(state.is_suppressed(user, mem, 200, 1_000));
        state.prune_suppressions(150);
        assert!(!state.is_suppressed(user, mem, 200, 1_000));
    }

    #[test]
    fn low_valence_candidates_filtered_out() {
        let user = UserId::new();
        let state = ResurfacingState::new();
        let cand = candidate(180.0, 0.05, 0.1); // below default min_valence
        let out = pick(
            user,
            ResurfaceMood::Open,
            &[cand],
            &state,
            ResurfacingCaps::default(),
            0,
        )
        .unwrap();
        assert!(out.is_none());
    }
}
