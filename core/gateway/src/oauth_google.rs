//! Gmail OAuth proxy — mezaam.com holds the `client_id` + `client_secret`,
//! the Flutter client never sees them.
//!
//! ## Why this exists
//!
//! Users who sign in with Gmail directly (no Venmail account) need to
//! complete Google's OAuth 2.0 Authorization Code + PKCE flow to obtain
//! IMAP XOAUTH2 tokens. Google requires a registered `client_id` and a
//! matching `client_secret` on the token exchange — shipping the secret
//! in a mobile binary is a non-starter (Google revokes apps that leak
//! secrets, and anyone can extract strings from an APK/IPA).
//!
//! The compromise: mezaam.com hosts the OAuth client app (registered
//! with Google once, for the whole user base), and this module acts as
//! a thin token proxy with a temporary callback rendezvous:
//!
//!   * `authorize`: client sends its PKCE code_challenge, we build the
//!     Google authorization URL with mezaam.com's `client_id` baked in,
//!     hand the URL back.
//!   * `exchange`: client sends Google's auth `code` + PKCE
//!     `code_verifier`; we POST to Google with our `client_secret`, get
//!     back `access_token` + `refresh_token`, return both to the client.
//!   * `refresh`: client sends its stored `refresh_token`; we refresh
//!     with Google (same client_secret dance) and return a fresh
//!     `access_token`.
//!
//! The gateway never persists OAuth tokens. The client stores the
//! refresh_token in its secure storage, while the gateway keeps only a
//! short-lived in-memory callback code/error keyed by OAuth `state`.
//! That small rendezvous is deliberate: mobile browser app-link handoff
//! can fail even after Google successfully redirects to our callback.
//! Polling by state lets the app finish login after the browser is closed.

