//! Emergent nudge scheduler.
//!
//! Runs in response to user activity (end-of-turn, app-open), not on a
//! cron. Walks the user's closeness-sorted person list, scores current
//! cadence gaps, and emits at most one nudge per session / three per
//! day. Copy is **emotion-framed only** — any metric or shaming phrase
//! is a bug in the template catalog.
//!
//! See ADR 0013 for the rules. `docs/04-psychology.md` for the "why".

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use mezaam_memory::PersonId;
use mezaam_proto::UserId;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::cadence::{Cadence, CadenceError, GapClass};
use crate::closeness::{score as closeness_score, ClosenessScore, Signals};

/// Caps on nudge emission. Defaults match ADR 0013 + the psychology brief.
#[derive(Debug, Clone, Copy)]
pub struct SchedulerCaps {
    pub per_session: u32,
    pub per_day: u32,
    /// Minimum closeness for a person to be nudge-eligible. Below this
    /// we're talking about weak ties where the nudge would feel
    /// intrusive rather than welcome.
    pub min_closeness: f32,
    /// Snooze duration in seconds. If the user dismissed a nudge for a
    /// person within this window, we stay silent.
    pub suppression_window_secs: i64,
}

impl Default for SchedulerCaps {
    fn default() -> Self {
        Self {
            per_session: 1,
            per_day: 3,
            min_closeness: 0.4,
            suppression_window_secs: 24 * 60 * 60,
        }
    }
}

/// Errors from the scheduler. `Other(String)` is for data-source
/// failures the caller surfaces.
#[derive(Debug, Error)]
pub enum SchedulerError {
    #[error(transparent)]
    Cadence(#[from] CadenceError),
    #[error("scheduler: {0}")]
    Other(String),
}

/// One interaction between the user and a person. The scheduler
/// receives these from an [`InteractionSource`] provided by the caller.
///
/// `initiated_by_user` is used for reciprocity: `true` = user reached out,
/// `false` = person reached out to the user. Depth is the on-device
/// classifier's per-interaction signal in [0, 1].
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct InteractionRecord {
    pub at_unix: i64,
    pub initiated_by_user: bool,
    pub depth: f32,
}

/// Bundle of interactions for one person.
pub type InteractionLog = Vec<InteractionRecord>;

/// Source of per-person interaction logs. The production impl pulls from
/// the memory spine; tests inject a canned source.
#[async_trait]
pub trait InteractionSource: Send + Sync {
    /// Every (person, log) the user has on record. Order of people is
    /// whatever the caller gives us — the scheduler re-ranks by closeness.
    async fn per_person_logs(
        &self,
        user: UserId,
    ) -> Result<Vec<(PersonId, InteractionLog)>, SchedulerError>;
}

/// A nudge the scheduler is willing to surface. The gateway returns
/// these to the client, which renders the template and presents it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NudgeCandidate {
    pub person: PersonId,
    pub closeness: ClosenessScore,
    pub cadence: Cadence,
    pub gap_class: GapClass,
    pub copy: NudgeCopy,
}

/// Emotion-framed nudge copy. Never cites days, never shames. The
/// template engine renders these by substituting `{handle}` client-side
/// (the server never sees plaintext handles).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NudgeCopy {
    /// For PastHealthy triggered by recency-fall. "Thinking of {handle}?"
    ThinkingOf,
    /// For PastHealthy triggered by one-sided reciprocity. "Want to tell
    /// {handle} something?"
    WantToTell,
    /// For LongQuiet. Softer. "{handle}'s been on my mind too."
    OnMyMindToo,
}

impl NudgeCopy {
    /// The pattern with `{handle}` placeholder. Rendered client-side.
    /// Checked by the CI psychology-guardrails grep.
    #[must_use]
    pub const fn template(&self) -> &'static str {
        match self {
            Self::ThinkingOf => "thinking of {handle}?",
            Self::WantToTell => "want to tell {handle} something?",
            Self::OnMyMindToo => "{handle}'s been on my mind too.",
        }
    }
}

/// Serializable view of the scheduler's per-user counters. Lets the
/// gateway persist/restore day counts across restarts without exposing
/// the internals.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SchedulerSnapshot {
    pub per_session: HashMap<UserId, u32>,
    pub per_day: HashMap<UserId, u32>,
    /// Last suppression time per (user, person), unix seconds.
    pub suppressions: Vec<NudgeSuppression>,
}

/// A user-dismissed nudge. `until_unix = 0` means "end of the suppression
/// window"; populated by the scheduler itself.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct NudgeSuppression {
    pub user: UserId,
    pub person: PersonId,
    pub until_unix: i64,
}

