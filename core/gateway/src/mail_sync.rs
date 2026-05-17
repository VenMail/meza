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

use std::{
    collections::{HashMap, HashSet},
    env,
    sync::Arc,
    time::Duration,
};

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

const SYNC_INTERVAL_SECS: u64 = 300; // 5 minutes
const LIST_MAX: usize = 150;
const GMAIL_BASELINE_MIN_MESSAGES: i64 = 50;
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

fn provider_capabilities_json(provider: &str) -> String {
    let caps = match provider.to_ascii_lowercase().as_str() {
        "gmail" => serde_json::json!({
            "read": true,
            "send_reply": true,
            "send_reply_all": true,
            "archive": true,
            "mark_read": true,
            "forward_to_contact": true,
            "snooze": true,
            "unsubscribe": true,
            "calendar": true,
            "tasks": true
        }),
        "imap" => serde_json::json!({
            "read": true,
            "send_reply": false,
            "send_reply_all": false,
            "archive": false,
            "mark_read": false,
            "forward_to_contact": false,
            "snooze": false,
            "unsubscribe": false,
            "calendar": false,
            "tasks": true
        }),
        "venmail" => serde_json::json!({
            "read": true,
            "send_reply": false,
            "send_reply_all": false,
            "archive": false,
            "mark_read": false,
            "forward_to_contact": false,
            "snooze": false,
            "unsubscribe": false,
            "calendar": false,
            "tasks": true
        }),
        other => serde_json::json!({
            "read": false,
            "unsupported_provider": other
        }),
    };
    caps.to_string()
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
             scope, enabled, provider_capabilities_json, created_at_unix, updated_at_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)
          ON CONFLICT(provider, email) DO UPDATE SET
            refresh_token       = excluded.refresh_token,
            access_token        = excluded.access_token,
            access_expires_unix = excluded.access_expires_unix,
            scope               = excluded.scope,
            enabled             = 1,
            last_error          = NULL,
            provider_capabilities_json = excluded.provider_capabilities_json,
            updated_at_unix     = excluded.updated_at_unix",
    )
    .bind(&id)
    .bind(&req.provider)
    .bind(&req.email)
    .bind(&req.refresh_token)
    .bind(&req.access_token)
    .bind(req.access_expires_unix.unwrap_or(0))
    .bind(&req.scope)
    .bind(provider_capabilities_json(&req.provider))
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

// ── POST /v1/mail/accounts/revoke ────────────────────────────────────────────
// Disables server-side sync and removes provider credentials. If account_id is
// omitted, every connected account for the tenant is revoked. Message/cache
// rows for revoked accounts are also purged so a disconnected mailbox does not
// keep being surfaced by server search or briefings.