use std::{
    collections::HashMap,
    env,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Mutex;

/// Google's documented OAuth 2.0 endpoints. Pinned here rather than
/// resolved at runtime because Google does not rotate these URLs.
const GOOGLE_AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_ENDPOINT: &str = "https://openidconnect.googleapis.com/v1/userinfo";

/// `openid email profile` makes this an OIDC authorization request so
/// Google's token response includes an `id_token` with the user's email.
/// The Gmail scope grants message read/apply access; calendar.events lets
/// the recommendations engine insert calendar events on accepted invites.
/// `offline` is requested with `access_type=offline` in the authorize URL.
const GOOGLE_SCOPES: &str = "openid email profile \
                             https://mail.google.com/ \
                             https://www.googleapis.com/auth/calendar.events \
                             https://www.googleapis.com/auth/userinfo.email \
                             https://www.googleapis.com/auth/userinfo.profile";

const CALLBACK_TTL_SECS: i64 = 10 * 60;

/// Shared state: the cached OAuth client credentials + an HTTP client.
/// Cloneable (cheap `Arc`-semantics inside `reqwest::Client`).
#[derive(Clone)]
pub struct OauthGoogleState {
    pub client: reqwest::Client,
    pub credentials: Option<GoogleCredentials>,
    pending_callbacks: Arc<Mutex<HashMap<String, PendingOauthCallback>>>,
}

#[derive(Clone, Debug)]
pub struct GoogleCredentials {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
}

impl OauthGoogleState {
    pub fn new() -> Self {
        let credentials = GoogleCredentials::from_env();
        if credentials.is_none() {
            tracing::warn!(
                "Google OAuth credentials not set \
                 (GOOGLE_OAUTH_CLIENT_ID / GOOGLE_OAUTH_CLIENT_SECRET / \
                 GOOGLE_OAUTH_REDIRECT_URI); /v1/oauth/google/* will \
                 return 503 until configured."
            );
        }
        Self {
            client: reqwest::Client::new(),
            credentials,
            pending_callbacks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn credentials(&self) -> Result<&GoogleCredentials, OauthError> {
        self.credentials.as_ref().ok_or(OauthError::NotConfigured)
    }

    async fn remember_callback(&self, q: &CallbackQuery) {
        let Some(key) = q.state.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            tracing::warn!("oauth callback: missing state; deep-link fallback only");
            return;
        };

        // This is a temporary rendezvous only. It stores the one-time
        // authorization code/error, never provider tokens, so Android can
        // finish sign-in when the custom-scheme deep link is not dispatched.
        let now = now_unix();
        let mut pending = self.pending_callbacks.lock().await;
        prune_pending_callbacks(&mut pending, now);
        pending.insert(
            key.to_owned(),
            PendingOauthCallback {
                code: q.code.clone(),
                error: q.error.clone().or_else(|| {
                    if q.code.is_none() {
                        Some("no_code".to_owned())
                    } else {
                        None
                    }
                }),
                error_description: q.error_description.clone().or_else(|| {
                    if q.code.is_none() && q.error.is_none() {
                        Some("Google returned neither a code nor an error".to_owned())
                    } else {
                        None
                    }
                }),
                created_at_unix: now,
            },
        );
    }

    async fn take_callback(&self, key: &str) -> Option<PendingOauthCallback> {
        let mut pending = self.pending_callbacks.lock().await;
        prune_pending_callbacks(&mut pending, now_unix());
        pending.remove(key)
    }
}

impl Default for OauthGoogleState {
    fn default() -> Self {
        Self::new()
    }
}

impl GoogleCredentials {
    pub fn from_env() -> Option<Self> {
        let client_id = env::var("GOOGLE_OAUTH_CLIENT_ID").ok()?;
        let client_secret = env::var("GOOGLE_OAUTH_CLIENT_SECRET").ok()?;
        let redirect_uri = env::var("GOOGLE_OAUTH_REDIRECT_URI").ok()?;
        if client_id.is_empty() || client_secret.is_empty() || redirect_uri.is_empty() {
            return None;
        }
        Some(Self {
            client_id,
            client_secret,
            redirect_uri,
        })
    }
}

// ── Errors ─────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum OauthError {
    #[error(
        "Google OAuth not configured on the gateway \
         (GOOGLE_OAUTH_CLIENT_ID / GOOGLE_OAUTH_CLIENT_SECRET / \
         GOOGLE_OAUTH_REDIRECT_URI required)"
    )]
    NotConfigured,
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("upstream Google error: {0}")]
    Upstream(String),
    #[error("network error talking to Google: {0}")]
    Network(#[from] reqwest::Error),
}

impl IntoResponse for OauthError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::NotConfigured => StatusCode::SERVICE_UNAVAILABLE,
            Self::InvalidRequest(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Upstream(_) => StatusCode::BAD_GATEWAY,
            Self::Network(_) => StatusCode::BAD_GATEWAY,
        };
        (status, self.to_string()).into_response()
    }
}

// ── authorize: hand back the Google consent URL ────────────────────────

#[derive(Debug, Deserialize)]
pub struct AuthorizeRequest {
    /// PKCE S256 challenge. The client MUST keep the corresponding
    /// verifier local — without it the exchange call fails.
    pub code_challenge: String,
    /// Optional opaque client state; echoed back by Google unchanged.
    pub state: Option<String>,
    /// Optional login_hint (the user's email). Skips the account-picker
    /// if Google has a matching session.
    pub login_hint: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AuthorizeResponse {
    pub authorization_url: String,
}

/// `POST /v1/oauth/google/authorize`
///
/// Builds the Google authorization URL with mezaam.com's client_id.
/// Returns the URL so the client can open it in a system browser (the
/// only browser that's allowed to hold cookies for accounts.google.com
/// under Google's current mobile OAuth policy).
pub async fn handle_authorize(
    State(state): State<OauthGoogleState>,
    Json(req): Json<AuthorizeRequest>,
) -> Result<Json<AuthorizeResponse>, OauthError> {
    if req.code_challenge.is_empty() {
        return Err(OauthError::InvalidRequest(
            "code_challenge is required (PKCE S256)".into(),
        ));
    }

    let creds = state.credentials()?;

    let mut url = reqwest::Url::parse(GOOGLE_AUTH_ENDPOINT)
        .map_err(|e| OauthError::InvalidRequest(format!("bad auth endpoint: {e}")))?;

    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("client_id", &creds.client_id);
        qp.append_pair("redirect_uri", &creds.redirect_uri);
        qp.append_pair("response_type", "code");
        qp.append_pair("scope", GOOGLE_SCOPES);
        qp.append_pair("access_type", "offline");
        // Force consent so we reliably get a refresh_token on every first
        // grant — Google only issues refresh_tokens on the first consent
        // per (user, client) pair unless `prompt=consent` is present.
        qp.append_pair("prompt", "consent");
        qp.append_pair("include_granted_scopes", "true");
        qp.append_pair("code_challenge", &req.code_challenge);
        qp.append_pair("code_challenge_method", "S256");
        if let Some(s) = &req.state {
            qp.append_pair("state", s);
        }
        if let Some(h) = &req.login_hint {
            qp.append_pair("login_hint", h);
        }
    }

