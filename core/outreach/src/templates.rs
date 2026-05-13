//! Outreach message templates.
//!
//! These are L4 templates in the cache-ladder sense: deterministic,
//! slot-filled, emotion-framed, **never** cite metrics. The copy is
//! enforced by the CI psychology-guardrails grep (`.github/workflows/budgets.yml`).
//!
//! Server-side templates do **NOT** include plaintext handles. They
//! use the `{handle}` marker, which the client substitutes locally.

use mezaam_relationships::NudgeCopy;
use serde::{Deserialize, Serialize};

/// An outreach-specific template variant. Distinct from nudges because
/// the message voice is different — a nudge is Meza talking TO the
/// user; an outreach draft is Meza drafting the user's message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutreachTemplate {
    /// Gentle check-in. "Hey {handle}, been thinking about you."
    CheckIn,
    /// A two-line note with a small offer. "Hey {handle} — want to
    /// catch up this week?"
    CatchUp,
    /// Specific recall — "Hey {handle}, something reminded me of
    /// {topic}." The `topic` slot is filled on-device from a memory
    /// snippet the companion retrieved.
    RecallTopic,
    /// First-contact message. Deliberately simple.
    FirstHello,
}

impl OutreachTemplate {
    /// The pattern with `{handle}` (always) and optional `{topic}`
    /// (only for [`OutreachTemplate::RecallTopic`]) placeholders.
    #[must_use]
    pub const fn pattern(self) -> &'static str {
        match self {
            Self::CheckIn => "hey {handle}, been thinking about you.",
            Self::CatchUp => "hey {handle} — want to catch up this week?",
            Self::RecallTopic => "hey {handle}, something reminded me of {topic}.",
            Self::FirstHello => "hi {handle} — thinking of you.",
        }
    }

    /// Whether this template needs a `{topic}` substitution.
    #[must_use]
    pub const fn needs_topic(self) -> bool {
        matches!(self, Self::RecallTopic)
    }
}

/// Map a nudge copy variant to the default outreach template. The UI
/// can override, but this is the opinionated default the engine uses
/// when called without an explicit template.
#[must_use]
pub const fn nudge_to_draft_copy(n: NudgeCopy) -> OutreachTemplate {
    match n {
        NudgeCopy::ThinkingOf => OutreachTemplate::CheckIn,
        NudgeCopy::WantToTell => OutreachTemplate::CatchUp,
        NudgeCopy::OnMyMindToo => OutreachTemplate::CheckIn,
    }
}

/// Render a template with the given handle (and optional topic). Used
/// client-side; the server does NOT call this in production because it
/// would require plaintext handles. Provided here so tests + the dev
/// harness can exercise the full path.
///
/// Panics if the template requires a topic but `topic` is `None`.
#[must_use]
pub fn render_handle(template: OutreachTemplate, handle: &str, topic: Option<&str>) -> String {
    let mut s = template.pattern().to_string();
    s = s.replace("{handle}", handle);
    if template.needs_topic() {
        let t = topic.expect("RecallTopic needs a topic slot");
        s = s.replace("{topic}", t);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_contains_handle_placeholder() {
        for t in [
            OutreachTemplate::CheckIn,
            OutreachTemplate::CatchUp,
            OutreachTemplate::RecallTopic,
            OutreachTemplate::FirstHello,
        ] {
            assert!(t.pattern().contains("{handle}"));
        }
    }

    #[test]
    fn templates_never_cite_metrics_or_shame() {
        let banned = [
            "days",
            "streak",
            "you haven't",
            "it's been",
            "falling behind",
        ];
        for t in [
            OutreachTemplate::CheckIn,
            OutreachTemplate::CatchUp,
            OutreachTemplate::RecallTopic,
            OutreachTemplate::FirstHello,
        ] {
            let lower = t.pattern().to_lowercase();
            for b in banned {
                assert!(!lower.contains(b), "template {t:?} contains banned '{b}'");
            }
        }
    }

    #[test]
    fn render_substitutes_handle() {
        let s = render_handle(OutreachTemplate::CheckIn, "Kemi", None);
        assert_eq!(s, "hey Kemi, been thinking about you.");
    }

    #[test]
    fn render_substitutes_topic_for_recall() {
        let s = render_handle(
            OutreachTemplate::RecallTopic,
            "Ade",
            Some("the Lisbon trip"),
        );
        assert_eq!(s, "hey Ade, something reminded me of the Lisbon trip.");
    }

    #[test]
    #[should_panic]
    fn render_recall_without_topic_panics() {
        let _ = render_handle(OutreachTemplate::RecallTopic, "Ade", None);
    }

    #[test]
    fn nudge_mapping_covers_every_nudge_copy() {
        assert_eq!(
            nudge_to_draft_copy(NudgeCopy::ThinkingOf),
            OutreachTemplate::CheckIn
        );
        assert_eq!(
            nudge_to_draft_copy(NudgeCopy::WantToTell),
            OutreachTemplate::CatchUp
        );
        assert_eq!(
            nudge_to_draft_copy(NudgeCopy::OnMyMindToo),
            OutreachTemplate::CheckIn
        );
    }
}
