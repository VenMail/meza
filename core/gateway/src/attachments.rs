//! `/v1/attachments/*` — attachment metadata + blob access.
//!
//! Blob bytes live in MinIO / S3-compatible storage. Per-tenant
//! metadata (filename, sha256, object_url, keywords) lives in the
//! tenant SQLite `attachment_meta` table.
//!
//! Endpoints:
//!
//!   * `POST /v1/attachments/presign_put`   — presigned PUT URL so the
//!     client uploads directly to storage. Small overhead, no proxy.
//!   * `POST /v1/attachments/confirm`       — client reports a completed
//!     direct upload: `{ filename, sha256, size_bytes, content_type }`
//!     → writes the metadata row + returns the canonical URL.
//!   * `POST /v1/attachments/upload`        — proxy fallback: raw bytes
//!     base64-encoded in the JSON body. Used when the client can't hit
//!     storage directly (web dev, firewalled mobile network).
//!   * `POST /v1/attachments/presign_get`   — presigned download URL
//!     for a stored object.
//!   * `POST /v1/attachments/list`          — recent attachments for UI.
//!
//! The filesystem fallback supports `upload` + `presign_get` but errors
//! on `presign_put`; clients fall back to `upload` automatically.

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose, Engine as _};
use mezaam_store::{BlobStore, Store};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Clone)]
pub struct AttachmentsState {
    pub store: Option<Store>,
    pub blobs: Option<Arc<dyn BlobStore>>,
}

impl AttachmentsState {
    pub fn new() -> Self {
        Self {
            store: None,
            blobs: None,
        }
    }

    pub fn with_store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_blobs(mut self, blobs: Arc<dyn BlobStore>) -> Self {
        self.blobs = Some(blobs);
        self
    }
}

impl Default for AttachmentsState {
    fn default() -> Self {
        Self::new()
    }
}

impl axum::extract::FromRef<crate::app::AppState> for AttachmentsState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.attachments.clone()
    }
}

#[derive(Debug, Error)]
pub enum AttachmentsError {
    #[error("persistence not configured")]
    NoStore,
    #[error("blob storage not configured")]
    NoBlobs,
    #[error("invalid request: {0}")]
    Invalid(String),
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
    #[error("upstream: {0}")]
    Upstream(String),
}

impl IntoResponse for AttachmentsError {
    fn into_response(self) -> axum::response::Response {
        let status = match &self {
            Self::NoStore | Self::NoBlobs => StatusCode::SERVICE_UNAVAILABLE,
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Store(_) | Self::Upstream(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(serde_json::json!({"error": self.to_string()}))).into_response()
    }
}

// ── /v1/attachments/presign_put ──────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct PresignPutRequest {
    pub user_id: String,
    pub filename: String,
    pub sha256: String,
    /// Optional message id for attachments harvested from mail; leave
    /// empty for skill-generated / user-uploaded standalones.
    #[serde(default)]
    pub message_id: Option<String>,
    #[serde(default = "default_content_type")]
    pub content_type: String,
    pub size_bytes: i64,
    #[serde(default = "default_ttl")]
    pub ttl_seconds: i64,
}

fn default_content_type() -> String {
    "application/octet-stream".into()
}
fn default_ttl() -> i64 {
    900
}

#[derive(Debug, Serialize)]
pub struct PresignPutResponse {
    pub key: String,
    pub put_url: String,
    pub content_type: String,
    pub expires_in: i64,
}

pub async fn handle_presign_put(
    State(state): State<AttachmentsState>,
    Json(req): Json<PresignPutRequest>,
) -> Result<Json<PresignPutResponse>, AttachmentsError> {
    let blobs = state.blobs.ok_or(AttachmentsError::NoBlobs)?;
    validate_sha(&req.sha256)?;
    let key = mezaam_store::blob_key_for(&req.user_id, &req.sha256, &req.filename);
    let url = blobs
        .presigned_put(&key, req.ttl_seconds)
        .await
        .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;
    Ok(Json(PresignPutResponse {
        key,
        put_url: url,
        content_type: req.content_type,
        expires_in: req.ttl_seconds,
    }))
}

// ── /v1/attachments/confirm ──────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ConfirmRequest {
    pub user_id: String,
    pub filename: String,
    pub sha256: String,
    pub size_bytes: i64,
    #[serde(default = "default_content_type")]
    pub content_type: String,
    #[serde(default)]
    pub message_id: Option<String>,
    #[serde(default)]
    pub keywords: String,
    #[serde(default)]
    pub schema_fingerprint: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AttachmentView {
    pub id: String,
    pub message_id: Option<String>,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub sha256: String,
    pub object_url: String,
    pub keywords: String,
}