    Ok(Json(AuthorizeResponse {
        authorization_url: url.to_string(),
    }))
}

// ── exchange: code → tokens ────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ExchangeRequest {
    pub code: String,
    pub code_verifier: String,
    /// Optional override of redirect_uri — must exactly match what the
    /// authorize call used. Defaults to the server's configured value.
    pub redirect_uri: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExchangeResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    pub token_type: String,
    /// Included when the id_token contained one. Saves a round-trip to
    /// Google's userinfo endpoint on first login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub issuer: String,
}

/// Google's token endpoint returns snake_case; we deserialise into this
/// shape first, then repackage for the client.
#[derive(Debug, Deserialize)]
struct GoogleTokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: i64,
    token_type: String,
    id_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GoogleUserinfoResponse {
    email: Option<String>,
}

/// `POST /v1/oauth/google/exchange`
///
/// Exchanges the one-time auth `code` from Google for an access token +
/// refresh token. The client holds both; the gateway never persists
/// them.
pub async fn handle_exchange(
    State(state): State<OauthGoogleState>,
    Json(req): Json<ExchangeRequest>,
) -> Result<Json<ExchangeResponse>, OauthError> {
    if req.code.is_empty() || req.code_verifier.is_empty() {
        return Err(OauthError::InvalidRequest(
            "code and code_verifier are required".into(),
        ));
    }

    let creds = state.credentials()?;
    let redirect_uri = req.redirect_uri.as_deref().unwrap_or(&creds.redirect_uri);

    let params = [
        ("client_id", creds.client_id.as_str()),
        ("client_secret", creds.client_secret.as_str()),
        ("code", req.code.as_str()),
        ("code_verifier", req.code_verifier.as_str()),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect_uri),
    ];

    let resp = state
        .client
        .post(GOOGLE_TOKEN_ENDPOINT)
        .form(&params)
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(OauthError::Upstream(format!("status {status}: {body}")));
    }

    let tokens: GoogleTokenResponse = resp.json().await?;
    let refresh_token = tokens.refresh_token.ok_or_else(|| {
        OauthError::Upstream(
            "Google did not return a refresh_token — retry with prompt=consent".into(),
        )
    })?;
    let email = match tokens.id_token.as_deref().and_then(extract_email_claim) {
        Some(email) => Some(email),
        None => fetch_userinfo_email(&state.client, &tokens.access_token).await,
    };

    Ok(Json(ExchangeResponse {
        access_token: tokens.access_token,
        refresh_token,
        expires_in: tokens.expires_in,
        token_type: tokens.token_type,
        email,
        issuer: "google".into(),
    }))
}

// ── refresh: refresh_token → new access_token ──────────────────────────

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

