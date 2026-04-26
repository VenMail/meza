//! Venmail OTP auth proxy.
//!
//! Mezaam users who have a Venmail account can sign in via a one-time
//! password sent to their Venmail email. The gateway proxies these calls
//! so the Flutter client never needs the Venmail API base URL.
//!
//! Flow:
//!   1. `POST /v1/oauth/venmail/request-otp` — client sends email, gateway
//!      forwards to Venmail which generates an OTP and emails it.
//!   2. `POST /v1/oauth/venmail/verify-otp` — client sends email + code,
//!      gateway forwards to Venmail which validates and returns a JWT token.
//!   3. `GET /v1/oauth/venmail/me` — client sends its stored JWT as a bearer
//!      token; gateway proxies to Venmail and returns the user profile.
//!
//! Env: `VENMAIL_API_URL` (e.g. `https://venmail.com`). When unset all
//! endpoints return 503 with an explanatory message.

use std::env;

use axum::{
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Shared state: HTTP client + optional Venmail API base URL.
#[derive(Clone)]
pub struct OauthVenmailState {
    pub client: reqwest::Client,
    pub base_url: Option<String>,
}

impl OauthVenmailState {
    pub fn new() -> Self {
        let base_url = env::var("VENMAIL_API_URL").ok().filter(|s| !s.is_empty());
        if base_url.is_none() {
            tracing::warn!(
                "VENMAIL_API_URL not set; /v1/oauth/venmail/* will return 503."
            );
        }
        Self {
            client: reqwest::Client::new(),
            base_url,
        }
    }

    fn base(&self) -> Result<&str, VenmailError> {
        self.base_url
            .as_deref()
            .ok_or(VenmailError::NotConfigured)
    }
}

impl Default for OauthVenmailState {
    fn default() -> Self {
        Self::new()
    }
}

impl axum::extract::FromRef<crate::app::AppState> for OauthVenmailState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.oauth_venmail.clone()
    }
}

// ── Errors ─────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum VenmailError {
    #[error("Venmail API not configured (set VENMAIL_API_URL)")]
    NotConfigured,
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("upstream Venmail error ({status}): {body}")]
    Upstream { status: u16, body: String },
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
}

impl IntoResponse for VenmailError {
    fn into_response(self) -> axum::response::Response {
        let status = match &self {
            Self::NotConfigured => StatusCode::SERVICE_UNAVAILABLE,
            Self::InvalidRequest(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Upstream { status, .. } => {
                StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_GATEWAY)
            }
            Self::Network(_) => StatusCode::BAD_GATEWAY,
        };
        (
            status,
            Json(serde_json::json!({"error": self.to_string()})),
        )
            .into_response()
    }
}

// ── POST /v1/oauth/venmail/request-otp ─────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct RequestOtpBody {
    pub email: String,
}

#[derive(Debug, Serialize)]
pub struct RequestOtpResponse {
    pub ok: bool,
}

pub async fn handle_request_otp(
    State(state): State<OauthVenmailState>,
    Json(body): Json<RequestOtpBody>,
) -> Result<Json<RequestOtpResponse>, VenmailError> {
    if body.email.is_empty() {
        return Err(VenmailError::InvalidRequest("email is required".into()));
    }

    let url = format!("{}/api/v1/mezaam/auth/request-otp", state.base()?);
    let resp = state
        .client
        .post(&url)
        .json(&serde_json::json!({"email": body.email}))
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        return Err(VenmailError::Upstream {
            status: status.as_u16(),
            body: body_text,
        });
    }

    Ok(Json(RequestOtpResponse { ok: true }))
}

// ── POST /v1/oauth/venmail/verify-otp ──────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct VerifyOtpBody {
    pub email: String,
    pub otp: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VerifyOtpResponse {
    pub token: String,
    pub email: String,
    pub name: String,
}

pub async fn handle_verify_otp(
    State(state): State<OauthVenmailState>,
    Json(body): Json<VerifyOtpBody>,
) -> Result<Json<VerifyOtpResponse>, VenmailError> {
    if body.email.is_empty() || body.otp.is_empty() {
        return Err(VenmailError::InvalidRequest(
            "email and otp are required".into(),
        ));
    }

    let url = format!("{}/api/v1/mezaam/auth/verify-otp", state.base()?);
    let resp = state
        .client
        .post(&url)
        .json(&serde_json::json!({"email": body.email, "otp": body.otp}))
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        return Err(VenmailError::Upstream {
            status: status.as_u16(),
            body: body_text,
        });
    }

    let tokens: VerifyOtpResponse = resp.json().await?;
    Ok(Json(tokens))
}

// ── GET /v1/oauth/venmail/me ────────────────────────────────────────────
//
// Accepts the bearer either via the `Authorization: Bearer …` header
// (preferred — never logged, never leaks via referrer) or, for
// backwards compat with older clients, via the `?token=` query param.
// The query param is deprecated: bearer-in-URL ends up in webserver
// access logs, browser history, and any HTTP middleware that records
// request paths. Logging it is the bug the header path closes.

#[derive(Debug, Deserialize)]
pub struct MeQuery {
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VenmailProfile {
    pub id: serde_json::Value,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<serde_json::Value>,
}

pub async fn handle_me(
    State(state): State<OauthVenmailState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<MeQuery>,
) -> Result<Json<VenmailProfile>, VenmailError> {
    let token = bearer_from_headers(&headers)
        .or(q.token)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            VenmailError::InvalidRequest(
                "Authorization: Bearer <token> required (or ?token= for legacy clients)".into(),
            )
        })?;

    let url = format!("{}/api/v1/mezaam/auth/me", state.base()?);
    let resp = state
        .client
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        return Err(VenmailError::Upstream {
            status: status.as_u16(),
            body: body_text,
        });
    }

    let profile: VenmailProfile = resp.json().await?;
    Ok(Json(profile))
}

/// Pull the bearer token out of an `Authorization: Bearer …` header.
/// Returns `None` when the header is missing or doesn't carry the
/// `Bearer` scheme. Robust to leading whitespace and case-folding of
/// the scheme (RFC 7235 says the auth-scheme is case-insensitive).
fn bearer_from_headers(headers: &axum::http::HeaderMap) -> Option<String> {
    let raw = headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    let trimmed = raw.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    let prefix = "bearer ";
    if !lower.starts_with(prefix) { return None; }
    let token = trimmed[prefix.len()..].trim();
    if token.is_empty() { None } else { Some(token.to_owned()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header::AUTHORIZATION, HeaderMap, HeaderValue};

    #[test]
    fn parses_bearer_header() {
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer abc.def.ghi"));
        assert_eq!(bearer_from_headers(&h).as_deref(), Some("abc.def.ghi"));
    }

    #[test]
    fn case_insensitive_scheme() {
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, HeaderValue::from_static("bearer xyz"));
        assert_eq!(bearer_from_headers(&h).as_deref(), Some("xyz"));
    }

    #[test]
    fn missing_header_returns_none() {
        assert!(bearer_from_headers(&HeaderMap::new()).is_none());
    }

    #[test]
    fn non_bearer_scheme_rejected() {
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, HeaderValue::from_static("Basic dXNlcjpwYXNz"));
        assert!(bearer_from_headers(&h).is_none());
    }
}