pub async fn handle_confirm(
    State(state): State<AttachmentsState>,
    Json(req): Json<ConfirmRequest>,
) -> Result<Json<AttachmentView>, AttachmentsError> {
    let store = state.store.ok_or(AttachmentsError::NoStore)?;
    let blobs = state.blobs.ok_or(AttachmentsError::NoBlobs)?;
    validate_sha(&req.sha256)?;

    let key = mezaam_store::blob_key_for(&req.user_id, &req.sha256, &req.filename);
    // Re-mint a URL for metadata — we don't expose this directly,
    // clients always request a fresh presigned_get when viewing.
    let url = blobs
        .presigned_get(&key, 24 * 60 * 60)
        .await
        .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;

    let att = insert_meta(&store, &req, &url).await?;
    let _ = blobs;
    Ok(Json(att))
}

// ── /v1/attachments/upload ───────────────────────────────────────────────────
// Proxy path. Client sends base64 bytes; gateway puts them into
// storage then writes metadata. Handy for web clients that can't
// hit MinIO directly, or for server-generated attachments.

#[derive(Debug, Deserialize)]
pub struct UploadRequest {
    pub user_id: String,
    pub filename: String,
    #[serde(default = "default_content_type")]
    pub content_type: String,
    /// Base64 of the blob bytes.
    pub body_base64: String,
    #[serde(default)]
    pub message_id: Option<String>,
    #[serde(default)]
    pub keywords: String,
    #[serde(default)]
    pub schema_fingerprint: Option<String>,
}

pub async fn handle_upload(
    State(state): State<AttachmentsState>,
    Json(req): Json<UploadRequest>,
) -> Result<Json<AttachmentView>, AttachmentsError> {
    let store = state.store.ok_or(AttachmentsError::NoStore)?;
    let blobs = state.blobs.ok_or(AttachmentsError::NoBlobs)?;

    let bytes = general_purpose::STANDARD
        .decode(req.body_base64.as_bytes())
        .map_err(|e| AttachmentsError::Invalid(format!("body_base64: {e}")))?;
    let sha = mezaam_store::sha256_hex(&bytes);
    let key = mezaam_store::blob_key_for(&req.user_id, &sha, &req.filename);

    let url = blobs
        .put(&key, &bytes, &req.content_type)
        .await
        .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;

    let size = bytes.len() as i64;
    let view = insert_meta(
        &store,
        &ConfirmRequest {
            user_id: req.user_id,
            filename: req.filename,
            sha256: sha,
            size_bytes: size,
            content_type: req.content_type,
            message_id: req.message_id,
            keywords: req.keywords,
            schema_fingerprint: req.schema_fingerprint,
        },
        &url,
    )
    .await?;
    Ok(Json(view))
}

// ── /v1/attachments/presign_get ──────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct PresignGetRequest {
    pub user_id: String,
    pub attachment_id: String,
    #[serde(default = "default_ttl")]
    pub ttl_seconds: i64,
}

#[derive(Debug, Serialize)]
pub struct PresignGetResponse {
    pub attachment_id: String,
    pub get_url: String,
    pub filename: String,
    pub content_type: String,
    pub expires_in: i64,
}

pub async fn handle_presign_get(
    State(state): State<AttachmentsState>,
    Json(req): Json<PresignGetRequest>,
) -> Result<Json<PresignGetResponse>, AttachmentsError> {
    let store = state.store.ok_or(AttachmentsError::NoStore)?;
    let blobs = state.blobs.ok_or(AttachmentsError::NoBlobs)?;

    let tenant = store.tenant(&req.user_id).await?;
    let row: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT id, filename, content_type, sha256 FROM attachment_meta WHERE id = ?",
    )
    .bind(&req.attachment_id)
    .fetch_optional(&tenant.pool)
    .await
    .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;
    let (id, filename, content_type, sha256) =
        row.ok_or_else(|| AttachmentsError::Invalid("unknown attachment id".into()))?;

    let key = mezaam_store::blob_key_for(&req.user_id, &sha256, &filename);
    let url = blobs
        .presigned_get(&key, req.ttl_seconds)
        .await
        .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;
    Ok(Json(PresignGetResponse {
        attachment_id: id,
        get_url: url,
        filename: filename.to_string(),
        content_type: content_type.to_string(),
        expires_in: req.ttl_seconds,
    }))
}

// ── GET /v1/attachments/:user_id/:attachment_id/stream ───────────────────────
// Proxy download. Gateway fetches from MinIO internally + streams the
// bytes back with the stored content_type. No public MinIO DNS
// required. Suitable for small + medium files (< 100 MB); big ones
// should use presigned URLs once a public endpoint lands.

#[derive(Debug, Deserialize)]
pub struct StreamQuery {
    /// Optional override for download filename (`Content-Disposition`).
    #[serde(default)]
    pub download: Option<String>,
}