#[derive(Debug, Deserialize)]
pub struct AccountRevokeRequest {
    pub user_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AccountRevokeResponse {
    pub revoked: usize,
}

pub async fn handle_account_revoke(
    State(state): State<MailSyncState>,
    Json(req): Json<AccountRevokeRequest>,
) -> Result<Json<AccountRevokeResponse>, MailSyncError> {
    let store = state.store.clone().ok_or(MailSyncError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let now = now_unix();

    let account_ids: Vec<String> = if let Some(account_id) = req
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let exists: Option<(String,)> = sqlx::query_as("SELECT id FROM mail_account WHERE id = ?")
            .bind(account_id)
            .fetch_optional(&tenant.pool)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        if exists.is_none() {
            return Err(MailSyncError::UnknownAccount);
        }
        vec![account_id.to_owned()]
    } else {
        sqlx::query_as::<_, (String,)>("SELECT id FROM mail_account WHERE enabled = 1")
            .fetch_all(&tenant.pool)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?
            .into_iter()
            .map(|r| r.0)
            .collect()
    };

    if account_ids.is_empty() {
        return Ok(Json(AccountRevokeResponse { revoked: 0 }));
    }

    let mut tx = tenant
        .pool
        .begin()
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    for account_id in &account_ids {
        sqlx::query(
            r"UPDATE mail_account
                 SET enabled = 0,
                     refresh_token = '',
                     access_token = NULL,
                     access_expires_unix = 0,
                     last_error = 'revoked by user',
                     updated_at_unix = ?
               WHERE id = ?",
        )
        .bind(now)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

        sqlx::query("DELETE FROM message_envelope WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        sqlx::query("DELETE FROM sync_cursor WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        sqlx::query("DELETE FROM outbound_queue WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        sqlx::query("DELETE FROM mail_task WHERE account_id = ?")
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    }
    tx.commit()
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;

    if req.account_id.is_none() {
        let mut runners = state.runners.lock().await;
        if let Some(stop) = runners.remove(&req.user_id) {
            let _ = stop.send(());
        }
    }

    Ok(Json(AccountRevokeResponse {
        revoked: account_ids.len(),
    }))
}

/// Remove all tenant-local mail/sync artifacts for a forget-everything
/// request. This is broader than account revoke: it also clears generated
/// docs, action plans, semantic indexes, and briefing cursors derived from
/// the mailbox so a deleted account cannot resurface old cached context.
pub async fn hard_delete_user_mail_data(
    store: &Store,
    user_id: &str,
) -> Result<u64, MailSyncError> {
    let tenant = store.tenant(user_id).await?;
    let mut tx = tenant
        .pool
        .begin()
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    let mut deleted = 0_u64;

    for table in [
        "proactive_suggestion",
        "mail_memory_map",
        "semantic_embedding",
        "semantic_document",
        "action_plan",
        "planner_run",
        "mail_task",
        "autonomous_action_log",
        "outbound_queue",
        "sync_cursor",
        "mail_account",
        "cached_doc",
        "briefing_visit_cursor",
        "briefed_item",
        "opportunity_user_state",
        "skill_schedule",
        "skill_job",
        "message_envelope",
    ] {
        let sql = format!("DELETE FROM {table}");
        deleted += sqlx::query(&sql)
            .execute(&mut *tx)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?
            .rows_affected();
    }

    tx.commit()
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    Ok(deleted)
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
             scope, enabled, provider_capabilities_json, created_at_unix, updated_at_unix)
          VALUES (?, 'imap', ?, ?, NULL, 0, 'imap', 1, ?, ?, ?)
          ON CONFLICT(provider, email) DO UPDATE SET
            refresh_token   = excluded.refresh_token,
            enabled         = 1,
            last_error      = NULL,
            provider_capabilities_json = excluded.provider_capabilities_json,
            updated_at_unix = excluded.updated_at_unix",
    )
    .bind(&id)
    .bind(&req.email)
    .bind(&bundle)
    .bind(provider_capabilities_json("imap"))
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
    let mut report = sync_once(&state, &store, &req.user_id).await?;
    if report.envelopes_written > 0 {
        if let Err(e) =
            crate::search::index_semantic_for_user(&store, &req.user_id, None, 1_000, false).await
        {
            report.errors.push(format!("semantic_index: {e}"));
        }
    }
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

    // Execute the provider-backed op and cache the outcome under the
    // idempotency key.
    let outcome = execute_op(&state, &tenant.pool, &req).await;
    let (kind, result_json, error_text) = match outcome {
        Ok(result) => ("succeeded", serde_json::to_string(&result).ok(), None),
        Err(e) => {
            // Treat 4xx-ish errors as permanent; everything else
            // transient. Gmail errors that look like auth problems
            // propagate as transient so the client retries after a
            // re-login.
            let msg = e.to_string();
            let lower = msg.to_ascii_lowercase();
            let status = if lower.contains("unsupported op")
                || lower.contains("unsupported provider")
                || lower.contains("missing ")
                || lower.contains("invalid ")
            {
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

    if kind == "succeeded" {
        let result_for_audit = result_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        record_provider_action_audit(&tenant.pool, &req, result_for_audit.as_ref(), now_unix())
            .await?;
    }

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

async fn record_provider_action_audit(
    pool: &sqlx::SqlitePool,
    req: &ApplyRequest,
    result: Option<&Value>,
    now: i64,
) -> Result<(), MailSyncError> {
    let payload = serde_json::from_str::<Value>(&req.payload_json).unwrap_or(Value::Null);
    let audit_payload = audit_payload_for_apply(req, &payload);
    let provider_request_id = result
        .and_then(provider_request_id_from_result)
        .map(str::to_owned);
    let provider_result_json = result
        .map(sanitized_provider_result)
        .unwrap_or_else(|| serde_json::json!({ "ok": true }));
    let mail_id = payload
        .get("message_id")
        .and_then(Value::as_str)
        .or_else(|| payload.get("thread_id").and_then(Value::as_str))
        .map(str::to_owned);
    sqlx::query(
        r"INSERT OR IGNORE INTO autonomous_action_log
            (id, kind, mail_id, payload_json, executed_at_unix, undoable_until_unix,
             trigger_source, citations_json, risk, confidence, provider_request_id,
             provider_result_json, undo_available, feedback_state, model_version)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(format!("provider:{}", req.idempotency_key))
    .bind(format!("provider_{}", req.op))
    .bind(mail_id)
    .bind(audit_payload.to_string())
    .bind(now)
    .bind(now)
    .bind(trigger_source_from_payload(&payload))
    .bind(citations_from_payload(&payload).to_string())
    .bind(
        payload
            .get("risk")
            .and_then(Value::as_str)
            .unwrap_or_else(|| risk_for_provider_op(&req.op)),
    )
    .bind(
        payload
            .get("confidence")
            .and_then(Value::as_f64)
            .unwrap_or(1.0_f64),
    )
    .bind(provider_request_id)
    .bind(provider_result_json.to_string())
    .bind(0_i64)
    .bind("unreviewed")
    .bind(payload.get("model_version").and_then(Value::as_str))
    .execute(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    Ok(())
}

fn audit_payload_for_apply(req: &ApplyRequest, payload: &Value) -> Value {
    let recipients = payload
        .get("recipients")
        .and_then(Value::as_array)
        .map(|items| items.len())
        .unwrap_or(0);
    serde_json::json!({
        "op": req.op,
        "account_id": req.account_id,
        "idempotency_key": req.idempotency_key,
        "action_plan_id": payload.get("action_plan_id").and_then(Value::as_str),
        "planner_run_id": payload.get("planner_run_id").and_then(Value::as_str),
        "model_version": payload.get("model_version").and_then(Value::as_str),
        "message_id": payload.get("message_id").and_then(Value::as_str),
        "thread_id": payload.get("thread_id").and_then(Value::as_str),
        "task_id": payload.get("task_id").and_then(Value::as_str),
        "task_type": payload.get("task_type").and_then(Value::as_str),
        "recipients_count": recipients,
        "has_body": payload.get("body").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()),
        "has_note": payload.get("note").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()),
        "has_calendar_payload": payload.get("calendar_payload").is_some(),
    })
}

fn citations_from_payload(payload: &Value) -> Value {
    payload
        .get("citations")
        .and_then(Value::as_array)
        .map(|items| {
            Value::Array(
                items
                    .iter()
                    .filter_map(|item| {
                        item.as_str()
                            .map(|s| Value::String(s.to_owned()))
                            .or_else(|| {
                                item.get("message_id")
                                    .and_then(Value::as_str)
                                    .map(|s| serde_json::json!({ "message_id": s }))
                            })
                    })
                    .collect(),
            )
        })
        .unwrap_or_else(|| serde_json::json!([]))
}

fn trigger_source_from_payload(payload: &Value) -> &'static str {
    if payload
        .get("action_plan_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        "action_plan"
    } else {
        "client_apply"
    }
}

fn risk_for_provider_op(op: &str) -> &'static str {
    match op {
        "send_reply" | "send_reply_all" | "forward_to_contact" | "propose_time"
        | "accept_meeting" | "schedule_meeting" | "decline_meeting" => "high",
        "unsubscribe" => "medium",
        "archive" | "mark_read" | "snooze" | "convert_to_task" => "low",
        _ => "unknown",
    }
}

fn provider_request_id_from_result(result: &Value) -> Option<&str> {
    result
        .get("message_id")
        .and_then(Value::as_str)
        .or_else(|| {
            result
                .pointer("/proposal_reply/message_id")
                .and_then(Value::as_str)
        })
        .or_else(|| result.pointer("/reply/message_id").and_then(Value::as_str))
        .or_else(|| result.pointer("/calendar/event_id").and_then(Value::as_str))
}

fn sanitized_provider_result(result: &Value) -> Value {
    match result {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                if matches!(key.as_str(), "body" | "raw" | "note" | "html" | "text") {
                    out.insert(key.to_owned(), Value::String("[redacted]".to_owned()));
                    continue;
                }
                out.insert(key.to_owned(), sanitized_provider_result(value));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sanitized_provider_result).collect()),
        other => other.clone(),
    }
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
            // Toggle Gmail first, then reflect provider-confirmed state.
            // Upstream Gmail call — toggle UNREAD label.
            if let Some(account_id) = req.account_id.as_deref() {
                ensure_gmail_account(pool, account_id, "mark_read").await?;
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
            sqlx::query("UPDATE message_envelope SET unread = ?, updated_at_unix = ? WHERE id = ?")
                .bind(i64::from(!read))
                .bind(now_unix())
                .bind(message_id)
                .execute(pool)
                .await?;
            Ok(serde_json::json!({"ok": true}))
        }
        "archive" => {
            let thread_id = payload
                .get("thread_id")
                .and_then(Value::as_str)
                .ok_or("archive: missing thread_id")?;
            if let Some(account_id) = req.account_id.as_deref() {
                ensure_gmail_account(pool, account_id, "archive").await?;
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
        "send_reply" | "send_reply_all" => {
            let thread_id = payload
                .get("thread_id")
                .and_then(Value::as_str)
                .ok_or("reply: missing thread_id")?;
            let body = payload
                .get("body")
                .and_then(Value::as_str)
                .ok_or("reply: missing body")?;
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("reply: missing account_id")?;
            send_gmail_thread_reply(
                state,
                pool,
                account_id,
                thread_id,
                body,
                req.op == "send_reply_all",
            )
            .await
        }
        "propose_time" => {
            let thread_id = payload
                .get("thread_id")
                .and_then(Value::as_str)
                .ok_or("propose_time: missing thread_id")?;
            let body = payload
                .get("body")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or("propose_time: missing body")?;
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("propose_time: missing account_id")?;
            let reply =
                send_gmail_thread_reply(state, pool, account_id, thread_id, body, false).await?;
            Ok(serde_json::json!({
                "ok": true,
                "proposal_reply": reply,
            }))
        }
        "accept_meeting" => {
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("accept_meeting: missing account_id")?;
            let calendar_payload = meeting_calendar_payload(&payload)?;
            let mut calendar_result = None;
            if let Some(calendar_payload) = calendar_payload.as_ref() {
                calendar_result = Some(
                    insert_calendar_event_from_payload(
                        state,
                        pool,
                        account_id,
                        payload.get("message_id").and_then(Value::as_str),
                        calendar_payload,
                    )
                    .await?,
                );
            }
            let reply_result = match (
                payload.get("thread_id").and_then(Value::as_str),
                payload
                    .get("body")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty()),
            ) {
                (Some(thread_id), Some(body)) => Some(
                    send_gmail_thread_reply(state, pool, account_id, thread_id, body, false)
                        .await?,
                ),
                _ => None,
            };
            if calendar_result.is_none() && reply_result.is_none() {
                return Err("accept_meeting: missing calendar_payload or reply body".into());
            }
            Ok(serde_json::json!({
                "ok": true,
                "calendar": calendar_result,
                "reply": reply_result,
            }))
        }
        "schedule_meeting" => {
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("schedule_meeting: missing account_id")?;
            let calendar_payload = meeting_calendar_payload(&payload)?
                .ok_or("schedule_meeting: missing calendar_payload")?;
            let calendar_result = insert_calendar_event_from_payload(
                state,
                pool,
                account_id,
                payload.get("message_id").and_then(Value::as_str),
                &calendar_payload,
            )
            .await?;
            let reply_result = match (
                payload.get("thread_id").and_then(Value::as_str),
                payload
                    .get("body")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty()),
            ) {
                (Some(thread_id), Some(body)) => Some(
                    send_gmail_thread_reply(state, pool, account_id, thread_id, body, false)
                        .await?,
                ),
                _ => None,
            };
            Ok(serde_json::json!({
                "ok": true,
                "calendar": calendar_result,
                "reply": reply_result,
            }))
        }
        "decline_meeting" => {
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("decline_meeting: missing account_id")?;
            let calendar_result = match payload
                .get("calendar_event_id")
                .or_else(|| payload.get("event_id"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                Some(event_id) => Some(
                    respond_to_calendar_event(state, pool, account_id, event_id, "declined")
                        .await?,
                ),
                None => None,
            };
            let reply_result = match (
                payload.get("thread_id").and_then(Value::as_str),
                payload
                    .get("body")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty()),
            ) {
                (Some(thread_id), Some(body)) => Some(
                    send_gmail_thread_reply(state, pool, account_id, thread_id, body, false)
                        .await?,
                ),
                _ => None,
            };
            if calendar_result.is_none() && reply_result.is_none() {
                return Err("decline_meeting: missing calendar_event_id or reply body".into());
            }
            Ok(serde_json::json!({
                "ok": true,
                "calendar": calendar_result,
                "reply": reply_result,
            }))
        }
        "forward_to_contact" => {
            let message_id = payload
                .get("message_id")
                .and_then(Value::as_str)
                .ok_or("forward: missing message_id")?;
            let recipients = payload_recipients(&payload, "to")
                .ok_or_else(|| "forward: missing to".to_owned())?;
            let note = payload.get("body").and_then(Value::as_str).unwrap_or("");
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("forward: missing account_id")?;
            forward_gmail_message(state, pool, account_id, message_id, recipients, note).await
        }
        "convert_to_task" => {
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("task: missing account_id")?;
            create_mail_task(pool, account_id, &payload).await
        }
        "snooze" => {
            let thread_id = payload
                .get("thread_id")
                .and_then(Value::as_str)
                .ok_or("snooze: missing thread_id")?;
            let account_id = req
                .account_id
                .as_deref()
                .ok_or("snooze: missing account_id")?;
            ensure_gmail_account(pool, account_id, "snooze").await?;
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

            let task_payload = snooze_task_payload(&payload);
            let task = create_mail_task(pool, account_id, &task_payload).await?;
            Ok(serde_json::json!({
                "ok": true,
                "archived": true,
                "reminder": task,
            }))
        }
        "unsubscribe" => {
            let message_id = payload
                .get("message_id")
                .and_then(Value::as_str)
                .ok_or("unsubscribe: missing message_id")?;
            let row: Option<(Option<String>,)> =
                sqlx::query_as("SELECT unsubscribe_url FROM message_envelope WHERE id = ?")
                    .bind(message_id)
                    .fetch_optional(pool)
                    .await?;
            let url = row
                .and_then(|r| r.0)
                .filter(|u| !u.trim().is_empty())
                .ok_or("unsubscribe: missing unsubscribe_url")?;

            if url.to_ascii_lowercase().starts_with("mailto:") {
                let account_id = req
                    .account_id
                    .as_deref()
                    .ok_or("unsubscribe: missing account_id")?;
                ensure_gmail_account(pool, account_id, "unsubscribe").await?;
                let token = active_access_token(state, pool, account_id).await?;
                let account_email = account_email(pool, account_id).await?;
                let target = parse_mailto_unsubscribe(&url)
                    .ok_or("unsubscribe: invalid mailto unsubscribe_url")?;
                send_mailto_unsubscribe(state, &token, &account_email, &target).await?;
                Ok(serde_json::json!({
                    "ok": true,
                    "method": "mailto",
                    "to": target.to,
                }))
            } else {
                post_http_unsubscribe(state, &url).await?;
                Ok(serde_json::json!({
                    "ok": true,
                    "method": "http",
                }))
            }
        }
        other => Err(format!("unsupported op: {other}").into()),
    }
}