/// The scheduler. Clone-cheap; counter state is per-process.
#[derive(Clone)]
pub struct EmergentScheduler {
    caps: SchedulerCaps,
    state: Arc<RwLock<State>>,
}

#[derive(Default)]
struct State {
    per_session: HashMap<UserId, u32>,
    per_day: HashMap<UserId, u32>,
    suppressions: HashMap<(UserId, PersonId), i64>,
}

impl EmergentScheduler {
    #[must_use]
    pub fn new(caps: SchedulerCaps) -> Self {
        Self {
            caps,
            state: Arc::new(RwLock::new(State::default())),
        }
    }

    /// Clear the per-session counter for a user. Call on app-open.
    pub fn new_session(&self, user: UserId) {
        let mut g = self.state.write();
        g.per_session.insert(user, 0);
    }

    /// Clear the per-day counter for a user. Call at midnight UTC from
    /// whatever runs scheduled maintenance.
    pub fn new_day(&self, user: UserId) {
        let mut g = self.state.write();
        g.per_day.insert(user, 0);
    }

    /// Record that the user dismissed a nudge for this person. The
    /// snooze holds for [`SchedulerCaps::suppression_window_secs`].
    pub fn suppress(&self, user: UserId, person: PersonId, now_unix: i64) {
        let until = now_unix.saturating_add(self.caps.suppression_window_secs);
        self.state
            .write()
            .suppressions
            .insert((user, person), until);
    }

    /// Walk the user's person list and produce at most one nudge under
    /// the session cap. Callers can invoke this at end-of-turn; it
    /// returns `None` when no nudge is appropriate.
    ///
    /// The algorithm:
    ///   1. Compute closeness for each person.
    ///   2. Filter to `closeness >= min_closeness`.
    ///   3. Classify each person's gap.
    ///   4. Filter to `PastHealthy` or `LongQuiet`.
    ///   5. Filter out suppressed persons.
    ///   6. Sort by `gap_ratio * closeness` (desc).
    ///   7. Take one — if session/day caps allow.
    pub async fn step<S: InteractionSource + ?Sized>(
        &self,
        user: UserId,
        source: &S,
        now_unix: i64,
    ) -> Result<Option<NudgeCandidate>, SchedulerError> {
        // Cap checks — cheap, do them up front.
        {
            let g = self.state.read();
            if g.per_session.get(&user).copied().unwrap_or(0) >= self.caps.per_session {
                return Ok(None);
            }
            if g.per_day.get(&user).copied().unwrap_or(0) >= self.caps.per_day {
                return Ok(None);
            }
        }

        let logs = source.per_person_logs(user).await?;
        let mut candidates: Vec<NudgeCandidate> = Vec::new();

        {
            let g = self.state.read();
            for (person, log) in logs {
                if log.is_empty() {
                    continue;
                }
                if let Some(until) = g.suppressions.get(&(user, person)) {
                    if *until > now_unix {
                        continue;
                    }
                }

                let contacts: Vec<i64> = log.iter().map(|r| r.at_unix).collect();
                let cadence = match Cadence::from_contacts_unix(&contacts, now_unix) {
                    Ok(c) => c,
                    Err(_) => continue,
                };
                let gap_class = GapClass::classify(&cadence);
                if gap_class == GapClass::Healthy {
                    continue;
                }

                let signals = derive_signals(&log, now_unix);
                let close = closeness_score(&signals);
                if close.value < self.caps.min_closeness {
                    continue;
                }

                let copy = pick_copy(gap_class, &close);
                candidates.push(NudgeCandidate {
                    person,
                    closeness: close,
                    cadence,
                    gap_class,
                    copy,
                });
            }
        }

        // Rank by gap_ratio * closeness, higher first.
        candidates.sort_by(|a, b| {
            let sa = a.cadence.gap_ratio() * a.closeness.value;
            let sb = b.cadence.gap_ratio() * b.closeness.value;
            sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
        });
        let pick = candidates.into_iter().next();
        if let Some(ref c) = pick {
            let mut g = self.state.write();
            *g.per_session.entry(user).or_insert(0) += 1;
            *g.per_day.entry(user).or_insert(0) += 1;
            // Record a short self-suppress so repeat calls within the
            // same turn don't pick the same person again.
            g.suppressions.insert(
                (user, c.person),
                now_unix.saturating_add(60 * 60), // 1h
            );
        }
        Ok(pick)
    }

