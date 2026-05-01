//! Server-side Gmail ingester.
//!
//! One tokio task per mail-connected user. The task:
//!
//!   1. Reads the user's `mail_account` row from tenant SQLite.
//!   2. Ensures `access_token` is fresh (refreshes via `oauth_google`
//!      exchange if stale).
//!   3. Calls Gmail `messages.list` + `messages.get` (metadata format).
//!   4. Upserts each envelope into tenant `message_envelope` with an
//!      incrementing `server_seq`.
//!   5. Advances `sync_cursor` to the high-watermark seq.
//!
//! The Flutter client's `SyncEngine` then hits `/v1/mail/delta` for
//! the rows it hasn't seen and `/v1/mail/apply` to push outbound ops.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    extract::{Path as AxumPath, Query, State},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use base64::{engine::general_purpose, Engine as _};
use futures::stream::TryStreamExt;
use mezaam_store::{now_unix, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;
use thiserror::Error;
use tokio::sync::{oneshot, Mutex};
use uuid::Uuid;

const SYNC_INTERVAL_SECS: u64 = 300; // 5 minutes
const LIST_MAX: usize = 150;
const TOKEN_REFRESH_WINDOW_SECS: i64 = 600;

#[derive(Clone)]
pub struct MailSyncState {
    pub store: Option<Store>,
    pub http: reqwest::Client,
    pub oauth: crate::oauth_google::OauthGoogleState,
    pub runners: Arc<Mutex<HashMap<String, oneshot::Sender<()>>>>,
    /// GeoIP backend used to enrich the Received chain into origin
    /// country / city. Defaults to a no-op resolver; bind a real
    /// MaxMind backend at startup with [`MailSyncState::with_geoip`].
    pub geoip: Arc<dyn crate::origin_ip::GeoIp>,
}

impl MailSyncState {
    pub fn new(oauth: crate::oauth_google::OauthGoogleState) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            store: None,
            http,
            oauth,
            runners: Arc::new(Mutex::new(HashMap::new())),
            geoip: Arc::new(crate::origin_ip::NoopGeoIp),
        }
    }

    pub fn with_store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_geoip(mut self, geoip: Arc<dyn crate::origin_ip::GeoIp>) -> Self {
        self.geoip = geoip;
        self
    }
}

impl axum::extract::FromRef<crate::app::AppState> for MailSyncState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.mail_sync.clone()
    }
}

// ── Errors ───────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum MailSyncError {
    #[error("persistence not configured")]
    NoStore,
    #[error("unknown account")]
    UnknownAccount,
    #[error("invalid request: {0}")]
    Invalid(String),
    #[error("upstream: {0}")]
    Upstream(String),
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
}

impl IntoResponse for MailSyncError {
    fn into_response(self) -> axum::response::Response {
        let s = match &self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::UnknownAccount => StatusCode::NOT_FOUND,
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Upstream(_) | Self::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (s, Json(serde_json::json!({"error": self.to_string()}))).into_response()
    }
}

// ── POST /v1/mail/accounts/add ───────────────────────────────────────────────
// Client finishes Google OAuth, persists tokens locally, and also tells
// the gateway the refresh_token so server-side sync can run while the
// device is offline. Idempotent — repeat calls overwrite the token.

#[derive(Debug, Deserialize)]
pub struct AccountAddRequest {
    pub user_id: String,
    pub email: String,
    pub refresh_token: String,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub access_expires_unix: Option<i64>,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default)]
    pub scope: String,
}

fn default_provider() -> String {
    "gmail".into()
}

#[derive(Debug, Serialize)]
pub struct AccountView {
    pub id: String,
    pub provider: String,
    pub email: String,
    pub enabled: bool,
}