// ── Sync loop + Gmail API plumbing ──────────────────────────────────────────

#[derive(Debug, Clone)]
struct GmailReplyDraft {
    to: Vec<String>,
    cc: Vec<String>,
    subject: String,
    body: String,
    in_reply_to: Option<String>,
    references: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GmailForwardAttachment {
    filename: String,
    content_type: String,
    data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MailtoUnsubscribe {
    to: String,
    subject: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
struct MeetingCalendarPayload {
    summary: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    location: Option<String>,
    start_unix: i64,
    end_unix: i64,
    #[serde(default)]
    organizer_email: Option<String>,
    #[serde(default)]
    attendees: Vec<String>,
    #[serde(default)]
    source_ical_uid: Option<String>,
    #[serde(default)]
    add_meet: bool,
}

impl GmailReplyDraft {
    fn to_rfc5322(&self) -> String {
        let mut raw = String::new();
        raw.push_str(&format!("To: {}\r\n", self.to.join(", ")));
        if !self.cc.is_empty() {
            raw.push_str(&format!("Cc: {}\r\n", self.cc.join(", ")));
        }
        raw.push_str(&format!("Subject: {}\r\n", sanitize_header(&self.subject)));
        if let Some(id) = &self.in_reply_to {
            raw.push_str(&format!("In-Reply-To: {}\r\n", sanitize_header(id)));
        }
        if let Some(references) = &self.references {
            raw.push_str(&format!("References: {}\r\n", sanitize_header(references)));
        }
        raw.push_str("MIME-Version: 1.0\r\n");
        raw.push_str("Content-Type: text/plain; charset=UTF-8\r\n\r\n");
        raw.push_str(&self.body);
        raw
    }
}

async fn forward_gmail_message(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    envelope_id: &str,
    recipients: Vec<String>,
    note: &str,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    ensure_gmail_account(pool, account_id, "forward").await?;
    let account_email = account_email(pool, account_id).await?;
    let token = active_access_token(state, pool, account_id).await?;
    let row: Option<(String, String, String, String, i64)> = sqlx::query_as(
        r"SELECT message_uid, subject, from_address, body_preview, sent_at_unix
          FROM message_envelope
          WHERE id = ? AND account_id = ?",
    )
    .bind(envelope_id)
    .bind(account_id)
    .fetch_optional(pool)
    .await?;
    let (message_uid, subject, from_address, body_preview, sent_at_unix) =
        row.ok_or("forward: unknown message")?;

    let original = fetch_gmail_message_value(state, &token, &message_uid).await?;
    let mut text = String::new();
    let mut html = String::new();
    let mut inline_attachments = Vec::new();
    if let Some(payload) = original.get("payload") {
        walk_gmail_part(payload, &mut text, &mut html, &mut inline_attachments);
    }
    let body_text = if !text.trim().is_empty() {
        text.trim().to_owned()
    } else if !html.trim().is_empty() {
        html_to_forward_text(&html)
    } else {
        body_preview
    };
    let attachments =
        fetch_gmail_forward_attachments(state, &token, &message_uid, &original).await?;
    let raw_message = build_forward_rfc5322(
        &account_email,
        &recipients,
        &subject,
        note,
        &from_address,
        sent_at_unix,
        &body_text,
        &attachments,
    );
    let encoded = general_purpose::URL_SAFE_NO_PAD.encode(raw_message);
    let resp: Value = state
        .http
        .post("https://gmail.googleapis.com/gmail/v1/users/me/messages/send")
        .bearer_auth(&token)
        .json(&serde_json::json!({ "raw": encoded }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(|e| format!("forward send parse: {e}"))?;

    Ok(serde_json::json!({
        "ok": true,
        "message_id": resp.get("id").and_then(Value::as_str),
        "to": recipients,
        "attachments_forwarded": attachments.len(),
    }))
}

async fn send_gmail_thread_reply(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    thread_id: &str,
    body: &str,
    reply_all: bool,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    ensure_gmail_account(pool, account_id, "reply").await?;
    let token = active_access_token(state, pool, account_id).await?;
    let account_email = account_email(pool, account_id).await?;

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

    let draft = build_gmail_reply(&thread, &account_email, body, reply_all)?;
    let raw_message = draft.to_rfc5322();
    let encoded = general_purpose::URL_SAFE_NO_PAD.encode(&raw_message);

    let resp: Value = state
        .http
        .post("https://gmail.googleapis.com/gmail/v1/users/me/messages/send")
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
        "message_id": resp.get("id").and_then(Value::as_str),
        "to": draft.to,
        "cc": draft.cc,
        "threaded": draft.in_reply_to.is_some(),
    }))
}

async fn fetch_gmail_message_value(
    state: &MailSyncState,
    token: &str,
    message_id: &str,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    let url =
        format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{message_id}?format=full");
    let value = state
        .http
        .get(&url)
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(|e| format!("gmail message parse: {e}"))?;
    Ok(value)
}

async fn fetch_gmail_forward_attachments(
    state: &MailSyncState,
    token: &str,
    message_id: &str,
    message: &Value,
) -> Result<Vec<GmailForwardAttachment>, Box<dyn std::error::Error + Send + Sync>> {
    let mut refs = Vec::new();
    if let Some(payload) = message.get("payload") {
        collect_gmail_attachment_refs(payload, &mut refs);
    }

    let mut attachments = Vec::new();
    for reference in refs {
        let data = if let Some(data) = reference.inline_data {
            general_purpose::URL_SAFE
                .decode(data)
                .or_else(|_| general_purpose::URL_SAFE_NO_PAD.decode(data))?
        } else if let Some(attachment_id) = reference.attachment_id {
            let url = format!(
                "https://gmail.googleapis.com/gmail/v1/users/me/messages/{message_id}/attachments/{attachment_id}"
            );
            let value: Value = state
                .http
                .get(url)
                .bearer_auth(token)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await
                .map_err(|e| format!("attachment parse: {e}"))?;
            let raw = value
                .get("data")
                .and_then(Value::as_str)
                .ok_or("forward: attachment missing data")?;
            general_purpose::URL_SAFE
                .decode(raw)
                .or_else(|_| general_purpose::URL_SAFE_NO_PAD.decode(raw))?
        } else {
            Vec::new()
        };
        if data.is_empty() {
            continue;
        }
        attachments.push(GmailForwardAttachment {
            filename: reference.filename,
            content_type: reference.content_type,
            data,
        });
    }
    Ok(attachments)
}

#[derive(Debug)]
struct GmailAttachmentRef<'a> {
    filename: String,
    content_type: String,
    attachment_id: Option<&'a str>,
    inline_data: Option<&'a str>,
}

fn collect_gmail_attachment_refs<'a>(part: &'a Value, out: &mut Vec<GmailAttachmentRef<'a>>) {
    let filename = part.get("filename").and_then(Value::as_str).unwrap_or("");
    let mime = part
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or("application/octet-stream");
    let body = part.get("body");
    let attachment_id = body
        .and_then(|b| b.get("attachmentId"))
        .and_then(Value::as_str);
    let inline_data = body.and_then(|b| b.get("data")).and_then(Value::as_str);