    /// Export counters for persistence.
    #[must_use]
    pub fn snapshot(&self) -> SchedulerSnapshot {
        let g = self.state.read();
        SchedulerSnapshot {
            per_session: g.per_session.clone(),
            per_day: g.per_day.clone(),
            suppressions: g
                .suppressions
                .iter()
                .map(|((u, p), t)| NudgeSuppression {
                    user: *u,
                    person: *p,
                    until_unix: *t,
                })
                .collect(),
        }
    }

    /// Restore counters from a snapshot.
    pub fn restore(&self, snap: SchedulerSnapshot) {
        let mut g = self.state.write();
        g.per_session = snap.per_session;
        g.per_day = snap.per_day;
        g.suppressions = snap
            .suppressions
            .into_iter()
            .map(|s| ((s.user, s.person), s.until_unix))
            .collect();
    }
}

/// Derive [`Signals`] from a raw interaction log.
fn derive_signals(log: &[InteractionRecord], now_unix: i64) -> Signals {
    if log.is_empty() {
        return Signals::default();
    }
    let last = log.iter().max_by_key(|r| r.at_unix).unwrap().at_unix;
    let days_since_last = ((now_unix - last) as f32 / 86_400.0).max(0.0);

    let depth_mean = {
        let n = log.len() as f32;
        log.iter().map(|r| r.depth.clamp(0.0, 1.0)).sum::<f32>() / n
    };

    let user_side = log.iter().any(|r| r.initiated_by_user);
    let other_side = log.iter().any(|r| !r.initiated_by_user);
    let reciprocity_indicator = match (user_side, other_side) {
        (true, true) => 1.0,
        (true, false) | (false, true) => 0.5,
        (false, false) => 0.0,
    };

    let mut sorted: Vec<i64> = log.iter().map(|r| r.at_unix).collect();
    sorted.sort_unstable();
    let gaps: Vec<f32> = sorted
        .windows(2)
        .map(|w| (w[1] - w[0]) as f32 / 86_400.0)
        .collect();

    Signals {
        days_since_last: Some(days_since_last),
        depth_mean,
        reciprocity_indicator,
        inter_contact_gaps_days: gaps,
    }
}

