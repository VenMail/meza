//! Daily digest — the "morning briefing" Meza delivers as either a set
//! of swipeable flash cards or a single audio track.
//!
//! The digest is **not** a mailbox view. It's the distilled "what
//! mattered while you were away", composed from three streams:
//!
//!   1. **Mail** — triage verdicts from [`mezaam_triage`]: who reached
//!      out, urgent replies waiting, important bills, the single
//!      headline from each newsletter the user actually reads.
//!   2. **People** — closeness-graph gaps worth nudging (from M4
//!      relationships). "You haven't heard from Ben in three weeks —
//!      he just had a birthday."
//!   3. **Growth** — one actionable nudge from `mezaam-growth` (career
//!      event + suggested next step), bounded to at most one per day.
//!
//! The output is a `Digest` struct of 3–7 `Card`s. Every card has:
//!
//!   * A **headline** (≤ 60 chars, speakable on its own).
//!   * A **body** (≤ 280 chars, the one-paragraph version).
//!   * An optional **spoken_line** (what TTS says — often less formal
//!     than the body, since speaking vs. reading register differs).
//!   * An **intent** the UI can dispatch when the user acts on the card.
//!
//! The digest is **pure**: no network, no clock inside this crate. The
//! caller passes in the current time and the already-gathered inputs.
//! That keeps it trivially testable and lets the same code run in the
//! gateway (morning cron) or the Flutter isolate (offline fallback).

pub mod card;
pub mod compose;

pub use card::{Card, CardKind, CardIntent, Digest};
pub use compose::{compose, DigestInputs};

/// Maximum cards we'll ever ship in a single digest. Seven means the
/// user can flip through them in under 40 seconds at a leisurely 5s
/// per card — which is the cap the UX brief sets on "one bounded
/// morning moment".
pub const MAX_CARDS: usize = 7;

/// Minimum cards before we bother showing a digest at all. If the
/// composer can't find three worthwhile things to say, it returns
/// `None` — silence is a feature, not a bug.
pub const MIN_CARDS: usize = 3;
