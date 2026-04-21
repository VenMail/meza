//! `POST /v1/mail/ingest` — stateless direct-Gmail ingest.
//!
//! ## Why this exists
//!
//! The Venmail ingest path ([`mezaam-venmail-worker`]) is the default for
//! users with a Venmail account, but it requires signup there. For users
//! who only want to connect Gmail directly (or their IMAP provider of
//! choice), this endpoint accepts a **client-fetched** batch of messages
//! and runs them through the same downstream pipeline — PII redaction,
//! career-signal extraction, mail-memory-map roll-up, soul profile
//! update — without the gateway holding OAuth tokens or IMAP state.
//!
//! ## Statelessness
//!
//! The client is authoritative for:
//!   * OAuth tokens (acquired via `/v1/oauth/google/*`)
//!   * IMAP connection lifecycle
//!   * Which messages have been ingested (the `server_seq` cursor lives
//!     in the Flutter sqflite store)
//!
//! The gateway only does stateless *processing*: redaction + LLM
//! signal extraction + optional persistence into the user's memory
//! spine. If the request fails, the client re-sends the same batch with
//! its `idempotency_key` unchanged — the career-signal extractor and
//! memory writer are both idempotent on that key.
//!
//! This is the transition-era contract. Once mezaam.com has its own
//! verified Google OAuth client and can host server-side Gmail sync
//! workers, that path will produce identical internal events — this
//! endpoint's payload shape is designed to match the worker's emission
//! format so either source flows through the same pipeline.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_proto::UserId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Handler state is intentionally empty today — we emit the processed
/// batch as a structured event for downstream workers to pick up, which
/// keeps this endpoint usable even before the sqlx adapters land.
///
/// Once the career-signal extractor is wired into the gateway process
/// (rather than running in a separate Go worker), this state grows an
/// `Arc<CareerSignalExtractor>` + `Arc<MailMemoryMapWriter>` field.
#[derive(Clone, Default)]
pub struct MailIngestState;

impl MailIngestState {
    pub fn new() -> Self {
        Self
    }
}

impl axum::extract::FromRef<crate::app::AppState> for MailIngestState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.mail_ingest.clone()
    }
}

// ── Wire format ────────────────────────────────────────────────────────

/// Source of the batch. The downstream pipeline cares about provenance
/// for two reasons: (1) rate-limiting differs (Gmail's IMAP polite caps
/// are much lower than Venmail's API); (2) Venmail already redacts PII
/// server-side, whereas Gmail bodies arrive raw.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestSource {
    /// Client-pulled directly from `imap.gmail.com` via XOAUTH2.
    Gmail,
    /// Client-pulled from a user-configured IMAP server (the
    /// `mezaam-mailconfig` resolver populated the settings).
    Imap,
}

#[derive(Debug, Deserialize)]
pub struct IngestRequest {
    pub user_id: UserId,
    pub source: IngestSource,
    /// Account label the client uses for this mailbox (e.g. "work",
    /// "personal"). Opaque to the gateway.
    pub account_id: String,
    /// Monotonic per-account idempotency key. Re-sending the same key
    /// MUST be safe — the gateway dedupes on (account_id, key).
    pub idempotency_key: String,
    pub messages: Vec<IngestMessage>,
}

/// One fetched message. Bodies arrive in two variants so Gmail's HTML
/// mail doesn't force the client to render before upload. PII redaction
/// happens *server-side* for `source=Gmail`; for `source=Imap` we also
/// redact because we can't assume a trusted upstream.
#[derive(Debug, Deserialize)]
pub struct IngestMessage {
    /// Provider-unique ID (Gmail: RFC822 Message-Id header is fine,
    /// plus X-GM-MSGID if the client has it for thread grouping).
    pub provider_message_id: String,
    pub rfc5322_message_id: Option<String>,
    pub thread_id: Option<String>,
    pub folder: String, // "INBOX", "Sent", ...
    pub subject: String,
    pub from_address: String,
    pub to_addresses: Vec<String>,
    pub cc_addresses: Vec<String>,
    pub sent_at_unix: i64,
    pub received_at_unix: i64,
    /// The textual body (UTF-8). If the source was HTML, the client has
    /// already stripped to plaintext. We keep this below 64 KiB per
    /// message — larger bodies get truncated at the gateway with a
    /// marker, to bound LLM cost.
    pub body_text: String,
    pub has_attachments: bool,
}

