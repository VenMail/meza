//! Core domain types for the growth engine.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use mezaam_proto::UserId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CareerEventId(pub Uuid);

impl CareerEventId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for CareerEventId {
    fn default() -> Self {
        Self::new()
    }
}

/// A professional milestone extracted from inbox data via LLM.
///
/// The `source_summary` field holds the redacted email excerpt that
/// evidence this event — never the raw body. The LLM receives the
/// redacted text and emits only structured fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CareerEvent {
    pub id: CareerEventId,
    pub user_id: UserId,
    pub kind: CareerEventKind,
    /// Human-readable title extracted by the LLM (e.g. "Promoted to Staff Engineer").
    pub title: String,
    /// Optional organisation name (redacted). May be empty.
    pub organisation: String,
    /// Unix seconds from the email timestamp, not extraction time.
    pub occurred_at_unix: i64,
    /// Confidence score in [0.0, 1.0] from the extraction model.
    pub confidence: f32,
    /// Opaque email/thread id from the ingest channel (Venmail thread id).
    pub source_ref: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CareerEventKind {
    JobOffer,
    Promotion,
    NewRole,
    ClientWin,
    ProjectLaunch,
    Publication,
    Conference,
    Award,
    Partnership,
    FundingRound,
    Speaking,
    /// Catch-all for events the LLM detected but didn't fit a known kind.
    Other,
}

/// Which social platforms the system has observed the user active on,
/// inferred from email headers and notification emails.
///
/// This carries NO credentials, DM content, or follower counts — only
/// surface-level platform presence derived from public notification patterns.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocialPresence {
    pub user_id: UserId,
    pub platforms: Vec<SocialPlatform>,
    /// Unix seconds of last scan.
    pub scanned_at_unix: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocialPlatform {
    pub kind: SocialPlatformKind,
    /// Rough activity signal: 0 = dormant, 1 = occasional, 2 = active.
    pub activity_level: u8,
    /// If a profile URL was extractable from email signatures, stored here.
    /// Never resolved or crawled by the server.
    pub profile_url_hint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocialPlatformKind {
    LinkedIn,
    Twitter,
    GitHub,
    Substack,
    Medium,
    YouTube,
    Instagram,
    TikTok,
    Bluesky,
    Other,
}

/// Public persona classification derived from external search.
///
/// The system uses this to adjust growth recommendations: a public figure
/// building a following needs different advice than a private professional
/// growing within a company.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonaProfile {
    pub user_id: UserId,
    pub tier: PersonaTier,
    /// Wikipedia article title if found, else None.
    pub wikipedia_title: Option<String>,
    /// Short bio snippet from Wikipedia summary (first 300 chars). Never
    /// stored as memory — displayed back to the user for confirmation only.
    pub public_bio_snippet: Option<String>,
    /// Unix seconds of last refresh.
    pub refreshed_at_unix: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonaTier {
    /// No public Wikipedia presence, few public mentions.
    Private,
    /// Active on social media or has a personal website / newsletter;
    /// not Wikipedia-notable.
    EmergingPublic,
    /// Notable Wikipedia presence or significant media coverage.
    PublicFigure,
}

/// A single day's growth recommendation produced by the engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrowthRecommendation {
    pub user_id: UserId,
    /// Ordered list of actions. Typically 1–3 items.
    pub actions: Vec<GrowthAction>,
    /// Why these actions now — a 1-2 sentence rationale the companion can
    /// voice. Never metric-cited ("you haven't posted in 18 days").
    pub rationale: String,
    /// Unix seconds when this recommendation was generated. Clients should
    /// refresh after 24 hours.
    pub generated_at_unix: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrowthAction {
    /// Short imperative ("Share the project launch on LinkedIn").
    pub label: String,
    /// Which growth dimension this addresses.
    pub dimension: GrowthDimension,
    /// Optional deep link / URL hint if the action is platform-specific.
    pub url_hint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrowthDimension {
    /// Build or deepen professional network.
    Network,
    /// Increase public visibility (speaking, publishing, posting).
    Visibility,
    /// Develop new skills or deepen expertise.
    Skill,
    /// Advance within an organisation or secure a new role.
    Career,
    /// Win new clients or partnerships.
    Business,
}