    if !filename.trim().is_empty() && (attachment_id.is_some() || inline_data.is_some()) {
        out.push(GmailAttachmentRef {
            filename: sanitize_filename(filename),
            content_type: sanitize_header(mime),
            attachment_id,
            inline_data,
        });
    }

    if let Some(parts) = part.get("parts").and_then(Value::as_array) {
        for child in parts {
            collect_gmail_attachment_refs(child, out);
        }
    }
}

fn build_forward_rfc5322(
    account_email: &str,
    recipients: &[String],
    original_subject: &str,
    note: &str,
    original_from: &str,
    original_sent_at_unix: i64,
    original_body: &str,
    attachments: &[GmailForwardAttachment],
) -> String {
    let boundary = forward_boundary(original_subject, original_sent_at_unix);
    let subject = forward_subject(original_subject);
    let mut raw = String::new();
    raw.push_str(&format!("To: {}\r\n", recipients.join(", ")));
    raw.push_str(&format!("From: {}\r\n", sanitize_address(account_email)));
    raw.push_str(&format!("Subject: {}\r\n", subject));
    raw.push_str("MIME-Version: 1.0\r\n");
    raw.push_str(&format!(
        "Content-Type: multipart/mixed; boundary=\"{}\"\r\n\r\n",
        boundary
    ));
    raw.push_str(&format!("--{}\r\n", boundary));
    raw.push_str("Content-Type: text/plain; charset=UTF-8\r\n\r\n");
    raw.push_str(&forward_text_body(
        note,
        original_from,
        original_sent_at_unix,
        original_subject,
        original_body,
    ));
    raw.push_str("\r\n");

    for attachment in attachments {
        raw.push_str(&format!("--{}\r\n", boundary));
        raw.push_str(&format!(
            "Content-Type: {}; name=\"{}\"\r\n",
            sanitize_header(&attachment.content_type),
            sanitize_filename(&attachment.filename)
        ));
        raw.push_str("Content-Transfer-Encoding: base64\r\n");
        raw.push_str(&format!(
            "Content-Disposition: attachment; filename=\"{}\"\r\n\r\n",
            sanitize_filename(&attachment.filename)
        ));
        raw.push_str(&wrap_base64(
            &general_purpose::STANDARD.encode(&attachment.data),
        ));
        raw.push_str("\r\n");
    }

    raw.push_str(&format!("--{}--\r\n", boundary));
    raw
}

fn forward_text_body(
    note: &str,
    original_from: &str,
    original_sent_at_unix: i64,
    original_subject: &str,
    original_body: &str,
) -> String {
    let mut out = String::new();
    let note = note.trim();
    if !note.is_empty() {
        out.push_str(note);
        out.push_str("\r\n\r\n");
    }
    out.push_str("---------- Forwarded message ---------\r\n");
    out.push_str(&format!("From: {}\r\n", sanitize_header(original_from)));
    if original_sent_at_unix > 0 {
        out.push_str(&format!(
            "Date: {}\r\n",
            crate::calendar::unix_to_rfc3339_z(original_sent_at_unix)
        ));
    }
    out.push_str(&format!(
        "Subject: {}\r\n\r\n",
        sanitize_header(original_subject)
    ));
    out.push_str(original_body.trim());
    out
}

fn forward_subject(subject: &str) -> String {
    let clean = sanitize_header(subject);
    if clean.to_ascii_lowercase().starts_with("fwd:")
        || clean.to_ascii_lowercase().starts_with("fw:")
    {
        clean
    } else {
        format!("Fwd: {clean}")
    }
}

fn forward_boundary(subject: &str, sent_at_unix: i64) -> String {
    let digest = blake3::hash(format!("{subject}:{sent_at_unix}").as_bytes());
    let hex = digest.to_hex();
    format!("mezaam-forward-{}", &hex.as_str()[..24])
}

fn wrap_base64(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + input.len() / 76 * 2);
    for chunk in input.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push_str("\r\n");
    }
    out
}

fn html_to_forward_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn sanitize_filename(value: &str) -> String {
    let clean = sanitize_header(value)
        .chars()
        .map(|c| match c {
            '"' | '\\' | '/' | ':' | '*' | '?' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect::<String>();
    if clean.trim().is_empty() {
        "attachment".to_owned()
    } else {
        clean
    }
}

async fn create_mail_task(
    pool: &sqlx::SqlitePool,
    account_id: &str,
    payload: &Value,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    let message_id = payload
        .get("message_id")
        .and_then(Value::as_str)
        .ok_or("task: missing message_id")?;
    let task_type = payload
        .get("task_type")
        .and_then(Value::as_str)
        .unwrap_or("reminder");
    if !matches!(task_type, "reminder" | "follow_up") {
        return Err(format!("task: unsupported task_type {task_type}").into());
    }
    let due_at_unix = payload
        .get("due_at_unix")
        .and_then(Value::as_i64)
        .ok_or("task: missing due_at_unix")?;
    if due_at_unix <= 0 {
        return Err("task: invalid due_at_unix".into());
    }

    let row: Option<(String, String, String)> = sqlx::query_as(
        r"SELECT thread_id, subject, from_address
          FROM message_envelope
          WHERE id = ? AND account_id = ?",
    )
    .bind(message_id)
    .bind(account_id)
    .fetch_optional(pool)
    .await?;
    let (thread_id, source_subject, source_from) = row.ok_or("task: unknown message")?;
    let title = payload
        .get("title")
        .and_then(Value::as_str)
        .map(sanitize_header)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_task_title(task_type, &source_subject, &source_from));
    let note = payload
        .get("note")
        .and_then(Value::as_str)
        .map(sanitize_header)
        .unwrap_or_default();
    let task_id = payload
        .get("task_id")
        .and_then(Value::as_str)
        .map(sanitize_header)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let now = now_unix();

    sqlx::query(
        r"INSERT INTO mail_task
            (id, account_id, message_id, thread_id, task_type, title, note,
             source_subject, source_from, due_at_unix, status, created_at_unix, updated_at_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'open', ?, ?)
          ON CONFLICT(id) DO UPDATE SET
            task_type = excluded.task_type,
            title = excluded.title,
            note = excluded.note,
            due_at_unix = excluded.due_at_unix,
            status = 'open',
            updated_at_unix = excluded.updated_at_unix",
    )
    .bind(&task_id)
    .bind(account_id)
    .bind(message_id)
    .bind(&thread_id)
    .bind(task_type)
    .bind(&title)
    .bind(&note)
    .bind(&source_subject)
    .bind(&source_from)
    .bind(due_at_unix)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;

    Ok(serde_json::json!({
        "ok": true,
        "task_id": task_id,
        "task_type": task_type,
        "title": title,
        "due_at_unix": due_at_unix,
        "message_id": message_id,
        "thread_id": thread_id,
    }))
}

fn default_task_title(task_type: &str, subject: &str, from: &str) -> String {
    let clean_subject = sanitize_header(subject);
    let clean_from = sanitize_header(from);
    match task_type {
        "follow_up" => format!("Follow up with {clean_from}: {clean_subject}"),
        _ => format!("Reminder: {clean_subject}"),
    }
}

fn snooze_task_payload(payload: &Value) -> Value {
    let mut map = payload.as_object().cloned().unwrap_or_default();
    map.insert("task_type".to_owned(), Value::String("reminder".to_owned()));
    if !map.contains_key("title") {
        let subject = payload
            .get("subject")
            .and_then(Value::as_str)
            .unwrap_or("email");
        map.insert(
            "title".to_owned(),
            Value::String(format!("Snoozed: {}", sanitize_header(subject))),
        );
    }
    Value::Object(map)
}

fn meeting_calendar_payload(payload: &Value) -> Result<Option<MeetingCalendarPayload>, String> {
    let Some(raw) = payload.get("calendar_payload") else {
        return Ok(None);
    };
    serde_json::from_value::<MeetingCalendarPayload>(raw.clone())
        .map(Some)
        .map_err(|e| format!("accept_meeting: invalid calendar_payload: {e}"))
}

async fn insert_calendar_event_from_payload(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    message_id: Option<&str>,
    payload: &MeetingCalendarPayload,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    if payload.summary.trim().is_empty() {
        return Err("accept_meeting: invalid empty calendar summary".into());
    }
    if payload.start_unix >= payload.end_unix {
        return Err("accept_meeting: invalid calendar time range".into());
    }
    ensure_gmail_account(pool, account_id, "accept_meeting").await?;
    let token = active_access_token(state, pool, account_id).await?;
    let ical_uid = payload
        .source_ical_uid
        .as_deref()
        .map(sanitize_header)
        .filter(|uid| !uid.is_empty())
        .unwrap_or_else(|| {
            crate::calendar::stable_icaluid(account_id, message_id, payload.start_unix)
        });
    let body = build_calendar_event_body(payload, &ical_uid);

    let url = if payload.add_meet {
        "https://www.googleapis.com/calendar/v3/calendars/primary/events?conferenceDataVersion=1"
    } else {
        "https://www.googleapis.com/calendar/v3/calendars/primary/events"
    };

    let resp = state
        .http
        .post(url)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await?;
    let status = resp.status();
    let value: Value = resp
        .json()
        .await
        .map_err(|e| format!("calendar insert parse: {e}"))?;

    if !status.is_success() {
        if status.as_u16() == 409 {
            return Ok(serde_json::json!({
                "ok": true,
                "event_id": ical_uid,
                "idempotent_replay": true,
            }));
        }
        let err = value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("calendar API error");
        return Err(format!("calendar insert: {err}").into());
    }

    Ok(serde_json::json!({
        "ok": true,
        "event_id": value.get("id").and_then(Value::as_str).unwrap_or(&ical_uid),
        "html_link": value.get("htmlLink").and_then(Value::as_str),
        "idempotent_replay": false,
    }))
}

fn build_calendar_event_body(payload: &MeetingCalendarPayload, ical_uid: &str) -> Value {
    let mut event = serde_json::json!({
        "iCalUID": ical_uid,
        "summary": sanitize_header(&payload.summary),
        "start": {
            "dateTime": crate::calendar::unix_to_rfc3339_z(payload.start_unix),
            "timeZone": "UTC",
        },
        "end": {
            "dateTime": crate::calendar::unix_to_rfc3339_z(payload.end_unix),
            "timeZone": "UTC",
        },
    });
    if let Some(description) = payload
        .description
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        event["description"] = serde_json::json!(description);
    }
    if let Some(location) = payload.location.as_deref().filter(|s| !s.trim().is_empty()) {
        event["location"] = serde_json::json!(location);
    }
    let attendees = calendar_attendees(payload);
    if !attendees.is_empty() {
        event["attendees"] = Value::Array(attendees);
    }
    if payload.add_meet {
        event["conferenceData"] = serde_json::json!({
            "createRequest": {
                "requestId": ical_uid,
                "conferenceSolutionKey": { "type": "hangoutsMeet" }
            }
        });
    }
    event
}

