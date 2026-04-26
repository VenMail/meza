//! Email types for briefing pipeline.
//!
//! `EmailLite` — kept for personality building + ask-about-card (unchanged wire).
//! `EmailEnvelope` — richer Phase-0 struct used by the intelligence pipeline.
//! `TriageOutput`, `RankedEmail`, `RelationshipEntry` — Pass 1 LLM output.

use serde::{Deserialize, Serialize};

// ── Legacy lite type (personality + ask-about-card) ───────────────────────────

/// A single inbox message reduced to the signals the LLM needs.
/// Used by personality building and `ask_about_card`. Not used by
/// the main briefing pipeline (see `EmailEnvelope`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailLite {
    /// Provider message id (Gmail id, IMAP UID, etc). Opaque to the LLM.
    pub id: String,
    /// Thread id for dive-in intent.
    #[serde(default)]
    pub thread_id: String,
    /// Display name from the From header ("Alice Chen").
    pub from_display: String,
    /// Full RFC 822 address ("alice@corp.com").
    #[serde(default)]
    pub from_address: String,
    /// Subject line verbatim.
    pub subject: String,
    /// First ~300 chars of the body. Empty if metadata-only.
    #[serde(default)]
    pub snippet: String,
    /// Unix seconds. 0 if unknown.
    #[serde(default)]
    pub date_unix: i64,
    /// True if triage classified this as Newsletter / Promo / Commerce / Noise.
    #[serde(default)]
    pub is_news_or_bulk: bool,
}

impl EmailLite {
    /// Truncate snippet to `n` chars so the LLM prompt stays small.
    pub fn truncate_snippet(&mut self, n: usize) {
        if self.snippet.len() > n {
            let mut end = n;
            while end > 0 && !self.snippet.is_char_boundary(end) {
                end -= 1;
            }
            self.snippet.truncate(end);
        }
    }
}

// ── Pipeline envelope (Phase 0) ───────────────────────────────────────────────

/// Full envelope collected in Phase 0 of the briefing pipeline.
/// Carries all metadata needed by Pass 1 for semantic triage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailEnvelope {
    /// Gmail message id.
    pub id: String,
    /// Gmail thread id (for dedup).
    pub thread_id: String,
    /// Display name parsed from From header.
    pub from_display: String,
    /// Raw email address from From header.
    pub from_address: String,
    /// Subject line.
    pub subject: String,
    /// Gmail snippet (~300 chars of body preview).
    pub snippet: String,
    /// Message date as Unix seconds.
    pub date_unix: i64,
    /// True if `In-Reply-To` header present.
    pub is_reply: bool,
    /// True if triage classified as Newsletter/Promo/Commerce/Noise.
    pub is_news_or_bulk: bool,
    /// Approximate message size from Gmail `sizeEstimate`.
    pub size_bytes: u64,
    /// ISO-3166-1 alpha-2 country decoded from the Received chain. Used
    /// by the atomize pre-pass to cluster unknown-contact mails into
    /// geographic groups ("new founders, Lagos").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_country: Option<String>,
    /// City name (from GeoIP), if known. Paired with `origin_country`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_city: Option<String>,
}

// ── Pass 1 output types ───────────────────────────────────────────────────────

/// One ranked email from Pass 1 (semantic triage).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedEmail {
    /// Gmail message id.
    pub id: String,
    /// Importance score 1-10.
    pub score: u8,
    /// "personal" | "career" | "news_interests"
    pub category: String,
    /// Whether the full email body should be fetched.
    pub needs_full_body: bool,
    /// "high" | "normal" | "low"
    #[serde(default)]
    pub urgency: String,
    /// Contact relationship type.
    #[serde(default)]
    pub contact_type: String,
    /// True if a response or action is needed.
    #[serde(default)]
    pub action_needed: bool,
    /// URLs the LLM flagged as worth fetching.
    #[serde(default)]
    pub key_urls: Vec<String>,
}

/// One entry in the relationship map from Pass 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelationshipEntry {
    pub contact: String,
    pub address: String,
    pub relationship: String,
    /// "active_thread" | "awaiting_reply" | "gone_quiet" | "first_contact"
    pub status: String,
    #[serde(default)]
    pub urgency_note: String,
}

/// Full output from Pass 1 (semantic triage + relationship extraction).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriageOutput {
    pub ranked: Vec<RankedEmail>,
    pub relationship_map: Vec<RelationshipEntry>,
}

/// Reference to a Gmail attachment discovered when fetching format=full.
#[derive(Debug, Clone)]
pub struct AttachmentRef {
    pub message_id: String,
    pub attachment_id: String,
    pub mime_type: String,
    pub filename: String,
}
