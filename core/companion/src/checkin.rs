//! Daily adaptive check-in planner — M5.
//!
//! Picks a target duration and opener for the day's check-in based on
//! context. Per `docs/04-psychology.md`: 20 seconds to 3 minutes,
//! **never scripted**, emotion-framed only, no guilt copy, silence is
//! respected.
//!
//! The planner is pure: it takes a small signals struct and returns a
//! [`CheckinPlan`]. The Companion drives the resulting plan through the
//! router + STT/TTS in normal flow; this module does not speak to the
//! user directly.
//!
//! Key decisions baked in:
//!
//!   * If the user opened the app and immediately said something, no
//!     check-in is planned — the user is already leading.
//!   * If there's an active nudge queued for this session, the check-in
//!     routes to the nudge instead of a generic opener.
//!   * If there's a high-confidence resurfacing pick available, the
//!     check-in opens with *that*. Variable reward, ethical — never
//!     "you haven't…".
//!   * Otherwise the planner picks a short opener and a bounded
//!     duration based on time-of-day + recent engagement.

use serde::{Deserialize, Serialize};

/// Caller-supplied context for the planner.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CheckinSignals {
    /// Hours since the user last opened the app. 0.0 on first open of the day.
    pub hours_since_last_open: f32,
    /// Current local hour (0-23). Drives time-of-day tilt.
    pub local_hour: u8,
    /// Whether the user spoke within N ms of opening the app. If so,
    /// we stay quiet and let them lead. Computed on-device.
    pub user_led_open: bool,
    /// Whether the emergent scheduler has a nudge queued.
    pub nudge_queued: bool,
    /// Whether a resurfacing pick is available.
    pub resurface_available: bool,
    /// Rolling 7-day engagement score from the client in [0, 1]. Used
    /// only to *shorten* check-ins for engaged users — never to pressure
    /// disengaged ones.
    pub rolling_engagement: f32,
}

impl Default for CheckinSignals {
    fn default() -> Self {
        Self {
            hours_since_last_open: 12.0,
            local_hour: 9,
            user_led_open: false,
            nudge_queued: false,
            resurface_available: false,
            rolling_engagement: 0.5,
        }
    }
}

/// Opener variant. Copy is emotion-framed, never metric-cited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckinOpener {
    /// "mm, hey." The baseline. Used when nothing else fits.
    GentleHello,
    /// "morning." / "evening." Time-of-day tuned.
    TimeOfDay,
    /// "I was just thinking about you." Used when a resurface is ready.
    JustThinking,
    /// Pass-through to a queued nudge.
    Nudge,
    /// User spoke first — we stay silent.
    UserLeads,
}

impl CheckinOpener {
    /// Template with `{handle?}` placeholder where applicable. Client
    /// renders; server never sees plaintext handles.
    #[must_use]
    pub const fn template(self) -> &'static str {
        match self {
            Self::GentleHello => "mm, hey.",
            Self::TimeOfDay => "{time_of_day}.",
            Self::JustThinking => "i was just thinking about you.",
            Self::Nudge => "{nudge}",
            Self::UserLeads => "",
        }
    }
}

/// The plan a check-in will execute.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CheckinPlan {
    pub opener: CheckinOpener,
    /// Target duration in seconds. Bounded [0, 180]. 0 means "silent".
    pub target_duration_secs: u32,
    /// Whether the client should enable continuous listening
    /// immediately after the opener (vs wait for a wake word).
    pub open_mic_after_opener: bool,
}

impl CheckinPlan {
    pub const SILENT: Self = Self {
        opener: CheckinOpener::UserLeads,
        target_duration_secs: 0,
        open_mic_after_opener: true,
    };
}

/// Decide what to do. Pure, deterministic.
#[must_use]
pub fn plan(s: &CheckinSignals) -> CheckinPlan {
    // Rule 1: user led. Silence.
    if s.user_led_open {
        return CheckinPlan::SILENT;
    }

    // Rule 2: nudge queued. The nudge carries its own copy; we just
    // route to it. Duration is a short "invitation" — the user picks up
    // the thread or not.
    if s.nudge_queued {
        return CheckinPlan {
            opener: CheckinOpener::Nudge,
            target_duration_secs: 40,
            open_mic_after_opener: true,
        };
    }

    // Rule 3: resurface available. Warm, short open.
    if s.resurface_available {
        return CheckinPlan {
            opener: CheckinOpener::JustThinking,
            target_duration_secs: 60,
            open_mic_after_opener: true,
        };
    }

    // Rule 4: time-of-day hello. Short.
    //
    // Long gaps since last open → slightly longer opener (gives the
    // user time to re-orient). Capped at 90s; the brief demands we
    // never exceed 3 minutes but this is *check-in*, not conversation.
    let base = 20u32;
    let gap_bump = match s.hours_since_last_open {
        h if h < 6.0 => 0,
        h if h < 24.0 => 10,
        h if h < 72.0 => 30,
        _ => 45,
    };
    let engagement_trim = (s.rolling_engagement.clamp(0.0, 1.0) * 20.0) as u32;
    let duration = (base + gap_bump)
        .saturating_sub(engagement_trim)
        .clamp(15, 90);

    let opener = if is_greeting_hour(s.local_hour) {
        CheckinOpener::TimeOfDay
    } else {
        CheckinOpener::GentleHello
    };
    CheckinPlan {
        opener,
        target_duration_secs: duration,
        open_mic_after_opener: true,
    }
}