async fn respond_to_calendar_event(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    event_id: &str,
    response: &str,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    if !matches!(response, "accepted" | "declined" | "tentative") {
        return Err("calendar response: invalid response".into());
    }
    ensure_gmail_account(pool, account_id, "respond_meeting").await?;
    let token = active_access_token(state, pool, account_id).await?;
    let self_email = account_email(pool, account_id).await?.to_ascii_lowercase();
    let url = format!(
        "https://www.googleapis.com/calendar/v3/calendars/primary/events/{}",
        event_id
    );
    let event: Value = state
        .http
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut attendees: Vec<Value> = event
        .get("attendees")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut updated = false;
    for attendee in &mut attendees {
        let is_self = attendee
            .get("email")
            .and_then(Value::as_str)
            .map(|email| email.eq_ignore_ascii_case(&self_email))
            .unwrap_or(false);
        if is_self {
            attendee["responseStatus"] = serde_json::json!(response);
            updated = true;
            break;
        }
    }
    if !updated {
        attendees.push(serde_json::json!({
            "email": self_email,
            "responseStatus": response,
        }));
    }
    state
        .http
        .patch(&url)
        .bearer_auth(&token)
        .json(&serde_json::json!({ "attendees": attendees }))
        .send()
        .await?
        .error_for_status()?;
    Ok(serde_json::json!({
        "ok": true,
        "event_id": event_id,
        "response": response,
    }))
}

fn calendar_attendees(payload: &MeetingCalendarPayload) -> Vec<Value> {
    let mut seen = HashSet::new();
    payload
        .attendees
        .iter()
        .chain(payload.organizer_email.iter())
        .filter_map(|raw| {
            let address = extract_email_address(raw).ok()?;
            let address = sanitize_address(&address).to_ascii_lowercase();
            if !address.contains('@') || !seen.insert(address.clone()) {
                return None;
            }
            Some(serde_json::json!({ "email": address }))
        })
        .collect()
}

fn payload_recipients(payload: &Value, field: &str) -> Option<Vec<String>> {
    let values = match payload.get(field)? {
        Value::String(raw) => extract_addresses(raw),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .flat_map(extract_addresses)
            .collect(),
        _ => Vec::new(),
    };
    let recipients = dedupe_recipients(values, &[]);
    if recipients.is_empty() {
        None
    } else {
        Some(recipients)
    }
}

async fn post_http_unsubscribe(
    state: &MailSyncState,
    raw_url: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let url = reqwest::Url::parse(raw_url)?;
    if !matches!(url.scheme(), "https" | "http") {
        return Err("unsubscribe: unsupported URL scheme".into());
    }
    if is_blocked_unsubscribe_host(url.host_str().unwrap_or_default()) {
        return Err("unsubscribe: blocked private unsubscribe host".into());
    }

    let post = state
        .http
        .post(url.clone())
        .form(&[("List-Unsubscribe", "One-Click")])
        .send()
        .await?;
    if post.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED {
        state.http.get(url).send().await?.error_for_status()?;
    } else {
        post.error_for_status()?;
    }
    Ok(())
}

async fn send_mailto_unsubscribe(
    state: &MailSyncState,
    token: &str,
    account_email: &str,
    target: &MailtoUnsubscribe,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let raw = format!(
        "To: {}\r\nFrom: {}\r\nSubject: {}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nunsubscribe\r\n",
        sanitize_address(&target.to),
        sanitize_address(account_email),
        sanitize_header(&target.subject),
    );
    let encoded = general_purpose::URL_SAFE_NO_PAD.encode(raw);
    state
        .http
        .post("https://gmail.googleapis.com/gmail/v1/users/me/messages/send")
        .bearer_auth(token)
        .json(&serde_json::json!({ "raw": encoded }))
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

fn parse_mailto_unsubscribe(raw: &str) -> Option<MailtoUnsubscribe> {
    let rest = raw
        .strip_prefix("mailto:")
        .or_else(|| raw.strip_prefix("MAILTO:"))?;
    let (addr_part, query) = rest.split_once('?').unwrap_or((rest, ""));
    let to = percent_decode(addr_part.split(',').next()?.trim());
    if to.is_empty() || !to.contains('@') {
        return None;
    }
    let mut subject = "unsubscribe".to_owned();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key.eq_ignore_ascii_case("subject") {
            let decoded = percent_decode(value.trim());
            if !decoded.is_empty() {
                subject = decoded;
            }
        }
    }
    Some(MailtoUnsubscribe { to, subject })
}