pub async fn handle_account_add(
    State(state): State<MailSyncState>,
    Json(req): Json<AccountAddRequest>,
) -> Result<Json<AccountView>, MailSyncError> {
    let store = state.store.clone().ok_or(MailSyncError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let now = now_unix();
    let id = account_id_for(&req.provider, &req.email);

    sqlx::query(
        r"INSERT INTO mail_account
            (id, provider, email, refresh_token, access_token, access_expires_unix,
             scope, enabled, created_at_unix, updated_at_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
          ON CONFLICT(provider, email) DO UPDATE SET
            refresh_token       = excluded.refresh_token,
            access_token        = excluded.access_token,
            access_expires_unix = excluded.access_expires_unix,
            scope               = excluded.scope,
            enabled             = 1,
            updated_at_unix     = excluded.updated_at_unix",
    )
    .bind(&id)
    .bind(&req.provider)
    .bind(&req.email)
    .bind(&req.refresh_token)
    .bind(&req.access_token)
    .bind(req.access_expires_unix.unwrap_or(0))
    .bind(&req.scope)
    .bind(now)
    .bind(now)
    .execute(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    // Kick a sync immediately so new accounts hydrate fast.
    ensure_runner(&state, req.user_id.clone()).await;

    Ok(Json(AccountView {
        id,
        provider: req.provider,
        email: req.email,
        enabled: true,
    }))
}

fn account_id_for(provider: &str, email: &str) -> String {
    // Deterministic-but-opaque id from provider+email.
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(provider.as_bytes());
    h.update(b":");
    h.update(email.as_bytes());
    let digest = h.finalize();
    format!("acc_{}", hex::encode(&digest[..8]))
}

// ── POST /v1/mail/accounts/add_imap ──────────────────────────────────────────
// IMAP credentials flow: client collects host/port/user/password via
// UI, posts here. Gateway AES-GCM encrypts the password with the
// deployment master key, stores the bundle in `mail_account.refresh_token`
// (JSON), and kicks a sync cycle.

#[derive(Debug, Deserialize)]
pub struct AccountAddImapRequest {
    pub user_id: String,
    pub email: String,
    pub host: String,
    #[serde(default = "default_imap_port")]
    pub port: u16,
    #[serde(default = "default_true")]
    pub tls: bool,
    pub username: String,
    pub password: String,
}

fn default_imap_port() -> u16 {
    993
}
fn default_true() -> bool {
    true
}

pub async fn handle_account_add_imap(
    State(state): State<MailSyncState>,
    Json(req): Json<AccountAddImapRequest>,
) -> Result<Json<AccountView>, MailSyncError> {
    let store = state.store.clone().ok_or(MailSyncError::NoStore)?;

    // Encrypt password + build JSON credential bundle.
    let bundle = crate::imap_sync::creds_to_json(
        req.host.clone(),
        req.port,
        req.tls,
        req.username.clone(),
        &req.password,
    )
    .map_err(|e| MailSyncError::Invalid(format!("credentials: {e}")))?;

    let tenant = store.tenant(&req.user_id).await?;
    let now = now_unix();
    let id = account_id_for("imap", &req.email);

    sqlx::query(
        r"INSERT INTO mail_account
            (id, provider, email, refresh_token, access_token, access_expires_unix,
             scope, enabled, created_at_unix, updated_at_unix)
          VALUES (?, 'imap', ?, ?, NULL, 0, 'imap', 1, ?, ?)
          ON CONFLICT(provider, email) DO UPDATE SET
            refresh_token   = excluded.refresh_token,
            enabled         = 1,
            updated_at_unix = excluded.updated_at_unix",
    )
    .bind(&id)
    .bind(&req.email)
    .bind(&bundle)
    .bind(now)
    .bind(now)
    .execute(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    ensure_runner(&state, req.user_id.clone()).await;

    Ok(Json(AccountView {
        id,
        provider: "imap".into(),
        email: req.email,
        enabled: true,
    }))
}

// ── POST /v1/mail/accounts/test_imap ────────────────────────────────────────
// Attempt an IMAP login with the supplied credentials without persisting
// anything. Used by the IMAP setup form's "Test Connection" button.

#[derive(Debug, Deserialize)]
pub struct AccountTestImapRequest {
    pub host: String,
    #[serde(default = "default_imap_port")]
    pub port: u16,
    #[serde(default = "default_true")]
    pub tls: bool,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct AccountTestImapResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn handle_test_imap(
    Json(req): Json<AccountTestImapRequest>,
) -> Json<AccountTestImapResponse> {
    if req.host.is_empty() || req.username.is_empty() || req.password.is_empty() {
        return Json(AccountTestImapResponse {
            ok: false,
            error: Some("host, username and password are required".into()),
        });
    }

    let creds = crate::imap_sync::ImapCredentials {
        host: req.host,
        port: req.port,
        tls: req.tls,
        username: req.username,
        password: req.password,
    };

    match crate::imap_sync::open_session(&creds).await {
        Ok(mut session) => {
            let _ = session.logout().await;
            Json(AccountTestImapResponse {
                ok: true,
                error: None,
            })
        }
        Err(e) => Json(AccountTestImapResponse {
            ok: false,
            error: Some(e.to_string()),
        }),
    }
}

// ── POST /v1/mail/sync/run ───────────────────────────────────────────────────
// Force-run the sync loop for one user. Useful after the Flutter
// client first adds an account — avoids waiting 5 minutes.

#[derive(Debug, Deserialize)]
pub struct SyncRunRequest {
    pub user_id: String,
}

#[derive(Debug, Serialize)]
pub struct SyncRunResponse {
    pub user_id: String,
    pub accounts_synced: usize,
    pub envelopes_written: usize,
    pub errors: Vec<String>,
}

pub async fn handle_sync_run(
    State(state): State<MailSyncState>,
    Json(req): Json<SyncRunRequest>,
) -> Result<Json<SyncRunResponse>, MailSyncError> {
    let store = state.store.clone().ok_or(MailSyncError::NoStore)?;
    let report = sync_once(&state, &store, &req.user_id).await?;
    ensure_runner(&state, req.user_id.clone()).await;
    Ok(Json(report))
}

// ── POST /v1/mail/delta ──────────────────────────────────────────────────────
// Client SyncEngine pulls envelopes + attachment meta with
// `server_seq > since`.

#[derive(Debug, Deserialize)]
pub struct DeltaRequest {
    pub user_id: String,
    pub account_id: String,
    #[serde(default)]
    pub since: i64,
    #[serde(default = "default_delta_limit")]
    pub limit: i64,
}

fn default_delta_limit() -> i64 {
    200
}

#[derive(Debug, Serialize)]
pub struct DeltaResponse {
    pub envelopes: Vec<Value>,
    pub attachments: Vec<Value>,
    pub high_watermark: i64,
}

pub async fn handle_delta(
    State(state): State<MailSyncState>,
    Json(req): Json<DeltaRequest>,
) -> Result<Json<DeltaResponse>, MailSyncError> {
    let store = state.store.clone().ok_or(MailSyncError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let limit = req.limit.clamp(1, 500);

    let rows = sqlx::query(
        r"SELECT id, account_id, thread_id, message_uid, subject, body_preview,
                 from_address, from_domain, is_outbound, unread, has_attachments,
                 folder, sent_at_unix, server_seq, in_reply_to, references_chain,
                 origin_country, origin_city, auth_dkim, auth_spf, auth_dmarc,
                 is_bulk, list_id, unsubscribe_url
          FROM message_envelope
          WHERE account_id = ? AND server_seq > ?
          ORDER BY server_seq ASC
          LIMIT ?",
    )
    .bind(&req.account_id)
    .bind(req.since)
    .bind(limit)
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    let mut hwm = req.since;
    let envelopes = rows
        .into_iter()
        .map(|r| {
            let server_seq: i64 = r.get("server_seq");
            hwm = hwm.max(server_seq);
            serde_json::json!({
                "id":              r.get::<String, _>("id"),
                "account_id":      r.get::<String, _>("account_id"),
                "thread_id":       r.get::<String, _>("thread_id"),
                "message_uid":     r.get::<String, _>("message_uid"),
                "subject":         r.get::<String, _>("subject"),
                "body_preview":    r.get::<String, _>("body_preview"),
                "from_address":    r.get::<String, _>("from_address"),
                "from_domain":     r.get::<String, _>("from_domain"),
                "is_outbound":     r.get::<i64, _>("is_outbound") != 0,
                "unread":          r.get::<i64, _>("unread") != 0,
                "has_attachments": r.get::<i64, _>("has_attachments") != 0,
                "folder":          r.get::<String, _>("folder"),
                "sent_at_ms":      r.get::<i64, _>("sent_at_unix") * 1000,
                "server_seq":      server_seq,
                "in_reply_to":     r.get::<Option<String>, _>("in_reply_to"),
                "references_chain": r.get::<Option<String>, _>("references_chain"),
                "origin_country":  r.get::<Option<String>, _>("origin_country"),
                "origin_city":     r.get::<Option<String>, _>("origin_city"),
                "auth_dkim":       r.get::<i64, _>("auth_dkim"),
                "auth_spf":        r.get::<i64, _>("auth_spf"),
                "auth_dmarc":      r.get::<i64, _>("auth_dmarc"),
                "is_bulk":         r.get::<i64, _>("is_bulk") != 0,
                "list_id":         r.get::<Option<String>, _>("list_id"),
                "unsubscribe_url": r.get::<Option<String>, _>("unsubscribe_url"),
            })
        })
        .collect::<Vec<Value>>();

    // Attachment rows scoped to the same message_ids in this batch.
    let message_ids: Vec<String> = envelopes
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let attachments = if message_ids.is_empty() {
        Vec::new()
    } else {
        let placeholders = vec!["?"; message_ids.len()].join(",");
        let sql = format!(
            "SELECT id, message_id, filename, content_type, size_bytes, sha256, object_url
             FROM attachment_meta WHERE message_id IN ({placeholders})"
        );
        let mut q = sqlx::query_as::<
            _,
            (String, String, String, String, i64, String, Option<String>),
        >(&sql);
        for id in &message_ids {
            q = q.bind(id);
        }
        let rows = q
            .fetch_all(&tenant.pool)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        rows.into_iter()
            .map(|r| {
                serde_json::json!({
                    "id":           r.0,
                    "message_id":   r.1,
                    "filename":     r.2,
                    "content_type": r.3,
                    "size_bytes":   r.4,
                    "sha256":       r.5,
                    "object_url":   r.6.unwrap_or_default(),
                })
            })
            .collect()
    };

    Ok(Json(DeltaResponse {
        envelopes,
        attachments,
        high_watermark: hwm,
    }))
}

// ── POST /v1/mail/apply ──────────────────────────────────────────────────────
// Client pushes a mutation op with an idempotency key. Gateway records
// + executes once, returns `success` / `permanent_failure` /
// `transient_failure`.

#[derive(Debug, Deserialize)]
pub struct ApplyRequest {
    pub user_id: String,
    pub op: String,
    #[serde(default)]
    pub payload_json: String,
    pub idempotency_key: String,
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyStatus {
    Success,
    PermanentFailure,
    TransientFailure,
}

#[derive(Debug, Serialize)]
pub struct ApplyResponse {
    pub status: ApplyStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn handle_apply(
    State(state): State<MailSyncState>,
    Json(req): Json<ApplyRequest>,
) -> Result<Json<ApplyResponse>, MailSyncError> {
    let store = state.store.clone().ok_or(MailSyncError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let now = now_unix();
    let account_id = req.account_id.clone().unwrap_or_default();

    // Idempotency check: if we've seen this key before, return the
    // cached outcome without re-executing.
    let existing: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT status, result_json, error FROM outbound_queue WHERE idempotency_key = ?",
    )
    .bind(&req.idempotency_key)
    .fetch_optional(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    if let Some((status, result_json, error)) = existing {
        let kind = match status.as_str() {
            "succeeded" => ApplyStatus::Success,
            "failed" => ApplyStatus::PermanentFailure,
            _ => ApplyStatus::TransientFailure,
        };
        let result = result_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        return Ok(Json(ApplyResponse {
            status: kind,
            result,
            error,
        }));
    }

    // Record pending.
    sqlx::query(
        r"INSERT INTO outbound_queue
            (idempotency_key, account_id, op, payload_json, status, created_at_unix, updated_at_unix)
          VALUES (?, ?, ?, ?, 'pending', ?, ?)",
    )
    .bind(&req.idempotency_key)
    .bind(&account_id)
    .bind(&req.op)
    .bind(&req.payload_json)
    .bind(now)
    .bind(now)
    .execute(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    // Execute the op. Only `mark_read` + `archive` land in MVP.
    let outcome = execute_op(&state, &tenant.pool, &req).await;
    let (kind, result_json, error_text) = match outcome {
        Ok(result) => ("succeeded", serde_json::to_string(&result).ok(), None),
        Err(e) => {
            // Treat 4xx-ish errors as permanent; everything else
            // transient. Gmail errors that look like auth problems
            // propagate as transient so the client retries after a
            // re-login.
            let msg = e.to_string();
            let status =
                if msg.contains("401") || msg.contains("403") || msg.contains("invalid_grant") {
                    "failed"
                } else {
                    "pending"
                };
            (status, None, Some(msg))
        }
    };

    sqlx::query(
        r"UPDATE outbound_queue
          SET status = ?, result_json = ?, error = ?, attempts = attempts + 1,
              updated_at_unix = ?
          WHERE idempotency_key = ?",
    )
    .bind(kind)
    .bind(&result_json)
    .bind(&error_text)
    .bind(now_unix())
    .bind(&req.idempotency_key)
    .execute(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    let status = match kind {
        "succeeded" => ApplyStatus::Success,
        "failed" => ApplyStatus::PermanentFailure,
        _ => ApplyStatus::TransientFailure,
    };
    let result = result_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    Ok(Json(ApplyResponse {
        status,
        result,
        error: error_text,
    }))
}

async fn execute_op(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    req: &ApplyRequest,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    let payload: Value = if req.payload_json.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&req.payload_json).unwrap_or(Value::Null)
    };

    match req.op.as_str() {
        "mark_read" => {
            let message_id = payload
                .get("message_id")
                .and_then(Value::as_str)
                .ok_or("mark_read: missing message_id")?;
            let read = payload.get("read").and_then(Value::as_bool).unwrap_or(true);
            // Local tenant reflection so /delta surfaces it.
            sqlx::query("UPDATE message_envelope SET unread = ?, updated_at_unix = ? WHERE id = ?")
                .bind(i64::from(!read))
                .bind(now_unix())
                .bind(message_id)
                .execute(pool)
                .await?;
            // Upstream Gmail call — toggle UNREAD label.
            if let Some(account_id) = req.account_id.as_deref() {
                let token = active_access_token(state, pool, account_id).await?;
                let body = if read {
                    serde_json::json!({"removeLabelIds": ["UNREAD"]})
                } else {
                    serde_json::json!({"addLabelIds": ["UNREAD"]})
                };
                let url = format!(
                    "https://gmail.googleapis.com/gmail/v1/users/me/messages/{message_id}/modify"
                );
                state
                    .http
                    .post(&url)
                    .bearer_auth(&token)
                    .json(&body)
                    .send()
                    .await?
                    .error_for_status()?;
            }
            Ok(serde_json::json!({"ok": true}))
        }
        "archive" => {
            let thread_id = payload
                .get("thread_id")
                .and_then(Value::as_str)
                .ok_or("archive: missing thread_id")?;
            if let Some(account_id) = req.account_id.as_deref() {
                let token = active_access_token(state, pool, account_id).await?;
                let url = format!(
                    "https://gmail.googleapis.com/gmail/v1/users/me/threads/{thread_id}/modify"
                );
                state
                    .http
                    .post(&url)
                    .bearer_auth(&token)
                    .json(&serde_json::json!({"removeLabelIds": ["INBOX"]}))
                    .send()
                    .await?
                    .error_for_status()?;
            }
            Ok(serde_json::json!({"ok": true}))
        }
        "send_reply" => {
            let thread_id = payload
                .get("thread_id")
                .and_then(Value::as_str)
                .ok_or("send_reply: missing thread_id")?;
            let body = payload
                .get("body")
                .and_then(Value::as_str)
                .ok_or("send_reply: missing body")?;

            if let Some(account_id) = req.account_id.as_deref() {
                let token = active_access_token(state, pool, account_id).await?;

                // Fetch the original thread to get recipient and subject
                let thread: Value = state
                    .http
                    .get(format!(
                        "https://gmail.googleapis.com/gmail/v1/users/me/threads/{thread_id}"
                    ))
                    .bearer_auth(&token)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await
                    .map_err(|e| format!("parse thread: {e}"))?;

                let messages = thread
                    .get("messages")
                    .and_then(Value::as_array)
                    .ok_or("send_reply: thread has no messages")?;
                let first = messages.first().ok_or("send_reply: empty thread")?;
                let headers = first
                    .get("payload")
                    .and_then(|p| p.get("headers"))
                    .and_then(Value::as_array)
                    .ok_or("send_reply: missing headers")?;

                let from = headers
                    .iter()
                    .find(|h| h.get("name").and_then(Value::as_str) == Some("From"))
                    .and_then(|h| h.get("value").and_then(Value::as_str))
                    .ok_or("send_reply: missing From header")?;
                let subject = headers
                    .iter()
                    .find(|h| h.get("name").and_then(Value::as_str) == Some("Subject"))
                    .and_then(|h| h.get("value").and_then(Value::as_str))
                    .unwrap_or("Re: (no subject)");

                // Build RFC 5322 raw message with proper reply formatting
                let to = extract_email_address(from)?;
                let reply_subject = if subject.to_lowercase().starts_with("re:") {
                    subject.to_string()
                } else {
                    format!("Re: {subject}")
                };

                // Simple text/plain message encoding (base64url for Gmail)
                let raw_message = format!(
                    "To: {to}\r\nSubject: {reply_subject}\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\n{body}"
                );
                let encoded = general_purpose::URL_SAFE_NO_PAD.encode(&raw_message);

                // Send via Gmail API
                let url = "https://gmail.googleapis.com/gmail/v1/users/me/messages/send";
                let resp: Value = state
                    .http
                    .post(url)
                    .bearer_auth(&token)
                    .json(&serde_json::json!({
                        "raw": encoded,
                        "threadId": thread_id
                    }))
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await
                    .map_err(|e| format!("send parse: {e}"))?;

                Ok(serde_json::json!({
                    "ok": true,
                    "message_id": resp.get("id").and_then(Value::as_str)
                }))
            } else {
                Err("send_reply: missing account_id".into())
            }
        }
        "send_reply_all" | "forward_to_contact" | "schedule_meeting" | "convert_to_task"
        | "accept_meeting" | "propose_time" | "snooze" | "unsubscribe" => Ok(serde_json::json!({
            "ok": true,
            "queued_only": true,
            "op": req.op,
        })),
        other => Err(format!("unsupported op: {other}").into()),
    }
}

// ── Sync loop + Gmail API plumbing ──────────────────────────────────────────

async fn ensure_runner(state: &MailSyncState, user_id: String) {
    let mut guard = state.runners.lock().await;
    if guard.contains_key(&user_id) {
        return;
    }
    let (tx, mut rx) = oneshot::channel();
    let state_clone = state.clone();
    let uid = user_id.clone();
    tokio::spawn(async move {
        tracing::info!(user_id = %uid, "mail_sync: runner spawning");
        loop {
            if let Some(store) = &state_clone.store {
                match sync_once(&state_clone, store, &uid).await {
                    Ok(rep) => tracing::debug!(
                        user_id = %uid,
                        written = rep.envelopes_written,
                        "mail_sync: cycle ok"
                    ),
                    Err(e) => tracing::warn!(user_id = %uid, "mail_sync: cycle failed: {e}"),
                }
            }
            // Sleep one interval, plus ±10% jitter so a fleet of
            // tenants doesn't refresh in lockstep and DoS Gmail.
            let jitter = {
                use rand::Rng;
                let max = (SYNC_INTERVAL_SECS as i64) / 10; // ±30s on 300s
                rand::thread_rng().gen_range(-max..=max)
            };
            let sleep_secs = ((SYNC_INTERVAL_SECS as i64).saturating_add(jitter)).max(60) as u64;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(sleep_secs)) => {}
                _ = &mut rx => {
                    tracing::info!(user_id = %uid, "mail_sync: shutting down");
                    break;
                }
            }
        }
    });
    guard.insert(user_id, tx);
}

async fn sync_once(
    state: &MailSyncState,
    store: &Store,
    user_id: &str,
) -> Result<SyncRunResponse, MailSyncError> {
    let tenant = store.tenant(user_id).await?;

    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT id, email, refresh_token, provider FROM mail_account WHERE enabled = 1",
    )
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    let mut report = SyncRunResponse {
        user_id: user_id.to_owned(),
        accounts_synced: 0,
        envelopes_written: 0,
        errors: Vec::new(),
    };

    for (account_id, _email, rt, provider) in rows {
        let result = match provider.as_str() {
            "imap" => sync_account_imap(&tenant.pool, &account_id, &rt).await,
            _ => sync_account(state, &tenant.pool, &account_id).await,
        };
        match result {
            Ok(written) => {
                report.accounts_synced += 1;
                report.envelopes_written += written;
            }
            Err(e) => {
                report.errors.push(format!("{account_id}: {e}"));
            }
        }
    }

    Ok(report)
}

async fn sync_account_imap(
    pool: &sqlx::SqlitePool,
    account_id: &str,
    bundle_json: &str,
) -> Result<usize, MailSyncError> {
    let creds = crate::imap_sync::json_to_creds(bundle_json)
        .map_err(|e| MailSyncError::Upstream(format!("imap creds: {e}")))?;

    let mut session = crate::imap_sync::open_session(&creds)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    let outcome = crate::imap_sync::fetch_recent(&mut session, "INBOX", 100)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    crate::imap_sync::close_session(session).await;

    // UIDVALIDITY drift detection (RFC 3501 §2.3.1.1). When the server
    // resets its UID sequence the previously-cached UIDs no longer
    // address the same messages, so we wipe the account's envelopes
    // and let the fresh fetch repopulate from a clean slate.
    if let Some(new_uv) = outcome.uidvalidity {
        let stored: Option<(Option<i64>,)> =
            sqlx::query_as("SELECT imap_uidvalidity FROM mail_account WHERE id = ?")
                .bind(account_id)
                .fetch_optional(pool)
                .await
                .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        let old_uv = stored.and_then(|(v,)| v).map(|v| v as u32);
        match old_uv {
            Some(old) if old != new_uv => {
                tracing::warn!(
                    account_id,
                    old,
                    new = new_uv,
                    "imap: UIDVALIDITY changed — purging cached envelopes"
                );
                sqlx::query("DELETE FROM message_envelope WHERE account_id = ?")
                    .bind(account_id)
                    .execute(pool)
                    .await
                    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
            }
            _ => {}
        }
        sqlx::query(
            "UPDATE mail_account SET imap_uidvalidity = ?, updated_at_unix = ? WHERE id = ?",
        )
        .bind(new_uv as i64)
        .bind(now_unix())
        .bind(account_id)
        .execute(pool)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    }

    let mut next_seq = current_watermark(pool, account_id).await? + 1;
    let mut written = 0usize;
    for f in outcome.envelopes {
        let id = format!("imap:{}:{}", account_id, f.uid);
        let existing: Option<(i64,)> =
            sqlx::query_as("SELECT server_seq FROM message_envelope WHERE id = ?")
                .bind(&id)
                .fetch_optional(pool)
                .await
                .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        if existing.is_some() {
            continue;
        }

        let from_domain = f
            .from_address
            .split('@')
            .nth(1)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let env = ParsedEnvelope {
            id: id.clone(),
            account_id: account_id.to_owned(),
            thread_id: id.clone(),
            message_uid: f.uid.to_string(),
            rfc5322_message_id: None,
            subject: f.subject,
            body_preview: f.body_preview,
            from_address: f.from_address,
            from_domain,
            is_outbound: false,
            unread: f.is_unread,
            has_attachments: f.has_attachments,
            sent_at_unix: f.sent_at_unix,
            received_at_unix: now_unix(),
            in_reply_to: None,
            references_chain: None,
            origin_ip: None,
            origin_country: None,
            origin_city: None,
            origin_relay: None,
            is_bulk: false,
            list_id: None,
            unsubscribe_url: None,
            auth_dkim: 0,
            auth_spf: 0,
            auth_dmarc: 0,
            auto_submitted: false,
        };
        let seq = next_seq;
        next_seq += 1;
        insert_envelope(pool, &env, seq).await?;
        written += 1;
    }

    sqlx::query(
        r"INSERT INTO sync_cursor
            (account_id, entity, last_server_seq, last_pulled_unix, failure_streak, last_error)
          VALUES (?, 'mail', ?, ?, 0, NULL)
          ON CONFLICT(account_id, entity) DO UPDATE SET
            last_server_seq  = excluded.last_server_seq,
            last_pulled_unix = excluded.last_pulled_unix,
            failure_streak   = 0,
            last_error       = NULL",
    )
    .bind(account_id)
    .bind(next_seq - 1)
    .bind(now_unix())
    .execute(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    Ok(written)
}

async fn sync_account(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<usize, MailSyncError> {
    let token = active_access_token(state, pool, account_id)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    // Adaptive newer_than window: how many days since the last successful
    // pull, plus a 7-day overlap so we never miss messages re-categorised
    // late by Gmail. Clamped to [7, 365] so a long-idle account doesn't
    // demand the full mailbox in one call.
    let last_pulled = sqlx::query_scalar::<_, i64>(
        "SELECT last_pulled_unix FROM sync_cursor WHERE account_id = ? AND entity = 'mail'",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?
    .unwrap_or(0);
    let now = now_unix();
    let days_since = if last_pulled > 0 {
        ((now - last_pulled) / 86_400).max(0)
    } else {
        30
    };
    let window_days = (days_since + 7).clamp(7, 365);
    let q = format!("newer_than:{window_days}d");

    // messages.list — metadata-only
    let list: Value = state
        .http
        .get("https://gmail.googleapis.com/gmail/v1/users/me/messages")
        .bearer_auth(&token)
        .query(&[
            ("maxResults", LIST_MAX.to_string().as_str()),
            ("labelIds", "INBOX"),
            ("q", q.as_str()),
        ])
        .send()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("list: {e}")))?
        .json()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("list parse: {e}")))?;

    let ids: Vec<String> = list
        .get("messages")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    let mut next_seq = current_watermark(pool, account_id).await? + 1;
    let mut written = 0usize;
    for id in ids.iter().take(LIST_MAX) {
        let url = format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{id}");
        let resp: Value = match state
            .http
            .get(&url)
            .bearer_auth(&token)
            .query(&[
                ("format", "metadata"),
                ("metadataHeaders", "From"),
                ("metadataHeaders", "To"),
                ("metadataHeaders", "Cc"),
                ("metadataHeaders", "Subject"),
                ("metadataHeaders", "Date"),
                ("metadataHeaders", "Message-ID"),
                ("metadataHeaders", "In-Reply-To"),
                ("metadataHeaders", "References"),
                ("metadataHeaders", "Reply-To"),
                ("metadataHeaders", "Return-Path"),
                ("metadataHeaders", "Received"),
                ("metadataHeaders", "Authentication-Results"),
                ("metadataHeaders", "List-ID"),
                ("metadataHeaders", "List-Unsubscribe"),
                ("metadataHeaders", "List-Unsubscribe-Post"),
                ("metadataHeaders", "Precedence"),
                ("metadataHeaders", "Auto-Submitted"),
            ])
            .send()
            .await
        {
            Ok(r) => match r.json().await {
                Ok(v) => v,
                Err(_) => continue,
            },
            Err(_) => continue,
        };

        let env = parse_gmail_envelope(&resp, account_id, id, state.geoip.as_ref());
        let existing: Option<(i64,)> =
            sqlx::query_as("SELECT server_seq FROM message_envelope WHERE id = ?")
                .bind(&env.id)
                .fetch_optional(pool)
                .await
                .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        if existing.is_some() {
            continue;
        }

        let seq = next_seq;
        next_seq += 1;
        insert_envelope(pool, &env, seq).await?;
        written += 1;
    }

    sqlx::query(
        r"INSERT INTO sync_cursor
            (account_id, entity, last_server_seq, last_pulled_unix, failure_streak, last_error)
          VALUES (?, 'mail', ?, ?, 0, NULL)
          ON CONFLICT(account_id, entity) DO UPDATE SET
            last_server_seq  = excluded.last_server_seq,
            last_pulled_unix = excluded.last_pulled_unix,
            failure_streak   = 0,
            last_error       = NULL",
    )
    .bind(account_id)
    .bind(next_seq - 1)
    .bind(now_unix())
    .execute(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    Ok(written)
}

async fn current_watermark(
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<i64, MailSyncError> {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT last_server_seq FROM sync_cursor WHERE account_id = ? AND entity = 'mail'",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    Ok(row.map(|r| r.0).unwrap_or(0))
}

struct ParsedEnvelope {
    id: String,
    account_id: String,
    thread_id: String,
    message_uid: String,
    rfc5322_message_id: Option<String>,
    subject: String,
    body_preview: String,
    from_address: String,
    from_domain: String,
    is_outbound: bool,
    unread: bool,
    has_attachments: bool,
    sent_at_unix: i64,
    received_at_unix: i64,
    in_reply_to: Option<String>,
    references_chain: Option<String>,
    origin_ip: Option<String>,
    origin_country: Option<String>,
    origin_city: Option<String>,
    origin_relay: Option<String>,
    is_bulk: bool,
    list_id: Option<String>,
    unsubscribe_url: Option<String>,
    auth_dkim: i64,
    auth_spf: i64,
    auth_dmarc: i64,
    auto_submitted: bool,
}

fn parse_gmail_envelope(
    v: &Value,
    account_id: &str,
    id: &str,
    geo: &dyn crate::origin_ip::GeoIp,
) -> ParsedEnvelope {
    let thread_id = v
        .get("threadId")
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_owned();
    let label_ids: Vec<&str> = v
        .get("labelIds")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let unread = label_ids.iter().any(|l| *l == "UNREAD");
    let is_outbound = label_ids.iter().any(|l| *l == "SENT");

    let mut subject = String::new();
    let mut from_addr = String::new();
    let mut rfc5322_message_id: Option<String> = None;
    let mut in_reply_to: Option<String> = None;
    let mut references_chain: Option<String> = None;
    let mut received_lines: Vec<String> = Vec::new();
    let mut auth_results: Option<String> = None;
    let mut list_id: Option<String> = None;
    let mut unsubscribe_url: Option<String> = None;
    let mut precedence: Option<String> = None;
    let mut auto_submitted_raw: Option<String> = None;

    if let Some(headers) = v.pointer("/payload/headers").and_then(Value::as_array) {
        for h in headers {
            let name = h.get("name").and_then(Value::as_str).unwrap_or("");
            let value = h.get("value").and_then(Value::as_str).unwrap_or("");
            match name {
                n if n.eq_ignore_ascii_case("Subject") => {
                    subject = crate::header_decode::decode_rfc2047(value)
                }
                n if n.eq_ignore_ascii_case("From") => from_addr = extract_email(value),
                n if n.eq_ignore_ascii_case("Message-ID")
                    || n.eq_ignore_ascii_case("Message-Id") =>
                {
                    rfc5322_message_id = Some(value.trim().to_owned())
                }
                n if n.eq_ignore_ascii_case("In-Reply-To") => {
                    in_reply_to = Some(value.trim().to_owned())
                }
                n if n.eq_ignore_ascii_case("References") => {
                    references_chain = Some(value.trim().to_owned())
                }
                n if n.eq_ignore_ascii_case("Received") => received_lines.push(value.to_owned()),
                n if n.eq_ignore_ascii_case("Authentication-Results") => {
                    auth_results = Some(value.to_owned())
                }
                n if n.eq_ignore_ascii_case("List-ID") || n.eq_ignore_ascii_case("List-Id") => {
                    list_id = Some(value.trim().to_owned())
                }
                n if n.eq_ignore_ascii_case("List-Unsubscribe") => {
                    unsubscribe_url = parse_unsubscribe_url(value)
                }
                n if n.eq_ignore_ascii_case("Precedence") => {
                    precedence = Some(value.trim().to_ascii_lowercase())
                }
                n if n.eq_ignore_ascii_case("Auto-Submitted") => {
                    auto_submitted_raw = Some(value.trim().to_ascii_lowercase())
                }
                _ => {}
            }
        }
    }
    let from_domain = from_addr
        .split('@')
        .nth(1)
        .unwrap_or_default()
        .to_ascii_lowercase();

    let snippet = v
        .get("snippet")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(500)
        .collect();

    let sent_ms = v
        .get("internalDate")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);

    let has_attachments = v
        .pointer("/payload/parts")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter().any(|p| {
                p.get("filename")
                    .and_then(Value::as_str)
                    .map_or(false, |f| !f.is_empty())
            })
        })
        .unwrap_or(false);

    // Origin geography from the Received chain.
    let received_refs: Vec<&str> = received_lines.iter().map(String::as_str).collect();
    let origin = crate::origin_ip::decode_received_chain(&received_refs, geo);

    // Authentication-Results parsing — three-state per mechanism
    // (1=pass, -1=fail, 0=unknown/missing).
    let (auth_dkim, auth_spf, auth_dmarc) = parse_auth_results(auth_results.as_deref());

    // Bulk classification from Precedence + List-ID + List-Unsubscribe.
    let is_bulk = matches!(
        precedence.as_deref(),
        Some("bulk") | Some("list") | Some("junk")
    ) || list_id.is_some()
        || unsubscribe_url.is_some();

    // Auto-Submitted: per RFC 3834, "no" or absent means human-sent;
    // anything else (auto-replied, auto-generated, …) is automation.
    let auto_submitted = match auto_submitted_raw.as_deref() {
        None | Some("no") => false,
        _ => true,
    };

    ParsedEnvelope {
        id: id.to_owned(),
        account_id: account_id.to_owned(),
        thread_id,
        message_uid: id.to_owned(),
        rfc5322_message_id,
        subject,
        body_preview: snippet,
        from_address: from_addr,
        from_domain,
        is_outbound,
        unread,
        has_attachments,
        sent_at_unix: sent_ms / 1000,
        received_at_unix: now_unix(),
        in_reply_to,
        references_chain,
        origin_ip: origin.ip,
        origin_country: origin.country,
        origin_city: origin.city,
        origin_relay: origin.relay,
        is_bulk,
        list_id,
        unsubscribe_url,
        auth_dkim,
        auth_spf,
        auth_dmarc,
        auto_submitted,
    }
}

/// Extract the first `<https://…>` or `<mailto:…>` URL from a
/// `List-Unsubscribe` header. Header values look like
/// `<mailto:unsubscribe@x.com>, <https://x.com/u?id=42>` per RFC 2369.
/// HTTPS is preferred so the UI can present a one-click unsubscribe.
fn parse_unsubscribe_url(value: &str) -> Option<String> {
    let mut https: Option<String> = None;
    let mut mailto: Option<String> = None;
    for raw in value.split(',') {
        let trimmed = raw
            .trim()
            .trim_start_matches('<')
            .trim_end_matches('>')
            .trim();
        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            if https.is_none() {
                https = Some(trimmed.to_owned());
            }
        } else if trimmed.starts_with("mailto:") && mailto.is_none() {
            mailto = Some(trimmed.to_owned());
        }
    }
    https.or(mailto)
}

/// Parse the `Authentication-Results` header into a `(dkim, spf, dmarc)`
/// triple where each value is +1 for pass, -1 for fail, 0 for missing.
fn parse_auth_results(value: Option<&str>) -> (i64, i64, i64) {
    let Some(raw) = value else { return (0, 0, 0) };
    let lower = raw.to_ascii_lowercase();
    let extract = |key: &str| -> i64 {
        // Look for `dkim=pass|fail` etc., tolerant to whitespace.
        let mut i = 0;
        while let Some(pos) = lower[i..].find(key) {
            let start = i + pos + key.len();
            let rest = &lower[start..];
            // Skip whitespace, then optional `=`, then whitespace.
            let mut chars = rest.char_indices();
            let mut after_eq = false;
            while let Some((_, c)) = chars.next() {
                if c.is_whitespace() {
                    continue;
                }
                if c == '=' {
                    after_eq = true;
                    break;
                }
                break;
            }
            if !after_eq {
                i = start;
                continue;
            }
            let tail = chars.as_str().trim_start();
            if tail.starts_with("pass") {
                return 1;
            }
            if tail.starts_with("fail")
                || tail.starts_with("permerror")
                || tail.starts_with("temperror")
                || tail.starts_with("softfail")
            {
                return -1;
            }
            return 0;
        }
        0
    };
    (extract("dkim"), extract("spf"), extract("dmarc"))
}

fn extract_email(from: &str) -> String {
    if let (Some(a), Some(b)) = (from.find('<'), from.find('>')) {
        if b > a {
            return from[a + 1..b].to_ascii_lowercase();
        }
    }
    from.trim().to_ascii_lowercase()
}

async fn insert_envelope(
    pool: &sqlx::SqlitePool,
    e: &ParsedEnvelope,
    server_seq: i64,
) -> Result<(), MailSyncError> {
    sqlx::query(
        r"INSERT INTO message_envelope
            (id, account_id, thread_id, message_uid, rfc5322_message_id, folder,
             subject, body_preview, from_address, from_domain, is_outbound, unread,
             has_attachments, sent_at_unix, received_at_unix, server_seq, updated_at_unix,
             in_reply_to, references_chain, origin_ip, origin_country, origin_city,
             origin_relay, is_bulk, list_id, unsubscribe_url,
             auth_dkim, auth_spf, auth_dmarc, auto_submitted)
          VALUES (?, ?, ?, ?, ?, 'inbox', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                  ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&e.id)
    .bind(&e.account_id)
    .bind(&e.thread_id)
    .bind(&e.message_uid)
    .bind(&e.rfc5322_message_id)
    .bind(&e.subject)
    .bind(&e.body_preview)
    .bind(&e.from_address)
    .bind(&e.from_domain)
    .bind(i64::from(e.is_outbound))
    .bind(i64::from(e.unread))
    .bind(i64::from(e.has_attachments))
    .bind(e.sent_at_unix)
    .bind(e.received_at_unix)
    .bind(server_seq)
    .bind(now_unix())
    .bind(&e.in_reply_to)
    .bind(&e.references_chain)
    .bind(&e.origin_ip)
    .bind(&e.origin_country)
    .bind(&e.origin_city)
    .bind(&e.origin_relay)
    .bind(i64::from(e.is_bulk))
    .bind(&e.list_id)
    .bind(&e.unsubscribe_url)
    .bind(e.auth_dkim)
    .bind(e.auth_spf)
    .bind(e.auth_dmarc)
    .bind(i64::from(e.auto_submitted))
    .execute(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    Ok(())
}

/// Public re-export so sibling modules (calendar, recommendations
/// hooks) can reuse the refresh-aware token resolver. Same body as the
/// internal `active_access_token` — kept identical to avoid drift.
pub async fn active_access_token_for_calendar(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<String, String> {
    active_access_token(state, pool, account_id).await
}

async fn active_access_token(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<String, String> {
    let row: Option<(Option<String>, i64, String)> = sqlx::query_as(
        "SELECT access_token, access_expires_unix, refresh_token
         FROM mail_account WHERE id = ?",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;

    let (access, expires, refresh) = row.ok_or_else(|| "unknown account".to_owned())?;

    if let Some(token) = access {
        if expires - TOKEN_REFRESH_WINDOW_SECS > now_unix() && !token.is_empty() {
            return Ok(token);
        }
    }

    // Refresh.
    let creds = state
        .oauth
        .credentials
        .as_ref()
        .ok_or_else(|| "oauth not configured".to_owned())?;
    let params = [
        ("client_id", creds.client_id.as_str()),
        ("client_secret", creds.client_secret.as_str()),
        ("refresh_token", refresh.as_str()),
        ("grant_type", "refresh_token"),
    ];
    let resp = state
        .http
        .post("https://oauth2.googleapis.com/token")
        .form(&params)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("refresh {status}: {body}"));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    let new_access = body
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| "refresh: no access_token".to_owned())?
        .to_owned();
    let expires_in = body
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(3600);
    let new_expires = now_unix() + expires_in;

    sqlx::query(
        "UPDATE mail_account SET access_token = ?, access_expires_unix = ?, updated_at_unix = ?
         WHERE id = ?",
    )
    .bind(&new_access)
    .bind(new_expires)
    .bind(now_unix())
    .bind(account_id)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;

    Ok(new_access)
}

// ── GET /v1/mail/messages/:message_id ────────────────────────────────────────
// Tier 3 full-body fetch. Reads envelope from tenant store, then pulls
// the full body on demand from the provider (Gmail format=full, or
// IMAP BODY.PEEK[TEXT] + BODYSTRUCTURE). Returns attachments metadata
// from tenant `attachment_meta` if populated; otherwise empty.

#[derive(Debug, Deserialize)]
pub struct MessageGetQuery {
    pub user_id: String,
}

pub async fn handle_message_get(
    State(state): State<MailSyncState>,
    AxumPath(message_id): AxumPath<String>,
    Query(q): Query<MessageGetQuery>,
) -> Result<Json<Value>, MailSyncError> {
    let store = state.store.clone().ok_or(MailSyncError::NoStore)?;
    let tenant = store.tenant(&q.user_id).await?;

    let row = sqlx::query(
        r"SELECT e.account_id, e.thread_id, e.message_uid, e.subject, e.body_preview,
                 e.from_address, e.from_domain, e.sent_at_unix,
                 e.unread, e.has_attachments, e.is_outbound, e.folder,
                 e.in_reply_to, e.references_chain, e.origin_country, e.origin_city,
                 e.auth_dkim, e.auth_spf, e.auth_dmarc, e.is_bulk,
                 e.list_id, e.unsubscribe_url
          FROM message_envelope e
          WHERE e.id = ?",
    )
    .bind(&message_id)
    .fetch_optional(&tenant.pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    let Some(row) = row else {
        return Err(MailSyncError::UnknownAccount);
    };
    let account_id: String = row.get("account_id");
    let thread_id: String = row.get("thread_id");
    let message_uid: String = row.get("message_uid");
    let subject: String = row.get("subject");
    let body_preview: String = row.get("body_preview");
    let from_address: String = row.get("from_address");
    let from_domain: String = row.get("from_domain");
    let sent_at: i64 = row.get("sent_at_unix");
    let unread: i64 = row.get("unread");
    let has_attachments: i64 = row.get("has_attachments");
    let is_outbound: i64 = row.get("is_outbound");
    let folder: String = row.get("folder");
    let in_reply_to: Option<String> = row.get("in_reply_to");
    let references_chain: Option<String> = row.get("references_chain");
    let origin_country: Option<String> = row.get("origin_country");
    let origin_city: Option<String> = row.get("origin_city");
    let auth_dkim: i64 = row.get("auth_dkim");
    let auth_spf: i64 = row.get("auth_spf");
    let auth_dmarc: i64 = row.get("auth_dmarc");
    let is_bulk: i64 = row.get("is_bulk");
    let list_id: Option<String> = row.get("list_id");
    let unsubscribe_url: Option<String> = row.get("unsubscribe_url");

    let provider: Option<(String,)> =
        sqlx::query_as("SELECT provider FROM mail_account WHERE id = ?")
            .bind(&account_id)
            .fetch_optional(&tenant.pool)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    let provider = provider.map(|p| p.0).unwrap_or_default();

    let (body_text, body_html, inline_attachments) = match provider.as_str() {
        "imap" => fetch_imap_body(&tenant.pool, &account_id, &message_uid)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("mail_sync: imap body fetch failed: {e}");
                (body_preview.clone(), String::new(), Vec::new())
            }),
        "gmail" | _ if !provider.is_empty() => {
            fetch_gmail_body(&state, &tenant.pool, &account_id, &message_uid)
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!("mail_sync: gmail body fetch failed: {e}");
                    (body_preview.clone(), String::new(), Vec::new())
                })
        }
        _ => (body_preview.clone(), String::new(), Vec::new()),
    };

    // Prefer stored attachment_meta rows; fall back to inline-parsed set.
    let stored: Vec<(String, String, String, i64, String, Option<String>)> = sqlx::query_as(
        r"SELECT id, filename, content_type, size_bytes, sha256, object_url
          FROM attachment_meta WHERE message_id = ?",
    )
    .bind(&message_id)
    .fetch_all(&tenant.pool)
    .await
    .unwrap_or_default();

    let attachments: Vec<Value> = if !stored.is_empty() {
        stored
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.0,
                    "filename": r.1,
                    "content_type": r.2,
                    "size_bytes": r.3,
                    "sha256": r.4,
                    "object_url": r.5.unwrap_or_default(),
                })
            })
            .collect()
    } else {
        inline_attachments
    };

    Ok(Json(serde_json::json!({
        "id":              message_id,
        "account_id":      account_id,
        "thread_id":       thread_id,
        "subject":         subject,
        "from_address":    from_address,
        "from_domain":     from_domain,
        "folder":          folder,
        "sent_at_ms":      sent_at * 1000,
        "unread":          unread != 0,
        "is_outbound":     is_outbound != 0,
        "has_attachments": has_attachments != 0,
        "headers": {
            "From": from_address,
            "Subject": subject,
            "Date": sent_at,
            "Message-UID": message_uid,
            "In-Reply-To": in_reply_to,
            "References": references_chain,
            "List-ID": list_id,
            "List-Unsubscribe": unsubscribe_url,
            "Origin-Country": origin_country,
            "Origin-City": origin_city,
            "Authentication-DKIM": auth_dkim,
            "Authentication-SPF": auth_spf,
            "Authentication-DMARC": auth_dmarc,
            "Bulk": is_bulk != 0,
        },
        "body_text":       body_text,
        "body_html":       body_html,
        "attachments":     attachments,
    })))
}

