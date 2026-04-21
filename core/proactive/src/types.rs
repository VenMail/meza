//! Proactive suggestion types.
//!
//! A `ProactiveSuggestion` is one thing the AI thinks the user should do
//! right now, derived from the Mail Memory Map. It is always actionable
//! from the mobile app with a single tap.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use mezaam_mailmap::types::AccountId;
use mezaam_proto::UserId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SuggestionId(pub Uuid);

impl SuggestionId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for SuggestionId {
    fn default() -> Self {
        Self::new()
    }
}

/// The concrete action a suggestion recommends.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SuggestionKind {
    /// Draft a reply to a pending thread.
    DraftReply {
        thread_id: String,
        subject_summary: String,
        counterparty_label: String,
    },
    /// Draft a follow-up to a thread the user sent with no reply.
    DraftFollowUp {
        thread_id: String,
        subject_summary: String,
        counterparty_label: String,
        days_since_sent: u32,
    },
    /// Draft a cold-reconnect outreach to a dormant contact.
    DraftReconnect {
        contact_id: String,
        contact_label: String,
        days_since_last_contact: u32,
        suggested_topic: String,
    },
    /// Proactive outreach suggestion (new contact or growth opportunity).
    DraftOutreach {
        contact_label: String,
        reason: String,
    },
    /// No email action — a relationship or growth nudge surfaced as a
    /// notification (the existing M5/M4 path).
    GrowthNudge {
        action_label: String,
        dimension: String,
    },
}

/// Current state of a proactive suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionStatus {
    /// Surfaced but not yet acted on.
    Pending,
    /// User tapped to draft — draft is in progress.
    Drafting,
    /// Draft was sent or the action was completed.
    Acted,
    /// User dismissed this suggestion.
    Dismissed,
    /// Suggestion expired (stale MMM data).
    Expired,
}

/// One proactive suggestion produced by the hourly reasoning loop.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProactiveSuggestion {
    pub id: SuggestionId,
    pub user_id: UserId,
    pub account_id: AccountId,
    pub kind: SuggestionKind,
    /// One-sentence rationale shown in the UI ("You haven't replied to
    /// Acme Corp in 3 days" → never metric-cited, always human-framed).
    pub rationale: String,
    /// 0.0–1.0. Higher = more confident this matters to the user right now.
    pub confidence: f32,
    pub status: SuggestionStatus,
    pub generated_at_unix: i64,
}

impl ProactiveSuggestion {
    /// Short label for the primary action button in the mobile UI.
    pub fn cta_label(&self) -> &'static str {
        match &self.kind {
            SuggestionKind::DraftReply { .. } => "Reply",
            SuggestionKind::DraftFollowUp { .. } => "Follow up",
            SuggestionKind::DraftReconnect { .. } => "Reconnect",
            SuggestionKind::DraftOutreach { .. } => "Reach out",
            SuggestionKind::GrowthNudge { .. } => "Take action",
        }
    }
}