fn percent_decode(raw: &str) -> String {
    let mut bytes = Vec::with_capacity(raw.len());
    let raw = raw.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex) = std::str::from_utf8(&raw[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    bytes.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        bytes.push(if raw[i] == b'+' { b' ' } else { raw[i] });
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn is_blocked_unsubscribe_host(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if h == "localhost" || h == "0.0.0.0" || h == "::1" {
        return true;
    }
    h.starts_with("127.")
        || h.starts_with("10.")
        || h.starts_with("192.168.")
        || (h.starts_with("172.")
            && h.split('.')
                .nth(1)
                .and_then(|octet| octet.parse::<u8>().ok())
                .is_some_and(|octet| (16..=31).contains(&octet)))
}

fn build_gmail_reply(
    thread: &Value,
    account_email: &str,
    body: &str,
    reply_all: bool,
) -> Result<GmailReplyDraft, String> {
    let messages = thread
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "reply: thread has no messages".to_owned())?;
    let target = choose_reply_target(messages, account_email)
        .ok_or_else(|| "reply: empty thread".to_owned())?;
    let headers = message_headers(target).ok_or_else(|| "reply: missing headers".to_owned())?;

    let from = header_value(headers, "From").ok_or_else(|| "reply: missing From".to_owned())?;
    let subject = header_value(headers, "Subject").unwrap_or("(no subject)");
    let message_id = header_value(headers, "Message-ID")
        .or_else(|| header_value(headers, "Message-Id"))
        .map(sanitize_header);
    let existing_refs = header_value(headers, "References").map(sanitize_header);

    let mut to = if reply_all {
        let mut recipients = Vec::new();
        recipients.extend(extract_addresses(from));
        recipients.extend(
            header_value(headers, "To")
                .map(extract_addresses)
                .unwrap_or_default(),
        );
        dedupe_recipients(recipients, &[account_email])
    } else {
        dedupe_recipients(extract_addresses(from), &[account_email])
    };
    if to.is_empty() {
        to = dedupe_recipients(extract_addresses(from), &[]);
    }
    if to.is_empty() {
        return Err("reply: no recipient".into());
    }

    let cc = if reply_all {
        dedupe_recipients(
            header_value(headers, "Cc")
                .map(extract_addresses)
                .unwrap_or_default(),
            &[account_email],
        )
        .into_iter()
        .filter(|addr| !to.iter().any(|t| t.eq_ignore_ascii_case(addr)))
        .collect()
    } else {
        Vec::new()
    };

    let references = match (&existing_refs, &message_id) {
        (Some(existing), Some(id)) if !existing.contains(id) => Some(format!("{existing} {id}")),
        (Some(existing), _) => Some(existing.clone()),
        (None, Some(id)) => Some(id.clone()),
        (None, None) => None,
    };

    Ok(GmailReplyDraft {
        to,
        cc,
        subject: reply_subject(subject),
        body: body.to_owned(),
        in_reply_to: message_id,
        references,
    })
}

fn choose_reply_target<'a>(messages: &'a [Value], account_email: &str) -> Option<&'a Value> {
    messages
        .iter()
        .rev()
        .find(|m| {
            message_headers(m)
                .and_then(|headers| header_value(headers, "From"))
                .map(|from| {
                    !extract_addresses(from)
                        .iter()
                        .any(|addr| addr.eq_ignore_ascii_case(account_email))
                })
                .unwrap_or(false)
        })
        .or_else(|| messages.last())
}

fn message_headers(message: &Value) -> Option<&Vec<Value>> {
    message
        .get("payload")
        .and_then(|p| p.get("headers"))
        .and_then(Value::as_array)
}

fn header_value<'a>(headers: &'a [Value], name: &str) -> Option<&'a str> {
    headers.iter().find_map(|h| {
        let n = h.get("name").and_then(Value::as_str)?;
        if n.eq_ignore_ascii_case(name) {
            h.get("value").and_then(Value::as_str)
        } else {
            None
        }
    })
}

fn extract_addresses(header: &str) -> Vec<String> {
    header
        .split(',')
        .filter_map(|part| {
            let addr = extract_email_address(part).ok()?;
            let addr = sanitize_address(&addr);
            if addr.contains('@') {
                Some(addr.to_ascii_lowercase())
            } else {
                None
            }
        })
        .collect()
}

fn dedupe_recipients(addrs: Vec<String>, exclude: &[&str]) -> Vec<String> {
    let excluded: HashSet<String> = exclude.iter().map(|e| e.to_ascii_lowercase()).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for addr in addrs {
        let key = addr.to_ascii_lowercase();
        if excluded.contains(&key) || !seen.insert(key) {
            continue;
        }
        out.push(addr);
    }
    out
}

fn reply_subject(subject: &str) -> String {
    let clean = sanitize_header(subject);
    if clean.to_ascii_lowercase().starts_with("re:") {
        clean
    } else {
        format!("Re: {clean}")
    }
}

fn sanitize_header(value: &str) -> String {
    value.replace(['\r', '\n'], " ").trim().to_owned()
}

fn sanitize_address(value: &str) -> String {
    sanitize_header(value)
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_owned()
}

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
            "gmail" => sync_account(state, &tenant.pool, &account_id).await,
            "imap" => sync_account_imap(&tenant.pool, &account_id, &rt).await,
            "venmail" => sync_account_venmail(state, &tenant.pool, &account_id, &rt).await,
            other => Err(MailSyncError::Invalid(format!(
                "unsupported provider {other}"
            ))),
        };
        match result {
            Ok(written) => {
                sqlx::query(
                    "UPDATE mail_account SET last_error = NULL, updated_at_unix = ? WHERE id = ?",
                )
                .bind(now_unix())
                .bind(&account_id)
                .execute(&tenant.pool)
                .await
                .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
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

#[derive(Debug, Default, Deserialize)]
struct VenmailParty {
    #[serde(default)]
    domain: String,
    #[serde(default)]
    email: String,
}

#[derive(Debug, Deserialize)]
struct VenmailThreadStub {
    id: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    from: VenmailParty,
    #[serde(default)]
    latest_at: i64,
}

#[derive(Debug, Deserialize)]
struct VenmailThreadList {
    #[serde(default)]
    data: Vec<VenmailThreadStub>,
    #[serde(default)]
    next_cursor: String,
}

#[derive(Debug, Deserialize)]
struct VenmailThreadMessage {
    #[serde(default)]
    from: VenmailParty,
    #[serde(default)]
    plain_body: String,
    #[serde(default)]
    received_at: i64,
}

#[derive(Debug, Deserialize)]
struct VenmailThread {
    id: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    latest_at: i64,
    #[serde(default)]
    messages: Vec<VenmailThreadMessage>,
}

async fn sync_account_venmail(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    bearer_token: &str,
) -> Result<usize, MailSyncError> {
    if bearer_token.trim().is_empty() {
        return Err(MailSyncError::Invalid(
            "venmail: bearer token is required".into(),
        ));
    }

    let base = venmail_agent_base_url();
    let mut next_seq = current_watermark(pool, account_id).await? + 1;
    let mut written = 0usize;

    for folder in ["inbox", "sent"] {
        let mut cursor = String::new();
        let mut processed = 0usize;
        while processed < 200 {
            let page =
                fetch_venmail_thread_list(state, &base, bearer_token, folder, &cursor).await?;
            if page.data.is_empty() {
                break;
            }

            for stub in page.data {
                if processed >= 200 {
                    break;
                }
                processed += 1;
                let thread = fetch_venmail_thread(state, &base, bearer_token, &stub.id).await?;
                let latest_at = thread.latest_at.max(stub.latest_at);
                let id = format!("venmail:{account_id}:{}:{latest_at}", thread.id);
                let existing: Option<(i64,)> =
                    sqlx::query_as("SELECT server_seq FROM message_envelope WHERE id = ?")
                        .bind(&id)
                        .fetch_optional(pool)
                        .await
                        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
                if existing.is_some() {
                    continue;
                }

                let env = venmail_thread_to_envelope(account_id, folder, &stub, &thread, &id);
                let seq = next_seq;
                next_seq += 1;
                insert_envelope(pool, &env, seq).await?;
                written += 1;
            }

            if page.next_cursor.is_empty() {
                break;
            }
            cursor = page.next_cursor;
        }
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

fn venmail_agent_base_url() -> String {
    env::var("VENMAIL_AGENT_API_URL")
        .unwrap_or_else(|_| "https://api.venmail.io/v1".to_owned())
        .trim_end_matches('/')
        .to_owned()
}

async fn fetch_venmail_thread_list(
    state: &MailSyncState,
    base: &str,
    bearer_token: &str,
    folder: &str,
    cursor: &str,
) -> Result<VenmailThreadList, MailSyncError> {
    let mut req = state
        .http
        .get(format!("{base}/agent/threads"))
        .bearer_auth(bearer_token)
        .query(&[("folder", folder), ("limit", "50")]);
    if !cursor.is_empty() {
        req = req.query(&[("cursor", cursor)]);
    }
    req.send()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("venmail list: {e}")))?
        .error_for_status()
        .map_err(|e| MailSyncError::Upstream(format!("venmail list: {e}")))?
        .json::<VenmailThreadList>()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("venmail list parse: {e}")))
}

async fn fetch_venmail_thread(
    state: &MailSyncState,
    base: &str,
    bearer_token: &str,
    thread_id: &str,
) -> Result<VenmailThread, MailSyncError> {
    state
        .http
        .get(format!("{base}/agent/threads/{thread_id}"))
        .bearer_auth(bearer_token)
        .send()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("venmail thread: {e}")))?
        .error_for_status()
        .map_err(|e| MailSyncError::Upstream(format!("venmail thread: {e}")))?
        .json::<VenmailThread>()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("venmail thread parse: {e}")))
}