#[derive(Debug, Serialize)]
pub struct RefreshResponse {
    pub access_token: String,
    pub expires_in: i64,
    pub token_type: String,
    /// Google sometimes rotates refresh_tokens on refresh; surfaced so
    /// the client can persist the new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

/// `POST /v1/oauth/google/refresh`
///
/// Refreshes an access token using the stored refresh_token. The
/// `client_secret` required by Google stays on the server — the client
/// only ever holds the refresh_token itself.
pub async fn handle_refresh(
    State(state): State<OauthGoogleState>,
    Json(req): Json<RefreshRequest>,
) -> Result<Json<RefreshResponse>, OauthError> {
    if req.refresh_token.is_empty() {
        return Err(OauthError::InvalidRequest(
            "refresh_token is required".into(),
        ));
    }

    let creds = state.credentials()?;
    let params = [
        ("client_id", creds.client_id.as_str()),
        ("client_secret", creds.client_secret.as_str()),
        ("refresh_token", req.refresh_token.as_str()),
        ("grant_type", "refresh_token"),
    ];

    let resp = state
        .client
        .post(GOOGLE_TOKEN_ENDPOINT)
        .form(&params)
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(OauthError::Upstream(format!("status {status}: {body}")));
    }

    let tokens: GoogleTokenResponse = resp.json().await?;
    Ok(Json(RefreshResponse {
        access_token: tokens.access_token,
        expires_in: tokens.expires_in,
        token_type: tokens.token_type,
        refresh_token: tokens.refresh_token,
    }))
}

// ── helpers ────────────────────────────────────────────────────────────

// -- callback poll: app rendezvous for unreliable mobile deep links --------

#[derive(Debug, Deserialize)]
pub struct CallbackPollRequest {
    pub state: String,
}

#[derive(Debug, Serialize)]
pub struct CallbackPollResponse {
    pub status: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_description: Option<String>,
}

#[derive(Clone, Debug)]
struct PendingOauthCallback {
    code: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
    created_at_unix: i64,
}

/// `POST /v1/oauth/google/poll`
///
/// Mobile OAuth has two return paths. The deep link is the fastest one, but
/// some Android/browser combinations render the callback page and never hand
/// the custom scheme back to Flutter. The app polls by OAuth `state` so it can
/// exchange the code even after the browser is closed.
pub async fn handle_callback_poll(
    State(state): State<OauthGoogleState>,
    Json(req): Json<CallbackPollRequest>,
) -> Result<Json<CallbackPollResponse>, OauthError> {
    let key = req.state.trim();
    if key.is_empty() {
        return Err(OauthError::InvalidRequest("state is required".to_owned()));
    }

    let Some(callback) = state.take_callback(key).await else {
        return Ok(Json(CallbackPollResponse {
            status: "pending".to_owned(),
            state: key.to_owned(),
            code: None,
            error: None,
            error_description: None,
        }));
    };

    let status = if callback.code.as_deref().is_some_and(|s| !s.is_empty()) {
        "ready"
    } else {
        "error"
    };
    Ok(Json(CallbackPollResponse {
        status: status.to_owned(),
        state: key.to_owned(),
        code: callback.code,
        error: callback.error,
        error_description: callback.error_description,
    }))
}

/// Pull the `email` claim from a Google id_token (JWT). We don't verify
/// the signature here because the token came directly from Google over
/// TLS on the token endpoint — tampering would require an active MITM
/// who already owns a valid Google cert. If that's in the threat model,
/// swap to `jsonwebtoken` crate with Google's published JWK set.
fn extract_email_claim(id_token: &str) -> Option<String> {
    let mut parts = id_token.split('.');
    let _header = parts.next()?;
    let payload_b64 = parts.next()?;
    let payload = base64_url_decode(payload_b64)?;
    let payload_str = std::str::from_utf8(&payload).ok()?;
    let v: serde_json::Value = serde_json::from_str(payload_str).ok()?;
    v.get("email")?.as_str().map(str::to_owned)
}

async fn fetch_userinfo_email(client: &reqwest::Client, access_token: &str) -> Option<String> {
    let resp = client
        .get(GOOGLE_USERINFO_ENDPOINT)
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<GoogleUserinfoResponse>()
        .await
        .ok()?;
    resp.email.filter(|email| !email.trim().is_empty())
}