async fn fetch_gmail_body(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    message_id: &str,
) -> Result<(String, String, Vec<Value>), String> {
    let token = active_access_token(state, pool, account_id).await?;
    let url =
        format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{message_id}?format=full");
    let resp: Value = state
        .http
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let mut text = String::new();
    let mut html = String::new();
    let mut atts = Vec::new();
    if let Some(payload) = resp.get("payload") {
        walk_gmail_part(payload, &mut text, &mut html, &mut atts);
    }
    Ok((text, html, atts))
}

fn walk_gmail_part(part: &Value, text: &mut String, html: &mut String, atts: &mut Vec<Value>) {
    let mime = part
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let filename = part.get("filename").and_then(Value::as_str).unwrap_or("");
    let body = part.get("body");
    let data = body
        .and_then(|b| b.get("data"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let attachment_id = body
        .and_then(|b| b.get("attachmentId"))
        .and_then(Value::as_str)
        .unwrap_or("");

    if !filename.is_empty() && !attachment_id.is_empty() {
        atts.push(serde_json::json!({
            "id": attachment_id,
            "filename": filename,
            "content_type": mime,
            "size_bytes": body.and_then(|b| b.get("size")).and_then(Value::as_i64).unwrap_or(0),
            "sha256": "",
            "object_url": "",
        }));
    } else if !data.is_empty() {
        if let Ok(bytes) = general_purpose::URL_SAFE.decode(data) {
            if let Ok(s) = String::from_utf8(bytes) {
                if mime == "text/plain" {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&s);
                } else if mime == "text/html" {
                    if !html.is_empty() {
                        html.push('\n');
                    }
                    html.push_str(&s);
                }
            }
        }
    }

    if let Some(parts) = part.get("parts").and_then(Value::as_array) {
        for p in parts {
            walk_gmail_part(p, text, html, atts);
        }
    }
}

async fn fetch_imap_body(
    pool: &sqlx::SqlitePool,
    account_id: &str,
    uid_str: &str,
) -> Result<(String, String, Vec<Value>), String> {
    let bundle: Option<(String,)> =
        sqlx::query_as("SELECT refresh_token FROM mail_account WHERE id = ?")
            .bind(account_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    let bundle = bundle.ok_or_else(|| "unknown account".to_owned())?.0;
    let creds = crate::imap_sync::json_to_creds(&bundle).map_err(|e| e.to_string())?;
    let uid: u32 = uid_str
        .parse()
        .map_err(|e: std::num::ParseIntError| e.to_string())?;

    let mut session = crate::imap_sync::open_session(&creds)
        .await
        .map_err(|e| e.to_string())?;
    let _ = session.select("INBOX").await.map_err(|e| e.to_string())?;

    let mut stream = session
        .uid_fetch(&uid.to_string(), "(BODY.PEEK[TEXT] BODYSTRUCTURE)")
        .await
        .map_err(|e| e.to_string())?;

    let mut text = String::new();
    let mut atts = Vec::new();
    while let Some(msg) = stream.try_next().await.map_err(|e| e.to_string())? {
        if let Some(b) = msg.body() {
            if let Ok(s) = std::str::from_utf8(b) {
                text.push_str(s);
            }
        }
        if let Some(bs) = msg.bodystructure() {
            let dump = format!("{bs:?}");
            // Rough attachment detection: each ContentDisposition attachment
            // entry has a filename literal. This is a best-effort metadata
            // surface — the Flutter client can still treat has_attachments
            // as the authoritative bit.
            for line in dump.split('"') {
                if line.ends_with(".pdf")
                    || line.ends_with(".png")
                    || line.ends_with(".jpg")
                    || line.ends_with(".jpeg")
                    || line.ends_with(".docx")
                    || line.ends_with(".xlsx")
                    || line.ends_with(".zip")
                {
                    atts.push(serde_json::json!({
                        "id": "",
                        "filename": line,
                        "content_type": "",
                        "size_bytes": 0,
                        "sha256": "",
                        "object_url": "",
                    }));
                }
            }
        }
    }
    drop(stream);
    crate::imap_sync::close_session(session).await;

    Ok((text, String::new(), atts))
}

// Helpers consumed by `main.rs` at boot so persistence-backed
// endpoints plumb through cleanly.
pub async fn resume_runners(state: &MailSyncState) {
    let Some(store) = &state.store else { return };
    // Walk every registered tenant in master.tenant and spawn a
    // runner for each. `ensure_runner` is idempotent.
    let rows: Vec<(String,)> =
        match sqlx::query_as("SELECT user_id FROM tenant WHERE deleted_at_unix IS NULL")
            .fetch_all(store.master())
            .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("mail_sync: resume scan failed: {e}");
                return;
            }
        };
    for (user_id,) in rows {
        ensure_runner(state, user_id).await;
    }
}

/// Extract plain email address from a "Display Name <email@domain.com>" string.
/// Returns the raw address or the whole string if no angle brackets found.
fn extract_email_address(from: &str) -> Result<String, String> {
    if let Some(start) = from.find('<') {
        if let Some(end) = from.find('>') {
            if start < end {
                return Ok(from[start + 1..end].trim().to_string());
            }
        }
    }
    // No angle brackets found — assume the whole string is the address
    Ok(from.trim().to_string())
}
