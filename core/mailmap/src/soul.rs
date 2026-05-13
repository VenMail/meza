//! Soul Profile — the persistent model of who the user is.
//!
//! The soul profile is not a snapshot of inbox *state* (that is the MMM).
//! It is the *character* behind the inbox: who this person is, how they
//! communicate, what they normally reach out to others for, and what others
//! normally come to *them* for.
//!
//! ## Why "soul"
//!
//! The inbox is the most honest signal we have about someone's professional
//! life. Aggregated over months, it reveals patterns that the person
//! themselves may not have articulated: "I am the person my network calls
//! when they need a warm introduction" or "most of my outreach is to push
//! partnerships forward." This model makes every proactive suggestion and
//! every draft the AI produces feel like it *actually knows the user*.
//!
//! ## Update cadence
//!
//! - Built on first inbox scan (≥ 30 threads analysed by the LLM).
//! - Refreshed every 14 days or whenever email volume since last refresh
//!   exceeds 200 new threads.
//! - Never overwritten wholesale — each refresh is a delta over the previous
//!   version (version counter increments, previous version archived).
//!
//! ## Privacy
//!
//! All text in this struct has passed PII redaction. The `role_hint` and
//! `industry_hint` fields are inferred from email signatures and subject
//! patterns — they are descriptive labels, not legal name or employer.

use serde::{Deserialize, Serialize};

use crate::types::AccountId;
use mezaam_proto::UserId;

/// The full soul profile for one account.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoulProfile {
    pub user_id: UserId,
    pub account_id: AccountId,
    /// Who this person is, inferred from their outbound communication.
    pub identity: IdentitySummary,
    /// Top themes in messages *they* initiate (sorted by frequency desc).
    pub outreach_patterns: Vec<CommunicationTheme>,
    /// Top themes in messages that come *to* them (sorted by frequency desc).
    pub inbound_patterns: Vec<CommunicationTheme>,
    /// Relationships that have appeared at least twice in the inbox.
    pub relationships: Vec<RelationshipSummary>,
    /// Monotonically increasing counter. Clients can detect staleness by
    /// comparing against the version stored in `soul_profile` table.
    pub version: u32,
    /// Unix seconds of last LLM inference pass.
    pub refreshed_at_unix: i64,
}

/// Who the person is, inferred from email signatures and outbound patterns.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IdentitySummary {
    /// e.g. "Founder at a B2B SaaS startup". One sentence, no PII.
    pub role_hint: Option<String>,
    /// e.g. "Enterprise software / developer tools".
    pub industry_hint: Option<String>,
    /// How they write.
    pub communication_style: CommunicationStyle,
    /// Typical response latency inferred from reply timestamps.
    pub response_speed: ResponseSpeed,
    /// Recurring sign-off or signature phrase the LLM noticed (redacted).
    /// Used to keep drafts on-brand.
    pub signature_phrase: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CommunicationStyle {
    #[default]
    Unknown,
    /// Short, direct, no pleasantries.
    Terse,
    /// Balanced — warm but efficient.
    Conversational,
    /// Long-form, detailed, formal.
    Formal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResponseSpeed {
    #[default]
    Unknown,
    /// Typically replies same-day.
    Quick,
    /// Typically replies within 2-3 days.
    Moderate,
    /// Typically takes a week or more.
    Deliberate,
}

/// One recurring theme in either outbound or inbound email patterns.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommunicationTheme {
    /// Short label, e.g. "Partnership proposals" or "Technical help requests".
    pub label: String,
    /// Share of messages in this direction, in [0.0, 1.0].
    pub fraction: f32,
    /// 1-2 de-identified example subject lines (illustrative, not PII).
    pub examples: Vec<String>,
}

/// The nature of one recurring relationship as seen through the inbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelationshipSummary {
    /// Opaque contact id from the people graph.
    pub contact_id: String,
    /// Friendly label (domain or redacted handle).
    pub contact_label: String,
    /// What kind of relationship this is.
    pub relationship_type: RelationshipType,
    /// Who normally initiates.
    pub direction: ContactDirection,
    /// What topics recur in threads with this contact.
    pub recurring_topics: Vec<String>,
    /// Closeness score [0.0, 1.0] from the closeness scorer.
    pub closeness: f32,
    /// One-sentence characterisation of this relationship.
    /// e.g. "Your lead investor — you send quarterly updates, they ask about metrics."
    pub characterisation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipType {
    Client,
    Investor,
    Mentor,
    Mentee,
    Collaborator,
    Colleague,
    Vendor,
    Recruiter,
    Community,
    Friend,
    /// Contact who appears in many threads but defies easy categorisation.
    KeyContact,
    Other,
}