pub async fn handle_stream(
    State(state): State<AttachmentsState>,
    Path((user_id, attachment_id)): Path<(String, String)>,
    Query(q): Query<StreamQuery>,
) -> Result<Response, AttachmentsError> {
    let store = state.store.ok_or(AttachmentsError::NoStore)?;
    let blobs = state.blobs.ok_or(AttachmentsError::NoBlobs)?;

    let tenant = store.tenant(&user_id).await?;
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT filename, content_type, sha256 FROM attachment_meta WHERE id = ?")
            .bind(&attachment_id)
            .fetch_optional(&tenant.pool)
            .await
            .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;
    let (filename, content_type, sha256) =
        row.ok_or_else(|| AttachmentsError::Invalid("unknown attachment id".into()))?;

    let key = mezaam_store::blob_key_for(&user_id, &sha256, &filename);
    let bytes = blobs
        .get(&key)
        .await
        .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;

    let disposition = match q.download {
        Some(name) if !name.is_empty() => format!("attachment; filename=\"{name}\""),
        _ => format!("inline; filename=\"{filename}\""),
    };

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, bytes.len())
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::CACHE_CONTROL, "private, max-age=300")
        .body(Body::from(bytes))
        .unwrap_or_else(|_| {
            (StatusCode::INTERNAL_SERVER_ERROR, "body build failed").into_response()
        }))
}

// ── /v1/attachments/list ─────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ListRequest {
    pub user_id: String,
    #[serde(default = "default_limit")]
    pub limit: i64,
}

fn default_limit() -> i64 {
    50
}

#[derive(Debug, Serialize)]
pub struct ListResponse {
    pub attachments: Vec<AttachmentView>,
}

pub async fn handle_list(
    State(state): State<AttachmentsState>,
    Json(req): Json<ListRequest>,
) -> Result<Json<ListResponse>, AttachmentsError> {
    let store = state.store.ok_or(AttachmentsError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let rows: Vec<(
        String,
        Option<String>,
        String,
        String,
        i64,
        String,
        Option<String>,
        String,
    )> = sqlx::query_as(
        r"SELECT id, message_id, filename, content_type, size_bytes, sha256, object_url,
                     keywords
              FROM attachment_meta
              ORDER BY created_at_unix DESC
              LIMIT ?",
    )
    .bind(req.limit.clamp(1, 500))
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;
    let attachments = rows
        .into_iter()
        .map(|r| AttachmentView {
            id: r.0,
            message_id: r.1,
            filename: r.2,
            content_type: r.3,
            size_bytes: r.4,
            sha256: r.5,
            object_url: r.6.unwrap_or_default(),
            keywords: r.7,
        })
        .collect();
    Ok(Json(ListResponse { attachments }))
}

// ── helpers ──────────────────────────────────────────────────────────────────

async fn insert_meta(
    store: &Store,
    req: &ConfirmRequest,
    url: &str,
) -> Result<AttachmentView, AttachmentsError> {
    let tenant = store.tenant(&req.user_id).await?;
    let id = Uuid::new_v4().to_string();
    let now = mezaam_store::now_unix();
    let message_id = req.message_id.clone().unwrap_or_else(|| id.clone());

    // Ensure the message_id exists so the attachment_meta FK holds.
    // Skill-generated / user-uploaded attachments don't map to a real
    // inbox message — insert a lightweight placeholder envelope.
    sqlx::query(
        r"INSERT OR IGNORE INTO message_envelope
            (id, account_id, thread_id, message_uid, folder, subject, body_preview,
             from_address, from_domain, is_outbound, unread, has_attachments,
             sent_at_unix, received_at_unix, server_seq, updated_at_unix)
          VALUES (?, 'standalone', ?, ?, 'standalone', '[attachment]', '',
                  '', '', 0, 0, 1, ?, ?, 0, ?)",
    )
    .bind(&message_id)
    .bind(&message_id)
    .bind(&message_id)
    .bind(now)
    .bind(now)
    .bind(now)
    .execute(&tenant.pool)
    .await
    .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;

    sqlx::query(
        r"INSERT INTO attachment_meta
            (id, message_id, filename, content_type, filetype, size_bytes, sha256,
             object_url, keywords, schema_fingerprint, created_at_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
          ON CONFLICT(id) DO UPDATE SET
            object_url = excluded.object_url,
            keywords   = excluded.keywords",
    )
    .bind(&id)
    .bind(&message_id)
    .bind(&req.filename)
    .bind(&req.content_type)
    .bind(detect_filetype(&req.filename))
    .bind(req.size_bytes)
    .bind(&req.sha256)
    .bind(url)
    .bind(&req.keywords)
    .bind(&req.schema_fingerprint)
    .bind(now)
    .execute(&tenant.pool)
    .await
    .map_err(|e| AttachmentsError::Upstream(e.to_string()))?;

    Ok(AttachmentView {
        id,
        message_id: Some(message_id),
        filename: req.filename.clone(),
        content_type: req.content_type.clone(),
        size_bytes: req.size_bytes,
        sha256: req.sha256.clone(),
        object_url: url.to_owned(),
        keywords: req.keywords.clone(),
    })
}

fn detect_filetype(filename: &str) -> String {
    filename
        .rsplit('.')
        .next()
        .filter(|ext| !ext.is_empty() && *ext != filename)
        .map(|s| s.to_lowercase())
        .unwrap_or_default()
}

fn validate_sha(s: &str) -> Result<(), AttachmentsError> {
    if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(AttachmentsError::Invalid(
            "sha256 must be 64 hex chars".into(),
        ))
    }
}
