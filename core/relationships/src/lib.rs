//! M4 relationships engine: closeness scoring, cadence learning,
//! emergent nudge scheduler.
//!
//! Algorithm + constants pinned by [ADR 0013](../../docs/adr/0013-closeness-cadence-emergent-scheduler.md).
//! Psychology constraints from `docs/04-psychology.md`:
//!
//!   * No metric-cited nudges (no "N days since…").
//!   * No streaks, badges, leaderboards.
//!   * Depth over frequency.
//!   * Silence respected: strict per-session + per-day nudge caps.
//!
//! This crate exposes three things:
//!
//!   * [`closeness::score`] — pure function over a small `Signals`
//!     struct; bounded in [0, 1].
//!   * [`cadence::Cadence`] — median-based learned target + gap
//!     classification.
//!   * [`scheduler::EmergentScheduler`] — walks a user's person list
//!     and emits zero-or-more [`NudgeCandidate`]s honoring the caps.
//!
//! Everything is allocation-light and deterministic: tests run offline
//! with no external services. The data the scheduler needs (interaction
//! log per person) is provided by a [`scheduler::InteractionSource`] so
//! the crate does not reach into storage directly.

pub mod closeness;
pub mod cadence;
pub mod scheduler;

pub use cadence::{Cadence, CadenceError, GapClass, MIN_CADENCE_DAYS, WINDOW_INTERACTIONS};
pub use closeness::{score as closeness_score, ClosenessScore, Signals};
pub use scheduler::{
    EmergentScheduler, InteractionLog, InteractionRecord, InteractionSource, NudgeCandidate,
    NudgeCopy, NudgeSuppression, SchedulerCaps, SchedulerError, SchedulerSnapshot,
};