fn pick_copy(gap: GapClass, close: &ClosenessScore) -> NudgeCopy {
    match gap {
        GapClass::LongQuiet => NudgeCopy::OnMyMindToo,
        GapClass::PastHealthy if close.reciprocity < 0.75 => NudgeCopy::WantToTell,
        _ => NudgeCopy::ThinkingOf,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    struct CannedSource {
        data: Vec<(PersonId, InteractionLog)>,
    }

    #[async_trait]
    impl InteractionSource for CannedSource {
        async fn per_person_logs(
            &self,
            _user: UserId,
        ) -> Result<Vec<(PersonId, InteractionLog)>, SchedulerError> {
            Ok(self.data.clone())
        }
    }

    fn log_every(
        n_days: i64,
        count: usize,
        now: i64,
        depth: f32,
        user_initiated: bool,
    ) -> InteractionLog {
        let mut out = Vec::new();
        for i in 0..count {
            let days_ago = (count - i) as i64 * n_days;
            out.push(InteractionRecord {
                at_unix: now - days_ago * DAY,
                initiated_by_user: user_initiated,
                depth,
            });
        }
        out
    }

    #[tokio::test]
    async fn no_nudge_for_healthy_cadence() {
        let s = EmergentScheduler::new(SchedulerCaps::default());
        let p = PersonId::new();
        let now = 100 * DAY;
        let source = CannedSource {
            data: vec![(p, log_every(7, 8, now, 0.7, true))],
        };
        let out = s.step(UserId::new(), &source, now).await.unwrap();
        assert!(out.is_none());
    }

    #[tokio::test]
    async fn nudge_fires_on_past_healthy_with_enough_closeness() {
        let s = EmergentScheduler::new(SchedulerCaps::default());
        let p = PersonId::new();
        let now = 200 * DAY;
        // Regular weekly contact for 8 weeks, then silence for 18 days.
        // Most recent contact at now - 18 days.
        let mut log = log_every(7, 8, now - 18 * DAY, 0.8, true);
        // Ensure both sides have initiated.
        log[1].initiated_by_user = false;
        let source = CannedSource {
            data: vec![(p, log)],
        };
        let user = UserId::new();
        let out = s.step(user, &source, now).await.unwrap().unwrap();
        assert_eq!(out.person, p);
        assert!(matches!(out.gap_class, GapClass::PastHealthy));
        assert!(out.closeness.value >= 0.4);
    }

    #[tokio::test]
    async fn per_session_cap_limits_to_one() {
        let s = EmergentScheduler::new(SchedulerCaps::default());
        let now = 500 * DAY;
        let mk = |p_offset_days: i64| -> (PersonId, InteractionLog) {
            let p = PersonId::new();
            let end = now - p_offset_days * DAY;
            let mut l = log_every(7, 8, end, 0.85, true);
            l[1].initiated_by_user = false;
            (p, l)
        };
        let source = CannedSource {
            data: vec![mk(18), mk(21), mk(25)],
        };
        let user = UserId::new();
        let first = s.step(user, &source, now).await.unwrap();
        let second = s.step(user, &source, now).await.unwrap();
        assert!(first.is_some());
        assert!(second.is_none(), "session cap should stop at 1");
    }

    #[tokio::test]
    async fn new_session_resets_per_session_cap() {
        let s = EmergentScheduler::new(SchedulerCaps::default());
        let now = 500 * DAY;
        let p = PersonId::new();
        let mut l = log_every(7, 8, now - 18 * DAY, 0.9, true);
        l[1].initiated_by_user = false;
        let source = CannedSource { data: vec![(p, l)] };
        let user = UserId::new();
        let first = s.step(user, &source, now).await.unwrap();
        assert!(first.is_some());
        s.new_session(user);
        // Even after reset, the self-suppression for this person lasts an
        // hour, so step with the same person should still be None.
        let same = s.step(user, &source, now).await.unwrap();
        assert!(same.is_none());
        // Advance past the self-suppression and retry.
        let later = s.step(user, &source, now + 2 * 60 * 60).await.unwrap();
        assert!(later.is_some());
    }

    #[tokio::test]
    async fn suppression_holds_for_24h() {
        let s = EmergentScheduler::new(SchedulerCaps::default());
        let now = 500 * DAY;
        let p = PersonId::new();
        let mut l = log_every(7, 8, now - 20 * DAY, 0.9, true);
        l[1].initiated_by_user = false;
        let source = CannedSource { data: vec![(p, l)] };
        let user = UserId::new();
        s.suppress(user, p, now);
        let within = s.step(user, &source, now + 60 * 60).await.unwrap();
        assert!(within.is_none());
        // Past the window + past any auto self-suppression.
        let past = s.step(user, &source, now + 25 * 60 * 60).await.unwrap();
        assert!(past.is_some());
    }

    #[tokio::test]
    async fn low_closeness_is_not_nudged() {
        let s = EmergentScheduler::new(SchedulerCaps::default());
        let p = PersonId::new();
        let now = 200 * DAY;
        // Low depth + one-sided + old contact → closeness < 0.4.
        let mut log = log_every(30, 3, now - 100 * DAY, 0.0, false);
        // Keep one-sided.
        for r in &mut log {
            r.initiated_by_user = false;
        }
        let source = CannedSource {
            data: vec![(p, log)],
        };
        let out = s.step(UserId::new(), &source, now).await.unwrap();
        assert!(out.is_none(), "weak tie should not be nudged");
    }

    #[tokio::test]
    async fn copy_selection_rules() {
        let close = ClosenessScore {
            value: 0.8,
            recency: 0.8,
            depth: 0.8,
            reciprocity: 1.0,
            consistency: 0.8,
        };
        assert_eq!(
            pick_copy(GapClass::LongQuiet, &close),
            NudgeCopy::OnMyMindToo
        );
        assert_eq!(
            pick_copy(GapClass::PastHealthy, &close),
            NudgeCopy::ThinkingOf
        );
        let one_sided = ClosenessScore {
            reciprocity: 0.5,
            ..close
        };
        assert_eq!(
            pick_copy(GapClass::PastHealthy, &one_sided),
            NudgeCopy::WantToTell
        );
    }

    #[test]
    fn copy_templates_are_emotion_framed_never_metric_cited() {
        for c in [
            NudgeCopy::ThinkingOf,
            NudgeCopy::WantToTell,
            NudgeCopy::OnMyMindToo,
        ] {
            let t = c.template().to_lowercase();
            assert!(!t.contains("days"));
            assert!(!t.contains("streak"));
            assert!(!t.contains("you haven't"));
            assert!(!t.contains("it's been"));
            assert!(t.contains("{handle}"));
        }
    }

    #[tokio::test]
    async fn snapshot_and_restore_round_trip() {
        let s = EmergentScheduler::new(SchedulerCaps::default());
        let user = UserId::new();
        let p = PersonId::new();
        s.suppress(user, p, 1_000_000);
        let snap = s.snapshot();
        let s2 = EmergentScheduler::new(SchedulerCaps::default());
        s2.restore(snap.clone());
        let snap2 = s2.snapshot();
        assert_eq!(snap.suppressions, snap2.suppressions);
    }
}