fn is_greeting_hour(h: u8) -> bool {
    matches!(h, 5..=10 | 17..=22)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_led_open_produces_silent_plan() {
        let s = CheckinSignals {
            user_led_open: true,
            ..CheckinSignals::default()
        };
        assert_eq!(plan(&s), CheckinPlan::SILENT);
    }

    #[test]
    fn nudge_takes_priority_over_resurface_and_gentle() {
        let s = CheckinSignals {
            nudge_queued: true,
            resurface_available: true,
            ..CheckinSignals::default()
        };
        let p = plan(&s);
        assert_eq!(p.opener, CheckinOpener::Nudge);
        assert!(p.open_mic_after_opener);
    }

    #[test]
    fn resurface_beats_plain_greeting() {
        let s = CheckinSignals {
            resurface_available: true,
            ..CheckinSignals::default()
        };
        assert_eq!(plan(&s).opener, CheckinOpener::JustThinking);
    }

    #[test]
    fn greeting_hour_picks_time_of_day_opener() {
        let mut s = CheckinSignals::default();
        s.local_hour = 9;
        assert_eq!(plan(&s).opener, CheckinOpener::TimeOfDay);
        s.local_hour = 19;
        assert_eq!(plan(&s).opener, CheckinOpener::TimeOfDay);
    }

    #[test]
    fn non_greeting_hour_picks_gentle_hello() {
        let mut s = CheckinSignals::default();
        s.local_hour = 3;
        assert_eq!(plan(&s).opener, CheckinOpener::GentleHello);
        s.local_hour = 14;
        assert_eq!(plan(&s).opener, CheckinOpener::GentleHello);
    }

    #[test]
    fn longer_gap_leads_to_longer_opener_up_to_cap() {
        let short = plan(&CheckinSignals {
            hours_since_last_open: 1.0,
            rolling_engagement: 0.0,
            ..CheckinSignals::default()
        });
        let long = plan(&CheckinSignals {
            hours_since_last_open: 200.0,
            rolling_engagement: 0.0,
            ..CheckinSignals::default()
        });
        assert!(long.target_duration_secs > short.target_duration_secs);
        assert!(long.target_duration_secs <= 90);
    }

    #[test]
    fn high_engagement_trims_duration() {
        let low = plan(&CheckinSignals {
            rolling_engagement: 0.0,
            hours_since_last_open: 24.0,
            ..CheckinSignals::default()
        });
        let high = plan(&CheckinSignals {
            rolling_engagement: 0.9,
            hours_since_last_open: 24.0,
            ..CheckinSignals::default()
        });
        assert!(high.target_duration_secs < low.target_duration_secs);
    }

    #[test]
    fn duration_is_always_in_15_to_90_band_when_not_silent() {
        for engagement in [0.0, 0.5, 1.0] {
            for gap in [0.5, 10.0, 100.0, 500.0] {
                let p = plan(&CheckinSignals {
                    rolling_engagement: engagement,
                    hours_since_last_open: gap,
                    ..CheckinSignals::default()
                });
                assert!(p.target_duration_secs >= 15);
                assert!(p.target_duration_secs <= 90);
            }
        }
    }

    #[test]
    fn no_template_cites_metrics_or_shames() {
        let banned = ["days", "streak", "you haven't", "falling behind"];
        for opener in [
            CheckinOpener::GentleHello,
            CheckinOpener::TimeOfDay,
            CheckinOpener::JustThinking,
            CheckinOpener::Nudge,
            CheckinOpener::UserLeads,
        ] {
            let t = opener.template().to_lowercase();
            for b in banned {
                assert!(!t.contains(b), "opener {opener:?} contains banned '{b}'");
            }
        }
    }
}