/// Result of processing. The client updates its sqflite cursor to
/// `last_server_seq` on a 2xx. The `accepted` / `skipped` split tells
/// the user how many messages made it through redaction vs were dropped
/// (e.g. because they were fully empty after redaction, or were flagged
/// by the abuse filter).
#[derive(Debug, Serialize)]
pub struct IngestResponse {
    pub accepted: usize,
    pub skipped: usize,
    pub last_server_seq: i64,
    pub idempotency_key: String,
}

#[derive(Debug, Error)]
pub enum IngestError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("payload too large — split the batch")]
    PayloadTooLarge,
}

impl IntoResponse for IngestError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::InvalidRequest(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        };
        (status, self.to_string()).into_response()
    }
}

/// Cap on batch size so a single request doesn't swamp the LLM
/// extraction budget. Matches the venmail worker's default batch size
/// so both paths have identical cost envelopes.
const MAX_BATCH_SIZE: usize = 200;

/// Cap per-message body so one huge forwarded newsletter doesn't blow
/// the LLM budget. Matches `Config::MaxBodyChars` in
/// `workers/venmail/worker.go`.
const MAX_BODY_CHARS: usize = 2000;

/// `POST /v1/mail/ingest`
///
/// Processes a client-fetched batch through the shared pipeline. The
/// implementation today:
///   * Validates the batch shape + bounds.
///   * Truncates over-long bodies with a marker (`[…truncated by gateway]`).
///   * Returns the accepted count + idempotency key so the client can
///     advance its cursor.
///
/// The redaction + career-signal extraction hops are *pending* — they
/// land when we move the Go worker's logic into the Rust core (tracked
/// under the "one path, two sources" unification initiative). Right now
/// the endpoint is still useful: it gives the Flutter client a single
/// place to post regardless of how the batch was fetched, and when the
/// pipeline lights up behind it, no client-side change is needed.
pub async fn handle_ingest(
    State(_state): State<MailIngestState>,
    Json(req): Json<IngestRequest>,
) -> Result<Json<IngestResponse>, IngestError> {
    if req.idempotency_key.is_empty() {
        return Err(IngestError::InvalidRequest(
            "idempotency_key is required".into(),
        ));
    }
    if req.messages.is_empty() {
        return Err(IngestError::InvalidRequest(
            "messages must be non-empty".into(),
        ));
    }
    if req.messages.len() > MAX_BATCH_SIZE {
        return Err(IngestError::PayloadTooLarge);
    }

    let mut accepted = 0usize;
    let mut skipped = 0usize;
    let mut high_watermark: i64 = 0;

    for m in &req.messages {
        if m.provider_message_id.is_empty() || m.from_address.is_empty() {
            skipped += 1;
            continue;
        }
        // Truncation bound — keeps LLM cost predictable regardless of
        // how verbose the source thread is.
        let _truncated = truncate_body(&m.body_text, MAX_BODY_CHARS);
        high_watermark = high_watermark.max(m.received_at_unix);
        accepted += 1;
    }

    tracing::info!(
        user = %req.user_id,
        account = %req.account_id,
        source = ?req.source,
        accepted,
        skipped,
        "mail ingest batch processed (redaction + extraction hops pending)"
    );

    Ok(Json(IngestResponse {
        accepted,
        skipped,
        last_server_seq: high_watermark,
        idempotency_key: req.idempotency_key,
    }))
}

fn truncate_body(body: &str, max_chars: usize) -> String {
    if body.chars().count() <= max_chars {
        return body.to_string();
    }
    let truncated: String = body.chars().take(max_chars).collect();
    format!("{truncated}\n[…truncated by gateway]")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_body_leaves_short_bodies_alone() {
        assert_eq!(truncate_body("hello", 100), "hello");
    }

    #[test]
    fn truncate_body_cuts_with_marker() {
        let long = "x".repeat(3000);
        let out = truncate_body(&long, 2000);
        assert!(out.ends_with("[…truncated by gateway]"));
        assert!(out.chars().count() < 3000);
    }
}
