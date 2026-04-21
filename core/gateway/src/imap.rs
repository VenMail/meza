//! `/v1/imap/*` — IMAP auto-detection + account provisioning.
//!
//! Auto-detection is fully implemented via the `mezaam-mailconfig` crate,
//! which layers hardcoded providers → Mozilla ISPDB → DNS SRV → heuristic
//! fallback. The client calls `/v1/imap/autoconfig` with just an email and
//! gets back a complete IMAP + SMTP configuration.

use std::sync::Arc;

use axum::{extract::State, http::StatusCode, Json};
use mezaam_mailconfig::{AutoconfigResult, Resolver};
use serde::Deserialize;
use thiserror::Error;

#[derive(Clone)]
pub struct ImapState {
    resolver: Arc<Resolver>,
}

impl ImapState {
    pub fn new() -> Self {
        Self {
            resolver: Arc::new(Resolver::new()),
        }
    }
}

impl Default for ImapState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Error)]
pub enum ImapError {
    #[error("invalid email: {0}")]
    InvalidEmail(String),
}

impl axum::response::IntoResponse for ImapError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::InvalidEmail(_) => StatusCode::UNPROCESSABLE_ENTITY,
        };
        (status, self.to_string()).into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct AutoconfigRequest {
    pub email: String,
}

/// `POST /v1/imap/autoconfig`
///
/// Resolves an email address to a complete IMAP + SMTP configuration. This
/// endpoint is safe to call anonymously — it performs only public DNS +
/// HTTPS lookups against well-known directories.
///
/// ## Resolution order
///
/// 1. Hardcoded provider database (Gmail, Outlook, iCloud, Fastmail, …)
/// 2. `https://autoconfig.<domain>/mail/config-v1.1.xml`
/// 3. `https://<domain>/.well-known/autoconfig/mail/config-v1.1.xml`
/// 4. Mozilla ISPDB (`autoconfig.thunderbird.net`)
/// 5. DNS SRV records (`_imaps._tcp.<domain>`, `_submissions._tcp.<domain>`)
/// 6. Heuristic fallback (`mail.<domain>:993 TLS`), flagged for verification.
///
/// The response includes `source` so the client can display provenance
/// ("auto-detected from Mozilla directory" vs "please verify settings").
pub async fn handle_autoconfig(
    State(state): State<ImapState>,
    Json(req): Json<AutoconfigRequest>,
) -> Result<Json<AutoconfigResult>, ImapError> {
    let cfg = state
        .resolver
        .resolve(&req.email)
        .await
        .map_err(|e| ImapError::InvalidEmail(e.to_string()))?;
    Ok(Json(cfg))
}

impl axum::extract::FromRef<crate::app::AppState> for ImapState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.imap.clone()
    }
}