impl RelationshipType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Client => "Client",
            Self::Investor => "Investor",
            Self::Mentor => "Mentor",
            Self::Mentee => "Mentee",
            Self::Collaborator => "Collaborator",
            Self::Colleague => "Colleague",
            Self::Vendor => "Vendor",
            Self::Recruiter => "Recruiter",
            Self::Community => "Community",
            Self::Friend => "Friend",
            Self::KeyContact => "Key Contact",
            Self::Other => "Contact",
        }
    }
}

/// Who normally starts the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactDirection {
    /// The user initiates most threads with this contact.
    MostlyOutbound,
    /// This contact initiates most threads.
    MostlyInbound,
    /// Roughly balanced.
    Mutual,
}

impl ContactDirection {
    pub fn label(self) -> &'static str {
        match self {
            Self::MostlyOutbound => "you usually initiate",
            Self::MostlyInbound => "they usually initiate",
            Self::Mutual => "mutual",
        }
    }
}

impl SoulProfile {
    /// Whether the profile needs refreshing given current thread volume.
    pub fn is_stale(&self, now_unix: i64, max_age_secs: i64) -> bool {
        now_unix - self.refreshed_at_unix > max_age_secs
    }

    /// Number of key relationships (closeness ≥ 0.5).
    pub fn key_relationship_count(&self) -> usize {
        self.relationships
            .iter()
            .filter(|r| r.closeness >= 0.5)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_proto::UserId;

    fn sample_soul() -> SoulProfile {
        SoulProfile {
            user_id: UserId::new(),
            account_id: AccountId::new(),
            identity: IdentitySummary {
                role_hint: Some("Founder at a B2B SaaS startup".into()),
                industry_hint: Some("Enterprise software".into()),
                communication_style: CommunicationStyle::Conversational,
                response_speed: ResponseSpeed::Quick,
                signature_phrase: None,
            },
            outreach_patterns: vec![
                CommunicationTheme {
                    label: "Partnership proposals".into(),
                    fraction: 0.4,
                    examples: vec!["Intro: Mezaam x Acme".into()],
                },
                CommunicationTheme {
                    label: "Investor updates".into(),
                    fraction: 0.3,
                    examples: vec!["Monthly update".into()],
                },
            ],
            inbound_patterns: vec![CommunicationTheme {
                label: "Job referral requests".into(),
                fraction: 0.35,
                examples: vec!["Can you introduce me to...".into()],
            }],
            relationships: vec![RelationshipSummary {
                contact_id: "c1".into(),
                contact_label: "John D (VC)".into(),
                relationship_type: RelationshipType::Investor,
                direction: ContactDirection::MostlyOutbound,
                recurring_topics: vec!["metrics".into(), "fundraising".into()],
                closeness: 0.72,
                characterisation: "Your lead investor — quarterly updates and deal flow.".into(),
            }],
            version: 1,
            refreshed_at_unix: 0,
        }
    }

    #[test]
    fn key_relationship_count_filters_by_closeness() {
        let soul = sample_soul();
        assert_eq!(soul.key_relationship_count(), 1); // 0.72 ≥ 0.5
    }

    #[test]
    fn stale_detection() {
        let soul = sample_soul(); // refreshed_at = 0
        assert!(soul.is_stale(86_400 * 15, 86_400 * 14)); // 15 days > 14 day threshold
        assert!(!soul.is_stale(86_400 * 10, 86_400 * 14)); // 10 days < 14 day threshold
    }

    #[test]
    fn direction_labels_are_readable() {
        assert_eq!(
            ContactDirection::MostlyOutbound.label(),
            "you usually initiate"
        );
        assert_eq!(ContactDirection::Mutual.label(), "mutual");
    }
}