fn venmail_thread_to_envelope(
    account_id: &str,
    folder: &str,
    stub: &VenmailThreadStub,
    thread: &VenmailThread,
    id: &str,
) -> ParsedEnvelope {
    let is_outbound = folder == "sent";
    let latest = thread.messages.iter().max_by_key(|m| m.received_at);
    let from = latest.map(|m| &m.from).unwrap_or(&stub.from);
    let from_domain = if !from.domain.trim().is_empty() {
        from.domain.trim().to_ascii_lowercase()
    } else {
        from.email
            .split('@')
            .nth(1)
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let from_address = if !from.email.trim().is_empty() {
        from.email.trim().to_owned()
    } else if !from_domain.is_empty() {
        format!("unknown@{from_domain}")
    } else {
        "unknown@venmail.local".to_owned()
    };
    let body_preview = latest
        .map(|m| m.plain_body.as_str())
        .unwrap_or_default()
        .chars()
        .take(500)
        .collect::<String>();
    let sent_at_unix = latest
        .map(|m| m.received_at)
        .unwrap_or(thread.latest_at)
        .max(stub.latest_at)
        .max(0);

    ParsedEnvelope {
        id: id.to_owned(),
        account_id: account_id.to_owned(),
        thread_id: format!("venmail:{account_id}:{}", thread.id),
        message_uid: thread.id.clone(),
        rfc5322_message_id: None,
        subject: if thread.subject.is_empty() {
            stub.subject.clone()
        } else {
            thread.subject.clone()
        },
        body_preview,
        from_address,
        from_domain,
        is_outbound,
        unread: !is_outbound,
        has_attachments: false,
        sent_at_unix,
        received_at_unix: sent_at_unix,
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
    }
}

async fn sync_account(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<usize, MailSyncError> {
    let token = active_access_token(state, pool, account_id)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    maybe_renew_gmail_watch(state, pool, account_id, &token).await?;

    if let Some(written) = sync_account_history(state, pool, account_id, &token).await? {
        let cached = count_account_messages(pool, account_id).await?;
        // Gmail watch creation gives us a fresh history id, but it does not
        // backfill the mailbox. If we returned here with an empty/skinny
        // cache, new accounts would show "0 needs me" until a future message
        // arrives. Keep the incremental path for healthy caches; otherwise
        // fall through into the bounded baseline poll below.
        if cached >= GMAIL_BASELINE_MIN_MESSAGES {
            return Ok(written);
        }
        tracing::info!(
            account_id,
            cached,
            written,
            "gmail sync: history cache below baseline; running recent poll"
        );
    }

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
        365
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

    let written = fetch_and_insert_gmail_messages(state, pool, account_id, &token, &ids).await?;
    advance_sync_cursor(pool, account_id).await?;
    Ok(written)
}

async fn count_account_messages(
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<i64, MailSyncError> {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM message_envelope WHERE account_id = ?")
        .bind(account_id)
        .fetch_one(pool)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))
}

async fn maybe_renew_gmail_watch(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    token: &str,
) -> Result<(), MailSyncError> {
    let topic = match std::env::var("GMAIL_WATCH_TOPIC")
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        Some(topic) => topic,
        None => return Ok(()),
    };
    let expiration: Option<i64> =
        sqlx::query_scalar("SELECT gmail_watch_expiration_unix FROM mail_account WHERE id = ?")
            .bind(account_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?
            .flatten();
    if expiration.is_some_and(|ts| ts > now_unix() + 86_400) {
        return Ok(());
    }
    let resp = state
        .http
        .post("https://gmail.googleapis.com/gmail/v1/users/me/watch")
        .bearer_auth(token)
        .json(&serde_json::json!({
            "topicName": topic,
            "labelIds": ["INBOX"],
            "labelFilterBehavior": "include"
        }))
        .send()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("gmail watch: {e}")))?;
    let status = resp.status();
    let parsed: Value = resp
        .json()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("gmail watch parse: {e}")))?;
    if !status.is_success() {
        return Err(MailSyncError::Upstream(format!(
            "gmail watch {status}: {}",
            parsed
        )));
    }
    let expiration_unix = parsed
        .get("expiration")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<i64>().ok())
        .map(|ms| ms / 1000);
    sqlx::query(
        r"UPDATE mail_account
          SET gmail_history_id = COALESCE(?, gmail_history_id),
              gmail_watch_expiration_unix = ?,
              gmail_watch_topic = ?,
              updated_at_unix = ?
          WHERE id = ?",
    )
    .bind(parsed.get("historyId").and_then(Value::as_str))
    .bind(expiration_unix)
    .bind(topic)
    .bind(now_unix())
    .bind(account_id)
    .execute(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    Ok(())
}

async fn sync_account_history(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    token: &str,
) -> Result<Option<usize>, MailSyncError> {
    let start_history_id: Option<String> =
        sqlx::query_scalar("SELECT gmail_history_id FROM mail_account WHERE id = ?")
            .bind(account_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| MailSyncError::Upstream(e.to_string()))?
            .flatten();
    let Some(start_history_id) = start_history_id.filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let resp = state
        .http
        .get("https://gmail.googleapis.com/gmail/v1/users/me/history")
        .bearer_auth(token)
        .query(&[
            ("startHistoryId", start_history_id.as_str()),
            ("historyTypes", "messageAdded"),
            ("maxResults", "100"),
        ])
        .send()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("history.list: {e}")))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND || resp.status() == reqwest::StatusCode::GONE
    {
        sqlx::query(
            "UPDATE mail_account SET gmail_history_id = NULL, updated_at_unix = ? WHERE id = ?",
        )
        .bind(now_unix())
        .bind(account_id)
        .execute(pool)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
        return Ok(None);
    }
    let status = resp.status();
    let parsed: Value = resp
        .json()
        .await
        .map_err(|e| MailSyncError::Upstream(format!("history parse: {e}")))?;
    if !status.is_success() {
        return Err(MailSyncError::Upstream(format!(
            "history.list {status}: {}",
            parsed
        )));
    }
    let ids = parsed
        .get("history")
        .and_then(Value::as_array)
        .map(|items| {
            let mut out = Vec::new();
            for h in items {
                if let Some(added) = h.get("messagesAdded").and_then(Value::as_array) {
                    for item in added {
                        if let Some(id) = item
                            .get("message")
                            .and_then(|m| m.get("id"))
                            .and_then(Value::as_str)
                        {
                            out.push(id.to_owned());
                        }
                    }
                }
            }
            out
        })
        .unwrap_or_default();
    let written = fetch_and_insert_gmail_messages(state, pool, account_id, token, &ids).await?;
    if let Some(history_id) = parsed.get("historyId").and_then(Value::as_str) {
        update_gmail_history_id(pool, account_id, history_id).await?;
    }
    advance_sync_cursor(pool, account_id).await?;
    Ok(Some(written))
}

