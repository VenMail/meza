//! `/v1/triage/*` — voice-first email triage.
//!
//! Two endpoints:
//!
//!   * `POST /v1/triage/classify` — batch-classify envelopes. The
//!     client sends the same `IngestMessage` shape it uses on
//!     `/v1/mail/ingest`, plus a per-message `relationship` hint the
//!     Flutter client resolves from its local people graph. Returns
//!     one [`mezaam_triage::Verdict`] per input, preserving order.
//!
//!   * `POST /v1/triage/digest` — take a slice of verdicts and return
//!     the single-line voice digest the companion speaks on check-in.
//!
//! The endpoint does **no** LLM calls today; messages that the rule
//! layer marks [`Confidence::NeedsLlm`] come back with that marker so
//! the client can decide whether to send them to a future `/classify`
//! with an LLM flag, or simply show them in the fallback bucket. This
//! keeps the endpoint cheap and deterministic — the LLM layer is a
//! separate, cost-bounded upgrade path.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_triage::{
    classify as triage_classify, voice_digest, EnvelopeSignals, HeaderFacts, RelationshipFacts,
    Verdict,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stateless — the classifier is a pure function. Kept as a state
/// holder so we can swap in a per-user LLM client later without
/// touching route wiring.
#[derive(Clone, Default)]
pub struct TriageState;

impl TriageState {
    pub fn new() -> Self {
        Self
    }
}

impl axum::extract::FromRef<crate::app::AppState> for TriageState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.triage.clone()
    }
}

#[derive(Debug, Error)]
pub enum TriageError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
}

impl IntoResponse for TriageError {
    fn into_response(self) -> axum::response::Response {
        (StatusCode::UNPROCESSABLE_ENTITY, self.to_string()).into_response()
    }
}

// ── classify ───────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ClassifyRequest {
    pub messages: Vec<ClassifyMessage>,
}

#[derive(Debug, Deserialize)]
pub struct ClassifyMessage {
    pub subject: String,
    pub from_address: String,
    pub list_unsubscribe: Option<String>,
    #[serde(default)]
    pub precedence_bulk: bool,
    pub in_reply_to: Option<String>,
    #[serde(default = "default_dmarc")]
    pub dmarc_pass: bool,
    pub relationship: Option<ClientRelationship>,
    #[serde(default)]
    pub body_text: String,
}

#[derive(Debug, Deserialize)]
pub struct ClientRelationship {
    pub person_id: String,
    pub closeness: f32,
    pub display_name: Option<String>,
}

fn default_dmarc() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct ClassifyResponse {
    pub verdicts: Vec<Verdict>,
}

pub async fn handle_classify(
    State(_state): State<TriageState>,
    Json(req): Json<ClassifyRequest>,
) -> Result<Json<ClassifyResponse>, TriageError> {
    if req.messages.is_empty() {
        return Err(TriageError::InvalidRequest(
            "messages must be non-empty".into(),
        ));
    }
    let verdicts = req
        .messages
        .into_iter()
        .map(|m| {
            let from_domain = m
                .from_address
                .split('@')
                .nth(1)
                .unwrap_or_default()
                .to_string();
            let signals = EnvelopeSignals {
                headers: HeaderFacts {
                    subject: m.subject,
                    from_address: m.from_address,
                    list_unsubscribe: m.list_unsubscribe,
                    precedence_bulk: m.precedence_bulk,
                    in_reply_to: m.in_reply_to,
                    dmarc_pass: m.dmarc_pass,
                },
                relationship: m.relationship.map(|r| RelationshipFacts {
                    person_id: r.person_id,
                    closeness: r.closeness,
                    display_name: r.display_name,
                }),
                from_domain,
                body_text: m.body_text,
            };
            triage_classify(&signals)
        })
        .collect();

    Ok(Json(ClassifyResponse { verdicts }))
}

// ── digest ─────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct DigestRequest {
    pub verdicts: Vec<Verdict>,
}

#[derive(Debug, Serialize)]
pub struct DigestResponse {
    /// `None` when there's nothing worth speaking about.
    pub line: Option<String>,
}

pub async fn handle_digest(
    State(_state): State<TriageState>,
    Json(req): Json<DigestRequest>,
) -> Result<Json<DigestResponse>, TriageError> {
    let line = voice_digest(&req.verdicts);
    Ok(Json(DigestResponse { line }))
}
