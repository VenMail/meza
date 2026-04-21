//! Mail Memory Map types.
//!
//! The MMM is a compact, structured snapshot of one email account's
//! relationship and inbox state. It is purpose-built to be consumed by an
//! LLM in a single context window — the renderer targets ≤ 2 000 tokens so
//! the LLM has room to reason and respond.
//!
//! **Nothing here stores raw email bodies or PII-laden content.** All text
//! fields contain already-redacted summaries produced by the Venmail worker's
//! extraction pass.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::soul::SoulProfile;
use mezaam_proto::UserId;

/// Unique identifier for an email account managed by the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AccountId(pub Uuid);

impl AccountId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for AccountId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for AccountId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// How urgently a pending thread needs attention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    Low,
    Medium,
    High,
    Critical,
}

impl Urgency {
    /// Derive urgency from how many days a thread has been waiting for a reply.
    pub fn from_days_waiting(days: u32) -> Self {
        match days {
            0..=1 => Self::Low,
            2..=3 => Self::Medium,
            4..=7 => Self::High,
            _ => Self::Critical,
        }
    }
}

/// A thread that needs a reply from the user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingThread {
    /// Venmail thread id (opaque).
    pub thread_id: String,
    /// Redacted subject summary (≤ 80 chars).
    pub subject_summary: String,
    /// Domain of the primary counterparty.
    pub from_domain: String,
    /// Friendly label for the counterparty if known (e.g. "Acme Corp recruiter").
    /// None if unknown.
    pub counterparty_label: Option<String>,
    /// Days since the last message in this thread arrived without a reply.
    pub days_waiting: u32,
    pub urgency: Urgency,
}

/// A thread where the user sent a message and never got a reply back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FollowUpNeeded {
    pub thread_id: String,
    pub subject_summary: String,
    pub from_domain: String,
    pub counterparty_label: Option<String>,
    /// Days since the user's last outgoing message with no incoming reply.
    pub days_since_sent: u32,
}

/// The state of one recurring contact relationship as seen through the inbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactState {
    /// Opaque contact id (from the people graph).
    pub contact_id: String,
    /// Friendly label (domain or redacted handle).
    pub label: String,
    /// Days since last email exchange (either direction).
    pub days_since_last_contact: u32,
    /// Median cadence in days (based on history). None if < 3 contacts.
    pub cadence_days: Option<u32>,
    /// Whether the cadence gap is being exceeded right now.
    pub is_overdue: bool,
    /// One-line topic summary of the most recent exchange.
    pub last_topic: Option<String>,
}

/// A recent career or professional signal extracted from the inbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboxCareerSignal {
    pub kind_label: String,
    pub title: String,
    pub days_ago: u32,
}

/// Health metrics for the inbox — compact indicators, no raw counts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboxHealth {
    /// Number of threads currently awaiting a reply from the user.
    pub pending_reply_count: u32,
    /// Number of sent threads with no reply yet.
    pub follow_up_count: u32,
    /// Number of relationships that have gone quiet (exceeded 2× cadence).
    pub cold_relationship_count: u32,
    /// Approximate percentage of incoming messages the user replies to.
    /// None if insufficient history.
    pub reply_rate_pct: Option<u8>,
}

/// The full Mail Memory Map for one account.
///
/// Two layers:
/// - `soul`: the *persistent* model of who the user is (identity, patterns,
///   relationship nature). Updated every 14 days via LLM inference.
/// - Everything else: the *current* inbox state (pending replies, follow-ups,
///   contact health). Updated on every new-mail event.
///
/// Serialized to Postgres as JSONB; rendered to a compact string for LLM input.
/// The renderer leads with the soul context so the LLM reasons about the
/// inbox state *as this specific person*, not as a generic user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailMemoryMap {
    pub user_id: UserId,
    pub account_id: AccountId,
    /// Display label for the account (e.g. "work" or the domain).
    pub account_label: String,

    /// Persistent soul profile. `None` until the first LLM inference pass
    /// completes (requires ≥ 10 thread signals). The app shows an
    /// "understanding your inbox..." state while this is None.
    pub soul: Option<SoulProfile>,

    /// Threads awaiting a reply from the user, sorted by urgency desc.
    pub pending_replies: Vec<PendingThread>,
    /// Threads the user sent that need a follow-up, sorted by days desc.
    pub follow_ups: Vec<FollowUpNeeded>,
    /// Active relationships (last contact ≤ 2× cadence).
    pub warm_contacts: Vec<ContactState>,
    /// Dormant relationships (last contact > 2× cadence or > 90 days).
    pub cold_contacts: Vec<ContactState>,
    /// Recent career/professional signals from the inbox.
    pub career_signals: Vec<InboxCareerSignal>,

    pub health: InboxHealth,
    /// Unix seconds when this MMM was last refreshed.
    pub refreshed_at_unix: i64,
}

impl MailMemoryMap {
    /// Total number of items requiring attention.
    pub fn action_items(&self) -> u32 {
        self.pending_replies.len() as u32 + self.follow_ups.len() as u32
    }

    /// Whether the map is stale (older than `max_age_secs`).
    pub fn is_stale(&self, now_unix: i64, max_age_secs: i64) -> bool {
        now_unix - self.refreshed_at_unix > max_age_secs
    }
}