async fn fetch_and_insert_gmail_messages(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
    token: &str,
    ids: &[String],
) -> Result<usize, MailSyncError> {
    let mut next_seq = current_watermark(pool, account_id).await? + 1;
    let mut written = 0usize;
    let mut latest_history_id: Option<String> = None;
    for id in ids.iter().take(LIST_MAX) {
        let Some(resp) = fetch_gmail_metadata(state, token, id).await else {
            continue;
        };
        if let Some(history_id) = resp.get("historyId").and_then(Value::as_str) {
            latest_history_id = Some(history_id.to_owned());
        }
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
    if let Some(history_id) = latest_history_id {
        update_gmail_history_id(pool, account_id, &history_id).await?;
    }
    Ok(written)
}

async fn fetch_gmail_metadata(state: &MailSyncState, token: &str, id: &str) -> Option<Value> {
    let url = format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{id}");
    state
        .http
        .get(&url)
        .bearer_auth(token)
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
        .ok()?
        .json()
        .await
        .ok()
}

async fn update_gmail_history_id(
    pool: &sqlx::SqlitePool,
    account_id: &str,
    history_id: &str,
) -> Result<(), MailSyncError> {
    sqlx::query("UPDATE mail_account SET gmail_history_id = ?, updated_at_unix = ? WHERE id = ?")
        .bind(history_id)
        .bind(now_unix())
        .bind(account_id)
        .execute(pool)
        .await
        .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    Ok(())
}

async fn advance_sync_cursor(
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<(), MailSyncError> {
    let watermark = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT MAX(server_seq) FROM message_envelope WHERE account_id = ?",
    )
    .bind(account_id)
    .fetch_one(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?
    .unwrap_or(0);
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
    .bind(watermark)
    .bind(now_unix())
    .execute(pool)
    .await
    .map_err(|e| MailSyncError::Upstream(e.to_string()))?;
    Ok(())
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

async fn account_email(pool: &sqlx::SqlitePool, account_id: &str) -> Result<String, String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT email FROM mail_account WHERE id = ?")
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?;
    row.map(|r| r.0).ok_or_else(|| "unknown account".to_owned())
}

async fn account_provider(pool: &sqlx::SqlitePool, account_id: &str) -> Result<String, String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT provider FROM mail_account WHERE id = ?")
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?;
    row.map(|r| r.0).ok_or_else(|| "unknown account".to_owned())
}

async fn ensure_gmail_account(
    pool: &sqlx::SqlitePool,
    account_id: &str,
    op: &str,
) -> Result<(), String> {
    let provider = account_provider(pool, account_id).await?;
    if provider.eq_ignore_ascii_case("gmail") {
        Ok(())
    } else {
        Err(format!(
            "{op}: unsupported provider {provider}; this action is currently Gmail-only"
        ))
    }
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
          WHERE e.id = ? OR e.message_uid = ?
          ORDER BY CASE WHEN e.id = ? THEN 0 ELSE 1 END
          LIMIT 1",
    )
    .bind(&message_id)
    .bind(&message_id)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(from: &str, to: &str, cc: Option<&str>, subject: &str, id: &str) -> Value {
        let mut headers = vec![
            json!({"name": "From", "value": from}),
            json!({"name": "To", "value": to}),
            json!({"name": "Subject", "value": subject}),
            json!({"name": "Message-ID", "value": id}),
        ];
        if let Some(cc) = cc {
            headers.push(json!({"name": "Cc", "value": cc}));
        }
        json!({"payload": {"headers": headers}})
    }

    #[test]
    fn reply_targets_latest_inbound_and_threads_headers() {
        let thread = json!({
            "messages": [
                message("Ada <ada@example.com>", "me@example.com", None, "Q2 plan", "<m1@example.com>"),
                message("Me <me@example.com>", "ada@example.com", None, "Re: Q2 plan", "<m2@example.com>"),
                message("Ada <ada@example.com>", "me@example.com", None, "Re: Q2 plan", "<m3@example.com>")
            ]
        });

        let draft = build_gmail_reply(&thread, "me@example.com", "I am on it.", false).unwrap();
        assert_eq!(draft.to, vec!["ada@example.com"]);
        assert_eq!(draft.cc, Vec::<String>::new());
        assert_eq!(draft.subject, "Re: Q2 plan");
        assert_eq!(draft.in_reply_to.as_deref(), Some("<m3@example.com>"));
        assert!(draft.to_rfc5322().contains("In-Reply-To: <m3@example.com>"));
    }

    #[test]
    fn reply_all_excludes_self_and_dedupes_recipients() {
        let thread = json!({
            "messages": [
                message(
                    "Ada <ada@example.com>",
                    "Me <me@example.com>, Ben <ben@example.com>",
                    Some("Ben <ben@example.com>, Cara <cara@example.com>"),
                    "Roadmap",
                    "<m1@example.com>"
                )
            ]
        });

        let draft = build_gmail_reply(&thread, "me@example.com", "Looks good.", true).unwrap();
        assert_eq!(draft.to, vec!["ada@example.com", "ben@example.com"]);
        assert_eq!(draft.cc, vec!["cara@example.com"]);
    }

    #[test]
    fn mailto_unsubscribe_parses_address_and_subject() {
        let parsed = parse_mailto_unsubscribe(
            "mailto:list@example.com?subject=unsubscribe%20me&body=remove",
        )
        .unwrap();
        assert_eq!(parsed.to, "list@example.com");
        assert_eq!(parsed.subject, "unsubscribe me");
    }

    #[test]
    fn http_unsubscribe_blocks_private_hosts() {
        assert!(is_blocked_unsubscribe_host("localhost"));
        assert!(is_blocked_unsubscribe_host("127.0.0.1"));
        assert!(is_blocked_unsubscribe_host("10.1.2.3"));
        assert!(is_blocked_unsubscribe_host("172.20.0.5"));
        assert!(is_blocked_unsubscribe_host("192.168.1.4"));
        assert!(!is_blocked_unsubscribe_host("example.com"));
        assert!(!is_blocked_unsubscribe_host("172.40.0.5"));
    }

    #[test]
    fn meeting_calendar_payload_parses_action_plan_shape() {
        let payload = json!({
            "calendar_payload": {
                "summary": "Planning",
                "description": "Roadmap",
                "location": "Meet",
                "start_unix": 1_745_571_600,
                "end_unix": 1_745_575_200,
                "organizer_email": "Ada <ada@example.com>",
                "attendees": ["me@example.com", "ada@example.com"],
                "source_ical_uid": "uid-abc@example.com",
                "add_meet": true
            }
        });

        let parsed = meeting_calendar_payload(&payload).unwrap().unwrap();

        assert_eq!(parsed.summary, "Planning");
        assert_eq!(parsed.start_unix, 1_745_571_600);
        assert_eq!(
            parsed.source_ical_uid.as_deref(),
            Some("uid-abc@example.com")
        );
        assert!(parsed.add_meet);
    }

    #[test]
    fn calendar_event_body_dedupes_attendees_and_formats_times() {
        let payload = MeetingCalendarPayload {
            summary: "Planning\r\nBad".to_owned(),
            description: Some("Roadmap".to_owned()),
            location: Some("Meet".to_owned()),
            start_unix: 1_745_571_600,
            end_unix: 1_745_575_200,
            organizer_email: Some("Ada <ada@example.com>".to_owned()),
            attendees: vec!["ME@example.com".to_owned(), "ada@example.com".to_owned()],
            source_ical_uid: Some("uid-abc@example.com".to_owned()),
            add_meet: true,
        };

        let body = build_calendar_event_body(&payload, "uid-abc@example.com");

        assert_eq!(body["summary"], "Planning  Bad");
        assert_eq!(body["start"]["dateTime"], "2025-04-25T09:00:00Z");
        assert_eq!(body["attendees"].as_array().unwrap().len(), 2);
        assert!(body.get("conferenceData").is_some());
    }

    #[test]
    fn payload_recipients_accepts_string_or_array_and_dedupes() {
        let payload = json!({
            "to": [
                "Ada <ada@example.com>",
                "ada@example.com",
                "Ben <ben@example.com>"
            ]
        });

        let recipients = payload_recipients(&payload, "to").unwrap();

        assert_eq!(recipients, vec!["ada@example.com", "ben@example.com"]);
    }

    #[test]
    fn forward_rfc5322_keeps_note_and_attachments() {
        let raw = build_forward_rfc5322(
            "me@example.com",
            &["ada@example.com".to_owned()],
            "Roadmap",
            "Please read this.",
            "Ben <ben@example.com>",
            1_745_571_600,
            "Original body",
            &[GmailForwardAttachment {
                filename: "plan.pdf".to_owned(),
                content_type: "application/pdf".to_owned(),
                data: b"pdf bytes".to_vec(),
            }],
        );

        assert!(raw.contains("To: ada@example.com"));
        assert!(raw.contains("Subject: Fwd: Roadmap"));
        assert!(raw.contains("Please read this."));
        assert!(raw.contains("filename=\"plan.pdf\""));
        assert!(raw.contains("cGRmIGJ5dGVz"));
    }

    #[test]
    fn unsupported_task_type_is_not_given_a_default_title() {
        assert_eq!(
            default_task_title("follow_up", "Roadmap", "Ada <ada@example.com>"),
            "Follow up with Ada <ada@example.com>: Roadmap"
        );
        assert_eq!(
            default_task_title("reminder", "Roadmap", "Ada"),
            "Reminder: Roadmap"
        );
    }

    #[test]
    fn snooze_payload_becomes_reminder_task() {
        let payload = json!({
            "message_id": "m1",
            "thread_id": "t1",
            "subject": "Roadmap",
            "due_at_unix": 1_745_571_600
        });

        let task = snooze_task_payload(&payload);

        assert_eq!(task["task_type"], "reminder");
        assert_eq!(task["title"], "Snoozed: Roadmap");
        assert_eq!(task["due_at_unix"], 1_745_571_600);
    }

    #[tokio::test]
    async fn gmail_only_guard_rejects_imap_accounts() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE mail_account (
                id TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                email TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO mail_account (id, provider, email) VALUES ('acc-1', 'imap', 'me@example.com')")
            .execute(&pool)
            .await
            .unwrap();

        let err = ensure_gmail_account(&pool, "acc-1", "forward")
            .await
            .unwrap_err();

        assert!(err.contains("unsupported provider imap"));
    }
}