fn base64_url_decode(s: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .ok()
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn prune_pending_callbacks(pending: &mut HashMap<String, PendingOauthCallback>, now: i64) {
    pending.retain(|_, cb| now.saturating_sub(cb.created_at_unix) <= CALLBACK_TTL_SECS);
}

impl axum::extract::FromRef<crate::app::AppState> for OauthGoogleState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.oauth_google.clone()
    }
}

// ── callback: Google → deep link redirect ──────────────────────────

/// Query parameters Google appends to the callback redirect.
#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    /// One-time authorization code to exchange for tokens.
    pub code: Option<String>,
    /// Opaque state we passed on the authorize URL (echoed back).
    pub state: Option<String>,
    /// Error code when the user denied consent or something went wrong.
    pub error: Option<String>,
    /// Human-readable error description Google sometimes includes.
    pub error_description: Option<String>,
}

/// `GET /v1/oauth/google/callback`
///
/// Google redirects here after the user consents (or denies).
///
/// **Mobile / desktop path** (`Accept` does not include `text/html`):
/// Issues a `307` redirect to `mezaam://oauth-callback?code=...` that
/// `flutter_web_auth_2` intercepts via the OS deep-link router.
///
/// **Web path** (`Accept: text/html` — i.e. the popup Google opened):
/// Returns a tiny HTML page that calls `window.opener.postMessage` with
/// `{type: "meza-oauth", code}` and closes itself. The Flutter web app
/// listens for this message in `web_oauth_web.dart`.
pub async fn handle_callback(
    State(state): State<OauthGoogleState>,
    _headers: axum::http::HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> impl IntoResponse {
    // Unified callback page: every client hits this with `Accept: text/html`
    // (Chrome Custom Tabs on mobile + popup windows on the web both do), so
    // an Accept-header sniff can't reliably separate them. Instead we ship
    // one HTML page that decides at runtime:
    //
    //   * Popup (web):  `window.opener` is non-null → postMessage + close.
    //   * CCT (mobile): `window.opener` is null → navigate to the
    //                   `mezaam://oauth-callback` deep link, which the OS
    //                   hands to `flutter_web_auth_2`'s intent filter.
    //
    // This removes the previous "Accept-header heuristic" that produced a
    // silent hang on Android / iOS when Google's redirect reached a CCT.

    state.remember_callback(&q).await;

    // Build deep-link URL (used by the mobile branch) and (key,val) pair
    // (used by the web branch).
    let mut deep = match reqwest::Url::parse("mezaam://oauth-callback") {
        Ok(u) => u,
        Err(e) => {
            tracing::error!("oauth callback: failed to parse deep link base: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "deep link init failed").into_response();
        }
    };

    let (key, val) = {
        let mut pairs = deep.query_pairs_mut();
        let kv = if let Some(err) = &q.error {
            pairs.append_pair("error", err);
            if let Some(desc) = &q.error_description {
                pairs.append_pair("error_description", desc);
            }
            ("error", err.clone())
        } else if let Some(code) = &q.code {
            pairs.append_pair("code", code);
            ("code", code.clone())
        } else {
            pairs.append_pair("error", "no_code");
            pairs.append_pair(
                "error_description",
                "Google returned neither a code nor an error",
            );
            ("error", "no_code".to_owned())
        };
        if let Some(state) = &q.state {
            pairs.append_pair("state", state);
        }
        drop(pairs);
        kv
    };

    // Both values are user-controlled (Google's `code` / `error` /
    // `error_description` come from the URL). Encode them as JSON
    // string literals so any `<`, `>`, `"`, `\\`, control chars, or
    // `</script>` sequences are escaped uniformly. The `key` is a
    // hard-coded server-side string so it does not need escaping.
    let val_js = serde_json::to_string(val.as_str()).unwrap_or_else(|_| "\"\"".to_owned());
    let deep_js = serde_json::to_string(&deep.to_string()).unwrap_or_else(|_| "\"\"".to_owned());
    let state_js = serde_json::to_string(&q.state).unwrap_or_else(|_| "null".to_owned());

    let html = format!(
        r#"<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>Signing in to Meza…</title>
<style>body{{background:#0b0705;color:#e8e0d8;font-family:system-ui,sans-serif;
display:flex;align-items:center;justify-content:center;height:100vh;margin:0;}}
p{{opacity:.6;font-size:14px;text-align:center;max-width:20em;}}
a{{color:#ff8a3d;}}</style></head>
<body>
<p id="status">Signing in…</p>
<script>
(function(){{
  var msg    = {{type:"meza-oauth"}};
  msg["{key}"] = {val};
  var state  = {state};
  if (state !== null) {{
    msg["state"] = state;
  }}
  var deep   = {deep};
  function showLink(prefix){{
    // Programmatic DOM construction so the deep-link URL never round-
    // trips through innerHTML — defends against any residual XSS even
    // if Google ever changes its callback param shapes.
    var s = document.getElementById("status");
    s.textContent = prefix + " ";
    var a = document.createElement("a");
    a.href = deep;
    a.textContent = "tap here";
    s.appendChild(a);
    s.appendChild(document.createTextNode("."));
  }}
  try {{
    if (window.opener) {{
      window.opener.postMessage(msg, "*");
      setTimeout(function(){{window.close();}}, 400);
      document.getElementById("status").textContent = "Done. You can close this window.";
    }} else {{
      showLink("Returning to Meza… if nothing happens,");
      window.location.replace(deep);
    }}
  }} catch (e) {{
    showLink("Sign-in failed. To return to the app,");
  }}
}})();
</script>
</body>
</html>"#,
        key = key,
        val = val_js,
        state = state_js,
        deep = deep_js,
    );

    tracing::debug!("oauth callback: serving unified HTML + deep-link fallback");
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_claim_extracted_from_synthetic_jwt() {
        // {"email":"you@gmail.com"} base64url-encoded, with dummy header
        // and empty signature. Good enough to exercise the claim path.
        let header = "eyJhbGciOiJSUzI1NiJ9"; // {"alg":"RS256"}
        let payload = "eyJlbWFpbCI6InlvdUBnbWFpbC5jb20ifQ"; // {"email":"you@gmail.com"}
        let sig = "";
        let jwt = format!("{header}.{payload}.{sig}");
        assert_eq!(extract_email_claim(&jwt).as_deref(), Some("you@gmail.com"));
    }

    #[test]
    fn email_claim_missing_returns_none() {
        let header = "eyJhbGciOiJSUzI1NiJ9";
        let payload = "eyJzdWIiOiIxMjMifQ"; // {"sub":"123"}
        let jwt = format!("{header}.{payload}.");
        assert_eq!(extract_email_claim(&jwt), None);
    }

    #[test]
    fn not_configured_bubbles_when_env_missing() {
        let s = OauthGoogleState {
            client: reqwest::Client::new(),
            credentials: None,
            pending_callbacks: Arc::new(Mutex::new(HashMap::new())),
        };
        assert!(matches!(s.credentials(), Err(OauthError::NotConfigured)));
    }

    #[tokio::test]
    async fn callback_poll_returns_code_once() {
        let s = OauthGoogleState::new();
        let q = CallbackQuery {
            code: Some("code-123".to_owned()),
            state: Some("state-123".to_owned()),
            error: None,
            error_description: None,
        };
        s.remember_callback(&q).await;

        let first = handle_callback_poll(
            State(s.clone()),
            Json(CallbackPollRequest {
                state: "state-123".to_owned(),
            }),
        )
        .await
        .expect("poll ok")
        .0;
        assert_eq!(first.status, "ready");
        assert_eq!(first.code.as_deref(), Some("code-123"));

        let second = handle_callback_poll(
            State(s),
            Json(CallbackPollRequest {
                state: "state-123".to_owned(),
            }),
        )
        .await
        .expect("poll ok")
        .0;
        assert_eq!(second.status, "pending");
        assert!(second.code.is_none());
    }
}
