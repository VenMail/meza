//! The raw signals a [`crate::Verdict`] is computed from.
//!
//! Design principle: everything here is cheap to obtain — we never
//! parse the full MIME body to build signals. The body lives in the
//! struct only because the LLM fallback pass reads it for ambiguous
//! messages, not because the rule layer does.

use serde::{Deserialize, Serialize};

/// Complete set of inputs the classifier sees for one message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeSignals {
    pub headers: HeaderFacts,
    /// Resolved relationship — populated by the ingest pipeline before
    /// classification. `None` means "we've never heard of this sender".
    pub relationship: Option<RelationshipFacts>,
    /// Lowercased `from_address` domain — pulled out so the rule layer
    /// doesn't re-split on every check.
    pub from_domain: String,
    /// The plain-text body (already truncated by the ingest endpoint
    /// to `MAX_BODY_CHARS`). The rule layer ignores this; the LLM
    /// fallback reads it.
    pub body_text: String,
}

/// Headers we care about. Not a full MIME header map — only the ones
/// that actually shift a triage decision.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeaderFacts {
    pub subject: String,
    pub from_address: String,
    /// RFC 2369 List-Unsubscribe header, if present. Its mere presence
    /// is the single most reliable "this is bulk mail" signal.
    pub list_unsubscribe: Option<String>,
    /// RFC 3834 `Precedence: bulk` or `auto_reply`. Old but still in
    /// use by mailing lists and automated senders.
    pub precedence_bulk: bool,
    /// Threading: if set, this is a reply-in-thread. Replies to
    /// loved-ones skew urgency upward.
    pub in_reply_to: Option<String>,
    /// DMARC verdict from the receiving MTA, if forwarded in headers.
    /// Used as a spoof-detection signal — a "From: Mom" that fails
    /// DMARC should not be routed to LovedOnes.
    pub dmarc_pass: bool,
}

/// What we know about the sender from the people graph. Populated by
/// the ingest pipeline's `resolve_sender()` step before calling
/// [`crate::classify`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelationshipFacts {
    pub person_id: String,
    /// Closeness score in [0, 1]. See `mezaam-relationships::closeness`.
    pub closeness: f32,
    /// Optional — used by the voice digest so it can say "Mira" instead
    /// of an email address.
    pub display_name: Option<String>,
}
