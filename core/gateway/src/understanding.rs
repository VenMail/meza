//! Durable understanding API.
//!
//! The briefing/search pipeline can infer facts, commitments, projects, and
//! relationship context, but those facts need a stable home with provenance and
//! user correction controls. These handlers expose that tenant-scoped layer.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_store::{now_unix, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use thiserror::Error;
use uuid::Uuid;

#[derive(Clone)]
pub struct UnderstandingState {
    pub store: Option<Store>,
}

#[derive(Debug, Error)]
pub enum UnderstandingError {
    #[error("persistence not configured")]
    NoStore,
    #[error("invalid request: {0}")]
    BadRequest(String),
    #[error("understanding entity not found")]
    NotFound,
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
    #[error("db: {0}")]
    Db(String),
}

impl IntoResponse for UnderstandingError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::BadRequest(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Store(_) | Self::Db(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(serde_json::json!({ "error": self.to_string() })),
        )
            .into_response()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnderstandingEntity {
    pub id: String,
    pub entity_type: String,
    pub subject_key: String,
    pub title: String,
    pub body: String,
    pub attributes_json: Value,
    pub source_message_id: Option<String>,
    pub source_thread_id: Option<String>,
    pub citations: Vec<Value>,
    pub provenance_json: Value,
    pub confidence: f64,
    pub status: String,
    pub correction_of_id: Option<String>,
    pub corrected_by: Option<String>,
    pub created_at_unix: i64,
    pub updated_at_unix: i64,
    pub last_seen_unix: i64,
    pub deleted_at_unix: Option<i64>,
    pub delete_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertUnderstandingRequest {
    pub user_id: String,
    #[serde(default)]
    pub id: Option<String>,
    pub entity_type: String,
    #[serde(default)]
    pub subject_key: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default = "empty_object")]
    pub attributes_json: Value,
    #[serde(default)]
    pub source_message_id: Option<String>,
    #[serde(default)]
    pub source_thread_id: Option<String>,
    #[serde(default)]
    pub citations: Vec<Value>,
    #[serde(default = "empty_object")]
    pub provenance_json: Value,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub last_seen_unix: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct UpsertUnderstandingResponse {
    pub entity: UnderstandingEntity,
}

#[derive(Debug, Deserialize)]
pub struct ListUnderstandingRequest {
    pub user_id: String,
    #[serde(default)]
    pub entity_type: Option<String>,
    #[serde(default)]
    pub subject_key: Option<String>,
    #[serde(default)]
    pub include_deleted: bool,
    #[serde(default = "default_limit")]
    pub limit: u32,
}

#[derive(Debug, Serialize)]
pub struct ListUnderstandingResponse {
    pub entities: Vec<UnderstandingEntity>,
}

#[derive(Debug, Deserialize)]
pub struct CorrectUnderstandingRequest {
    pub user_id: String,
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub attributes_json: Option<Value>,
    #[serde(default)]
    pub citations: Option<Vec<Value>>,
    #[serde(default)]
    pub provenance_json: Option<Value>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub corrected_by: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CorrectUnderstandingResponse {
    pub entity: UnderstandingEntity,
}

#[derive(Debug, Deserialize)]
pub struct ForgetUnderstandingRequest {
    pub user_id: String,
    pub id: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ForgetUnderstandingResponse {
    pub ok: bool,
}

#[derive(Debug, Deserialize)]
pub struct CorrectionsRequest {
    pub user_id: String,
    pub id: String,
    #[serde(default = "default_limit")]
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnderstandingCorrection {
    pub id: String,
    pub entity_id: String,
    pub correction_type: String,
    pub before_json: Value,
    pub after_json: Value,
    pub note: String,
    pub created_at_unix: i64,
}

#[derive(Debug, Serialize)]
pub struct CorrectionsResponse {
    pub corrections: Vec<UnderstandingCorrection>,
}

#[derive(Debug, Deserialize)]
pub struct HydrateUnderstandingRequest {
    pub user_id: String,
    #[serde(default = "default_hydrate_limit")]
    pub limit: u32,
    #[serde(default = "default_hydrate_days")]
    pub recent_days: i64,
}

#[derive(Debug, Serialize)]
pub struct HydrateUnderstandingResponse {
    pub written: usize,
    pub entities: Vec<UnderstandingEntity>,
}

fn empty_object() -> Value {
    serde_json::json!({})
}

fn default_limit() -> u32 {
    50
}

fn default_hydrate_limit() -> u32 {
    120
}

fn default_hydrate_days() -> i64 {
    90
}

pub async fn handle_upsert(
    State(state): State<UnderstandingState>,
    Json(req): Json<UpsertUnderstandingRequest>,
) -> Result<Json<UpsertUnderstandingResponse>, UnderstandingError> {
    let user_id = validate_user_id(&req.user_id)?;
    let entity_type = normalize_entity_type(&req.entity_type)?;
    let store = state.store.as_ref().ok_or(UnderstandingError::NoStore)?;
    let tenant = store.tenant(&user_id).await?;
    let now = now_unix();
    let id = req
        .id
        .as_deref()
        .map(sanitize_id)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("und_{}", Uuid::new_v4()));
    let subject_key = sanitize_text(&req.subject_key, 240);
    let title = sanitize_text(&req.title, 240);
    let body = sanitize_text(&req.body, 4_000);
    let source_message_id = req
        .source_message_id
        .as_deref()
        .map(|s| sanitize_text(s, 240))
        .filter(|s| !s.is_empty());
    let source_thread_id = req
        .source_thread_id
        .as_deref()
        .map(|s| sanitize_text(s, 240))
        .filter(|s| !s.is_empty());
    let citations_json =
        serde_json::to_string(&req.citations).map_err(|e| UnderstandingError::Db(e.to_string()))?;
    let provenance_json = req.provenance_json.to_string();
    let attributes_json = req.attributes_json.to_string();
    let confidence = validate_confidence(req.confidence.unwrap_or(0.5))?;
    let last_seen = req.last_seen_unix.unwrap_or(now);

    sqlx::query(
        r"INSERT INTO understanding_entity
            (id, entity_type, subject_key, title, body, attributes_json,
             source_message_id, source_thread_id, citations_json, provenance_json,
             confidence, status, created_at_unix, updated_at_unix, last_seen_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active', ?, ?, ?)
          ON CONFLICT(id) DO UPDATE SET
            entity_type       = excluded.entity_type,
            subject_key       = excluded.subject_key,
            title             = excluded.title,
            body              = excluded.body,
            attributes_json   = excluded.attributes_json,
            source_message_id = excluded.source_message_id,
            source_thread_id  = excluded.source_thread_id,
            citations_json    = excluded.citations_json,
            provenance_json   = excluded.provenance_json,
            confidence        = excluded.confidence,
            status            = 'active',
            updated_at_unix   = excluded.updated_at_unix,
            last_seen_unix    = excluded.last_seen_unix,
            deleted_at_unix   = NULL,
            delete_reason     = NULL",
    )
    .bind(&id)
    .bind(&entity_type)
    .bind(&subject_key)
    .bind(&title)
    .bind(&body)
    .bind(&attributes_json)
    .bind(&source_message_id)
    .bind(&source_thread_id)
    .bind(&citations_json)
    .bind(&provenance_json)
    .bind(confidence)
    .bind(now)
    .bind(now)
    .bind(last_seen)
    .execute(&tenant.pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;

    let entity = fetch_entity(&tenant.pool, &id)
        .await?
        .ok_or(UnderstandingError::NotFound)?;
    Ok(Json(UpsertUnderstandingResponse { entity }))
}

pub async fn handle_list(
    State(state): State<UnderstandingState>,
    Json(req): Json<ListUnderstandingRequest>,
) -> Result<Json<ListUnderstandingResponse>, UnderstandingError> {
    let user_id = validate_user_id(&req.user_id)?;
    let store = state.store.as_ref().ok_or(UnderstandingError::NoStore)?;
    let tenant = store.tenant(&user_id).await?;
    let entity_type = req
        .entity_type
        .as_deref()
        .map(normalize_entity_type)
        .transpose()?;
    let subject_key = req
        .subject_key
        .as_deref()
        .map(|s| sanitize_text(s, 240))
        .filter(|s| !s.is_empty());
    let limit = req.limit.clamp(1, 200) as i64;
    let rows = sqlx::query(
        r"SELECT id, entity_type, subject_key, title, body, attributes_json,
                 source_message_id, source_thread_id, citations_json, provenance_json,
                 confidence, status, correction_of_id, corrected_by, created_at_unix,
                 updated_at_unix, last_seen_unix, deleted_at_unix, delete_reason
          FROM understanding_entity
          WHERE (? IS NULL OR entity_type = ?)
            AND (? IS NULL OR subject_key = ?)
            AND (? = 1 OR status != 'deleted')
          ORDER BY updated_at_unix DESC, created_at_unix DESC
          LIMIT ?",
    )
    .bind(entity_type.as_deref())
    .bind(entity_type.as_deref())
    .bind(subject_key.as_deref())
    .bind(subject_key.as_deref())
    .bind(if req.include_deleted { 1_i64 } else { 0_i64 })
    .bind(limit)
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    let entities = rows.into_iter().map(row_to_entity).collect();
    Ok(Json(ListUnderstandingResponse { entities }))
}

pub async fn handle_correct(
    State(state): State<UnderstandingState>,
    Json(req): Json<CorrectUnderstandingRequest>,
) -> Result<Json<CorrectUnderstandingResponse>, UnderstandingError> {
    let user_id = validate_user_id(&req.user_id)?;
    let id = sanitize_id(&req.id);
    if id.is_empty() {
        return Err(UnderstandingError::BadRequest("id is required".to_owned()));
    }
    let store = state.store.as_ref().ok_or(UnderstandingError::NoStore)?;
    let tenant = store.tenant(&user_id).await?;
    let current = fetch_entity(&tenant.pool, &id)
        .await?
        .filter(|e| e.status != "deleted")
        .ok_or(UnderstandingError::NotFound)?;
    let now = now_unix();
    let title = req
        .title
        .as_deref()
        .map(|s| sanitize_text(s, 240))
        .unwrap_or_else(|| current.title.clone());
    let body = req
        .body
        .as_deref()
        .map(|s| sanitize_text(s, 4_000))
        .unwrap_or_else(|| current.body.clone());
    let attributes_json = req
        .attributes_json
        .as_ref()
        .unwrap_or(&current.attributes_json)
        .to_string();
    let citations = req
        .citations
        .clone()
        .unwrap_or_else(|| current.citations.clone());
    let citations_json =
        serde_json::to_string(&citations).map_err(|e| UnderstandingError::Db(e.to_string()))?;
    let provenance_json = req
        .provenance_json
        .as_ref()
        .unwrap_or(&current.provenance_json)
        .to_string();
    let confidence = validate_confidence(req.confidence.unwrap_or(current.confidence))?;
    let corrected_by = req
        .corrected_by
        .as_deref()
        .map(|s| sanitize_text(s, 120))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "user".to_owned());
    let note = req
        .note
        .as_deref()
        .map(|s| sanitize_text(s, 1_000))
        .unwrap_or_default();
    let correction_type = if req.title.is_none()
        && req.body.is_none()
        && req.attributes_json.is_none()
        && req.citations.is_none()
        && req.provenance_json.is_none()
        && req.confidence.is_none()
    {
        "confirm"
    } else {
        "edit"
    };

    let before_json = entity_to_value(&current).to_string();
    let mut after = current.clone();
    after.title = title.clone();
    after.body = body.clone();
    after.attributes_json =
        serde_json::from_str(&attributes_json).unwrap_or_else(|_| empty_object());
    after.citations = citations.clone();
    after.provenance_json =
        serde_json::from_str(&provenance_json).unwrap_or_else(|_| empty_object());
    after.confidence = confidence;
    after.corrected_by = Some(corrected_by.clone());
    after.updated_at_unix = now;
    after.last_seen_unix = now;
    let after_json = entity_to_value(&after).to_string();

    let mut tx = tenant
        .pool
        .begin()
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    sqlx::query(
        r"UPDATE understanding_entity
          SET title = ?, body = ?, attributes_json = ?, citations_json = ?,
              provenance_json = ?, confidence = ?, status = 'active',
              corrected_by = ?, updated_at_unix = ?, last_seen_unix = ?
          WHERE id = ? AND status != 'deleted'",
    )
    .bind(&title)
    .bind(&body)
    .bind(&attributes_json)
    .bind(&citations_json)
    .bind(&provenance_json)
    .bind(confidence)
    .bind(&corrected_by)
    .bind(now)
    .bind(now)
    .bind(&id)
    .execute(&mut *tx)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    sqlx::query(
        r"INSERT INTO understanding_correction
            (id, entity_id, correction_type, before_json, after_json, note, created_at_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(format!("corr_{}", Uuid::new_v4()))
    .bind(&id)
    .bind(correction_type)
    .bind(&before_json)
    .bind(&after_json)
    .bind(&note)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    tx.commit()
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?;

    let entity = fetch_entity(&tenant.pool, &id)
        .await?
        .ok_or(UnderstandingError::NotFound)?;
    Ok(Json(CorrectUnderstandingResponse { entity }))
}

pub async fn handle_forget(
    State(state): State<UnderstandingState>,
    Json(req): Json<ForgetUnderstandingRequest>,
) -> Result<Json<ForgetUnderstandingResponse>, UnderstandingError> {
    let user_id = validate_user_id(&req.user_id)?;
    let id = sanitize_id(&req.id);
    if id.is_empty() {
        return Err(UnderstandingError::BadRequest("id is required".to_owned()));
    }
    let store = state.store.as_ref().ok_or(UnderstandingError::NoStore)?;
    let tenant = store.tenant(&user_id).await?;
    let current = fetch_entity(&tenant.pool, &id)
        .await?
        .ok_or(UnderstandingError::NotFound)?;
    let now = now_unix();
    let reason = req
        .reason
        .as_deref()
        .map(|s| sanitize_text(s, 1_000))
        .unwrap_or_default();
    let before_json = entity_to_value(&current).to_string();
    let mut after = current.clone();
    after.status = "deleted".to_owned();
    after.deleted_at_unix = Some(now);
    after.delete_reason = if reason.is_empty() {
        None
    } else {
        Some(reason.clone())
    };
    after.updated_at_unix = now;
    let after_json = entity_to_value(&after).to_string();

    let mut tx = tenant
        .pool
        .begin()
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    let result = sqlx::query(
        r"UPDATE understanding_entity
          SET status = 'deleted', deleted_at_unix = ?, delete_reason = ?, updated_at_unix = ?
          WHERE id = ?",
    )
    .bind(now)
    .bind(if reason.is_empty() {
        None
    } else {
        Some(reason.as_str())
    })
    .bind(now)
    .bind(&id)
    .execute(&mut *tx)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    if result.rows_affected() == 0 {
        return Err(UnderstandingError::NotFound);
    }
    sqlx::query(
        r"INSERT INTO understanding_correction
            (id, entity_id, correction_type, before_json, after_json, note, created_at_unix)
          VALUES (?, ?, 'delete', ?, ?, ?, ?)",
    )
    .bind(format!("corr_{}", Uuid::new_v4()))
    .bind(&id)
    .bind(&before_json)
    .bind(&after_json)
    .bind(&reason)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    tx.commit()
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    Ok(Json(ForgetUnderstandingResponse { ok: true }))
}

pub async fn handle_corrections(
    State(state): State<UnderstandingState>,
    Json(req): Json<CorrectionsRequest>,
) -> Result<Json<CorrectionsResponse>, UnderstandingError> {
    let user_id = validate_user_id(&req.user_id)?;
    let id = sanitize_id(&req.id);
    if id.is_empty() {
        return Err(UnderstandingError::BadRequest("id is required".to_owned()));
    }
    let store = state.store.as_ref().ok_or(UnderstandingError::NoStore)?;
    let tenant = store.tenant(&user_id).await?;
    let limit = req.limit.clamp(1, 100) as i64;
    let rows = sqlx::query(
        r"SELECT id, entity_id, correction_type, before_json, after_json, note, created_at_unix
          FROM understanding_correction
          WHERE entity_id = ?
          ORDER BY created_at_unix DESC
          LIMIT ?",
    )
    .bind(&id)
    .bind(limit)
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    Ok(Json(CorrectionsResponse {
        corrections: rows.into_iter().map(row_to_correction).collect(),
    }))
}

pub async fn handle_hydrate(
    State(state): State<UnderstandingState>,
    Json(req): Json<HydrateUnderstandingRequest>,
) -> Result<Json<HydrateUnderstandingResponse>, UnderstandingError> {
    let user_id = validate_user_id(&req.user_id)?;
    let store = state.store.as_ref().ok_or(UnderstandingError::NoStore)?;
    let tenant = store.tenant(&user_id).await?;
    let limit = req.limit.clamp(1, 300) as i64;
    let cutoff = now_unix().saturating_sub(req.recent_days.clamp(1, 365) * 86_400);
    let rows = sqlx::query(
        r"SELECT id, thread_id, subject, body_preview, from_address, from_domain,
                 is_outbound, unread, is_bulk, received_at_unix, sent_at_unix
          FROM message_envelope
          WHERE (received_at_unix >= ? OR sent_at_unix >= ?)
            AND (subject <> '' OR body_preview <> '')
          ORDER BY MAX(received_at_unix, sent_at_unix) DESC
          LIMIT ?",
    )
    .bind(cutoff)
    .bind(cutoff)
    .bind(limit)
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;

    let mut drafts = Vec::new();
    let mut seen_relationships = std::collections::HashSet::new();
    for row in rows {
        let id: String = row.get("id");
        let thread_id: String = row.get("thread_id");
        let subject: String = row.get("subject");
        let body_preview: String = row.get("body_preview");
        let from_address: String = row.get("from_address");
        let from_domain: String = row.get("from_domain");
        let is_outbound: i64 = row.get("is_outbound");
        let unread: i64 = row.get("unread");
        let is_bulk: i64 = row.get("is_bulk");
        let received_at: i64 = row.get("received_at_unix");
        let sent_at: i64 = row.get("sent_at_unix");
        let last_seen = received_at.max(sent_at);
        let text = format!("{subject} {body_preview}").to_ascii_lowercase();
        let citation = serde_json::json!({
            "message_id": id,
            "thread_id": thread_id,
            "subject": subject,
            "from": from_address,
        });

        if is_outbound == 0 && is_bulk == 0 && !from_address.trim().is_empty() {
            let addr = from_address.trim().to_ascii_lowercase();
            if seen_relationships.insert(addr.clone()) {
                drafts.push(EntityDraft {
                    id: stable_id("rel", &addr),
                    entity_type: "relationship_profile",
                    subject_key: addr.clone(),
                    title: display_from_address(&addr),
                    body: format!(
                        "Recent cached mail from {addr}. Treat as inferred context until the user confirms it."
                    ),
                    attributes_json: serde_json::json!({
                        "from_domain": from_domain,
                        "unread": unread != 0,
                        "source": "mail_cache_hydration",
                    }),
                    source_message_id: Some(id.clone()),
                    source_thread_id: Some(thread_id.clone()),
                    citations: vec![citation.clone()],
                    provenance_json: serde_json::json!({
                        "extractor": "deterministic_mail_hydrator",
                        "reason": "recent inbound non-bulk mail",
                    }),
                    confidence: 0.58,
                    last_seen_unix: last_seen,
                });
            }
        }

        if is_outbound != 0 {
            if let Some(phrase) = first_match(&text, PROMISE_PHRASES) {
                drafts.push(EntityDraft::from_signal(
                    "commitment",
                    "commit",
                    &id,
                    &thread_id,
                    "Possible outbound promise",
                    "An outbound cached message contains commitment language.",
                    phrase,
                    citation.clone(),
                    last_seen,
                    0.66,
                ));
            }
        }
        if is_bulk == 0 {
            if let Some(phrase) = first_match(&text, DECISION_PHRASES) {
                drafts.push(EntityDraft::from_signal(
                    "decision",
                    "decision",
                    &id,
                    &thread_id,
                    "Decision or approval signal",
                    "A cached message appears to mention a decision or approval.",
                    phrase,
                    citation.clone(),
                    last_seen,
                    0.62,
                ));
            }
            if let Some(phrase) = first_match(&text, OPPORTUNITY_PHRASES) {
                drafts.push(EntityDraft::from_signal(
                    "opportunity",
                    "opp",
                    &id,
                    &thread_id,
                    "Opportunity signal",
                    "A cached message may relate to a deal, intro, press, role, funding, or proposal.",
                    phrase,
                    citation.clone(),
                    last_seen,
                    0.64,
                ));
            }
            if let Some(phrase) = first_match(&text, PROJECT_PHRASES) {
                drafts.push(EntityDraft::from_signal(
                    "project",
                    "project",
                    &id,
                    &thread_id,
                    "Project signal",
                    "A cached message contains project-like language that may deserve clustering.",
                    phrase,
                    citation,
                    last_seen,
                    0.55,
                ));
            }
        }
    }

    let mut entities = Vec::new();
    for draft in drafts {
        upsert_draft(&tenant.pool, &draft).await?;
        if let Some(entity) = fetch_entity(&tenant.pool, &draft.id).await? {
            entities.push(entity);
        }
    }
    Ok(Json(HydrateUnderstandingResponse {
        written: entities.len(),
        entities,
    }))
}

async fn fetch_entity(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<UnderstandingEntity>, UnderstandingError> {
    let row = sqlx::query(
        r"SELECT id, entity_type, subject_key, title, body, attributes_json,
                 source_message_id, source_thread_id, citations_json, provenance_json,
                 confidence, status, correction_of_id, corrected_by, created_at_unix,
                 updated_at_unix, last_seen_unix, deleted_at_unix, delete_reason
          FROM understanding_entity
          WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    Ok(row.map(row_to_entity))
}

pub async fn export_rows(store: &Store, user_id: &str) -> Result<Vec<Value>, UnderstandingError> {
    let tenant = store.tenant(user_id).await?;
    let entity_rows = sqlx::query(
        r"SELECT id, entity_type, subject_key, title, body, attributes_json,
                 source_message_id, source_thread_id, citations_json, provenance_json,
                 confidence, status, correction_of_id, corrected_by, created_at_unix,
                 updated_at_unix, last_seen_unix, deleted_at_unix, delete_reason
          FROM understanding_entity
          ORDER BY updated_at_unix DESC",
    )
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;

    let correction_rows = sqlx::query(
        r"SELECT id, entity_id, correction_type, before_json, after_json, note, created_at_unix
          FROM understanding_correction
          ORDER BY created_at_unix DESC",
    )
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;

    let mut out = Vec::with_capacity(entity_rows.len() + correction_rows.len());
    out.extend(
        entity_rows
            .into_iter()
            .map(row_to_entity)
            .filter_map(|e| serde_json::to_value(e).ok())
            .map(|record| serde_json::json!({"kind": "understanding_entity", "record": record})),
    );
    out.extend(
        correction_rows
            .into_iter()
            .map(row_to_correction)
            .filter_map(|c| serde_json::to_value(c).ok())
            .map(
                |record| serde_json::json!({"kind": "understanding_correction", "record": record}),
            ),
    );
    Ok(out)
}

pub async fn hard_delete_user(store: &Store, user_id: &str) -> Result<u64, UnderstandingError> {
    let tenant = store.tenant(user_id).await?;
    let mut tx = tenant
        .pool
        .begin()
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    let corrections = sqlx::query("DELETE FROM understanding_correction")
        .execute(&mut *tx)
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?
        .rows_affected();
    let entities = sqlx::query("DELETE FROM understanding_entity")
        .execute(&mut *tx)
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?
        .rows_affected();
    tx.commit()
        .await
        .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    Ok(entities + corrections)
}

fn row_to_entity(row: sqlx::sqlite::SqliteRow) -> UnderstandingEntity {
    let attributes: String = row.get("attributes_json");
    let citations: String = row.get("citations_json");
    let provenance: String = row.get("provenance_json");
    UnderstandingEntity {
        id: row.get("id"),
        entity_type: row.get("entity_type"),
        subject_key: row.get("subject_key"),
        title: row.get("title"),
        body: row.get("body"),
        attributes_json: serde_json::from_str(&attributes).unwrap_or_else(|_| empty_object()),
        source_message_id: row.get("source_message_id"),
        source_thread_id: row.get("source_thread_id"),
        citations: serde_json::from_str(&citations).unwrap_or_default(),
        provenance_json: serde_json::from_str(&provenance).unwrap_or_else(|_| empty_object()),
        confidence: row.get("confidence"),
        status: row.get("status"),
        correction_of_id: row.get("correction_of_id"),
        corrected_by: row.get("corrected_by"),
        created_at_unix: row.get("created_at_unix"),
        updated_at_unix: row.get("updated_at_unix"),
        last_seen_unix: row.get("last_seen_unix"),
        deleted_at_unix: row.get("deleted_at_unix"),
        delete_reason: row.get("delete_reason"),
    }
}

fn row_to_correction(row: sqlx::sqlite::SqliteRow) -> UnderstandingCorrection {
    let before: String = row.get("before_json");
    let after: String = row.get("after_json");
    UnderstandingCorrection {
        id: row.get("id"),
        entity_id: row.get("entity_id"),
        correction_type: row.get("correction_type"),
        before_json: serde_json::from_str(&before).unwrap_or_else(|_| empty_object()),
        after_json: serde_json::from_str(&after).unwrap_or_else(|_| empty_object()),
        note: row.get("note"),
        created_at_unix: row.get("created_at_unix"),
    }
}

fn entity_to_value(entity: &UnderstandingEntity) -> Value {
    serde_json::to_value(entity).unwrap_or_else(|_| empty_object())
}

struct EntityDraft {
    id: String,
    entity_type: &'static str,
    subject_key: String,
    title: String,
    body: String,
    attributes_json: Value,
    source_message_id: Option<String>,
    source_thread_id: Option<String>,
    citations: Vec<Value>,
    provenance_json: Value,
    confidence: f64,
    last_seen_unix: i64,
}

impl EntityDraft {
    fn from_signal(
        entity_type: &'static str,
        id_prefix: &str,
        message_id: &str,
        thread_id: &str,
        title: &str,
        body: &str,
        matched_phrase: &str,
        citation: Value,
        last_seen_unix: i64,
        confidence: f64,
    ) -> Self {
        Self {
            id: stable_id(id_prefix, &format!("{message_id}:{matched_phrase}")),
            entity_type,
            subject_key: thread_id.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            attributes_json: serde_json::json!({
                "matched_phrase": matched_phrase,
                "source": "mail_cache_hydration",
            }),
            source_message_id: Some(message_id.to_owned()),
            source_thread_id: Some(thread_id.to_owned()),
            citations: vec![citation],
            provenance_json: serde_json::json!({
                "extractor": "deterministic_mail_hydrator",
                "matched_phrase": matched_phrase,
            }),
            confidence,
            last_seen_unix,
        }
    }
}

async fn upsert_draft(pool: &SqlitePool, draft: &EntityDraft) -> Result<(), UnderstandingError> {
    let now = now_unix();
    let attributes_json = draft.attributes_json.to_string();
    let citations_json = serde_json::to_string(&draft.citations)
        .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    let provenance_json = draft.provenance_json.to_string();
    sqlx::query(
        r"INSERT INTO understanding_entity
            (id, entity_type, subject_key, title, body, attributes_json,
             source_message_id, source_thread_id, citations_json, provenance_json,
             confidence, status, created_at_unix, updated_at_unix, last_seen_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'active', ?, ?, ?)
          ON CONFLICT(id) DO UPDATE SET
            title             = excluded.title,
            body              = excluded.body,
            attributes_json   = excluded.attributes_json,
            source_message_id = excluded.source_message_id,
            source_thread_id  = excluded.source_thread_id,
            citations_json    = excluded.citations_json,
            provenance_json   = excluded.provenance_json,
            confidence        = excluded.confidence,
            updated_at_unix   = excluded.updated_at_unix,
            last_seen_unix    = excluded.last_seen_unix",
    )
    .bind(&draft.id)
    .bind(draft.entity_type)
    .bind(&draft.subject_key)
    .bind(&draft.title)
    .bind(&draft.body)
    .bind(&attributes_json)
    .bind(&draft.source_message_id)
    .bind(&draft.source_thread_id)
    .bind(&citations_json)
    .bind(&provenance_json)
    .bind(draft.confidence)
    .bind(now)
    .bind(now)
    .bind(draft.last_seen_unix)
    .execute(pool)
    .await
    .map_err(|e| UnderstandingError::Db(e.to_string()))?;
    Ok(())
}

fn validate_user_id(user_id: &str) -> Result<String, UnderstandingError> {
    let id = sanitize_text(user_id, 240);
    if id.is_empty() {
        return Err(UnderstandingError::BadRequest(
            "user_id is required".to_owned(),
        ));
    }
    Ok(id)
}

fn normalize_entity_type(raw: &str) -> Result<String, UnderstandingError> {
    let compact = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .flat_map(|c| c.to_lowercase())
        .collect::<String>();
    let normalized = match compact.as_str() {
        "user" | "userprofile" => "user_profile",
        "relationship" | "person" | "contact" | "relationshipprofile" => "relationship_profile",
        "organization" | "org" | "company" | "organizationprofile" => "organization_profile",
        "project" => "project",
        "commitment" | "promise" | "openloop" => "commitment",
        "preference" => "preference",
        "tone" | "toneprofile" => "tone_profile",
        "opportunity" => "opportunity",
        "decision" => "decision",
        "memory" | "fact" | "memoryfact" => "memory_fact",
        _ => {
            return Err(UnderstandingError::BadRequest(format!(
                "unsupported entity_type: {raw}"
            )))
        }
    };
    Ok(normalized.to_owned())
}

fn validate_confidence(confidence: f64) -> Result<f64, UnderstandingError> {
    if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
        return Err(UnderstandingError::BadRequest(
            "confidence must be between 0 and 1".to_owned(),
        ));
    }
    Ok(confidence)
}

fn first_match<'a>(text: &str, phrases: &'a [&'a str]) -> Option<&'a str> {
    phrases.iter().copied().find(|phrase| text.contains(phrase))
}

fn stable_id(prefix: &str, key: &str) -> String {
    let hash = blake3::hash(key.as_bytes()).to_hex().to_string();
    format!("{prefix}_{}", &hash[..24])
}

fn display_from_address(addr: &str) -> String {
    let local = addr.split('@').next().unwrap_or(addr);
    let local = local.split('+').next().unwrap_or(local);
    let label = local
        .split(['.', '_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if label.is_empty() {
        "Unknown contact".to_owned()
    } else {
        label
    }
}

fn sanitize_id(raw: &str) -> String {
    raw.trim()
        .chars()
        .take(240)
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
        .collect()
}

fn sanitize_text(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .take(max_chars)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

const PROMISE_PHRASES: &[&str] = &[
    "i will",
    "i'll",
    "i can send",
    "i can share",
    "i can get",
    "i will send",
    "i will follow",
    "i will review",
    "i will get",
    "i owe you",
];

const DECISION_PHRASES: &[&str] = &[
    "approved",
    "approval",
    "confirmed",
    "decided",
    "decision",
    "we agreed",
    "we decided",
    "let's proceed",
    "go ahead",
    "green light",
    "signed off",
];

const OPPORTUNITY_PHRASES: &[&str] = &[
    "opportunity",
    "proposal",
    "partnership",
    "funding",
    "grant",
    "interview",
    "offer",
    "invite",
    "intro",
    "application",
    "contract",
    "sponsor",
    "press",
];

const PROJECT_PHRASES: &[&str] = &[
    "roadmap",
    "launch",
    "migration",
    "renewal",
    "implementation",
    "integration",
    "rollout",
    "proposal",
    "contract",
    "planning",
];

impl axum::extract::FromRef<crate::app::AppState> for UnderstandingState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        Self {
            store: s.mail_sync.store.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use mezaam_store::StoreConfig;
    use serde_json::json;

    async fn test_store() -> Store {
        let data_dir =
            std::env::temp_dir().join(format!("mezaam-understanding-{}", Uuid::new_v4()));
        Store::open(StoreConfig {
            data_dir,
            tenant_cache_cap: 8,
            pool_max_conns: 1,
        })
        .await
        .expect("open store")
    }

    async fn seed_message(
        store: &Store,
        user_id: &str,
        id: &str,
        thread_id: &str,
        subject: &str,
        body_preview: &str,
        from_address: &str,
        is_outbound: bool,
    ) {
        let tenant = store.tenant(user_id).await.expect("tenant");
        let now = now_unix();
        let from_domain = from_address
            .rsplit_once('@')
            .map(|(_, domain)| domain)
            .unwrap_or_default();
        sqlx::query(
            r"INSERT INTO message_envelope
                (id, account_id, thread_id, message_uid, subject, body_preview,
                 from_address, from_domain, is_outbound, sent_at_unix,
                 received_at_unix, server_seq, updated_at_unix)
              VALUES (?, 'acc-test', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(thread_id)
        .bind(format!("uid-{id}"))
        .bind(subject)
        .bind(body_preview)
        .bind(from_address)
        .bind(from_domain)
        .bind(if is_outbound { 1_i64 } else { 0_i64 })
        .bind(now)
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&tenant.pool)
        .await
        .expect("insert message");
    }

    #[tokio::test]
    async fn upsert_and_list_roundtrip_with_provenance() {
        let store = test_store().await;
        let user_id = format!("user-{}", Uuid::new_v4());
        let response = handle_upsert(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(UpsertUnderstandingRequest {
                user_id: user_id.clone(),
                id: None,
                entity_type: "RelationshipProfile".to_owned(),
                subject_key: "sarah@acme.com".to_owned(),
                title: "Sarah from Acme".to_owned(),
                body: "Owns the renewal and prefers concise replies.".to_owned(),
                attributes_json: json!({"role": "buyer"}),
                source_message_id: None,
                source_thread_id: Some("thread-acme".to_owned()),
                citations: vec![json!({"thread_id": "thread-acme", "quote": "renewal"})],
                provenance_json: json!({"extractor": "test"}),
                confidence: Some(0.82),
                last_seen_unix: Some(123),
            }),
        )
        .await
        .expect("upsert ok")
        .0;

        assert_eq!(response.entity.entity_type, "relationship_profile");
        assert_eq!(response.entity.confidence, 0.82);

        let listed = handle_list(
            State(UnderstandingState { store: Some(store) }),
            Json(ListUnderstandingRequest {
                user_id,
                entity_type: Some("relationship_profile".to_owned()),
                subject_key: Some("sarah@acme.com".to_owned()),
                include_deleted: false,
                limit: 10,
            }),
        )
        .await
        .expect("list ok")
        .0;

        assert_eq!(listed.entities.len(), 1);
        assert_eq!(listed.entities[0].title, "Sarah from Acme");
        assert_eq!(listed.entities[0].citations.len(), 1);
    }

    #[tokio::test]
    async fn correction_records_history_and_updates_fact() {
        let store = test_store().await;
        let user_id = format!("user-{}", Uuid::new_v4());
        let entity = handle_upsert(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(UpsertUnderstandingRequest {
                user_id: user_id.clone(),
                id: Some("fact_1".to_owned()),
                entity_type: "memory_fact".to_owned(),
                subject_key: "me".to_owned(),
                title: "Old title".to_owned(),
                body: "Draft long replies.".to_owned(),
                attributes_json: json!({}),
                source_message_id: None,
                source_thread_id: None,
                citations: vec![],
                provenance_json: json!({}),
                confidence: Some(0.6),
                last_seen_unix: None,
            }),
        )
        .await
        .expect("upsert ok")
        .0
        .entity;

        let corrected = handle_correct(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(CorrectUnderstandingRequest {
                user_id: user_id.clone(),
                id: entity.id.clone(),
                title: Some("Email style".to_owned()),
                body: Some("Draft concise, direct replies.".to_owned()),
                attributes_json: Some(json!({"style": "concise"})),
                citations: None,
                provenance_json: None,
                confidence: Some(0.95),
                corrected_by: Some("user".to_owned()),
                note: Some("User corrected preference".to_owned()),
            }),
        )
        .await
        .expect("correct ok")
        .0
        .entity;

        assert_eq!(corrected.title, "Email style");
        assert_eq!(corrected.confidence, 0.95);
        assert_eq!(corrected.corrected_by.as_deref(), Some("user"));

        let tenant = store.tenant(&user_id).await.expect("tenant");
        let corrections: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM understanding_correction WHERE entity_id = ?")
                .bind(&entity.id)
                .fetch_one(&tenant.pool)
                .await
                .expect("count corrections");
        assert_eq!(corrections.0, 1);

        let correction_list = handle_corrections(
            State(UnderstandingState { store: Some(store) }),
            Json(CorrectionsRequest {
                user_id,
                id: entity.id,
                limit: 10,
            }),
        )
        .await
        .expect("corrections ok")
        .0;
        assert_eq!(correction_list.corrections.len(), 1);
        assert_eq!(correction_list.corrections[0].correction_type, "edit");
    }

    #[tokio::test]
    async fn forget_soft_deletes_and_default_list_excludes() {
        let store = test_store().await;
        let user_id = format!("user-{}", Uuid::new_v4());
        let entity = handle_upsert(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(UpsertUnderstandingRequest {
                user_id: user_id.clone(),
                id: Some("commitment_1".to_owned()),
                entity_type: "commitment".to_owned(),
                subject_key: "acme".to_owned(),
                title: "Send renewal doc".to_owned(),
                body: "Need to send the renewal doc to Sarah.".to_owned(),
                attributes_json: json!({"due": "soon"}),
                source_message_id: None,
                source_thread_id: None,
                citations: vec![],
                provenance_json: json!({}),
                confidence: Some(0.7),
                last_seen_unix: None,
            }),
        )
        .await
        .expect("upsert ok")
        .0
        .entity;

        let forgotten = handle_forget(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(ForgetUnderstandingRequest {
                user_id: user_id.clone(),
                id: entity.id.clone(),
                reason: Some("No longer true".to_owned()),
            }),
        )
        .await
        .expect("forget ok")
        .0;
        assert!(forgotten.ok);

        let active = handle_list(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(ListUnderstandingRequest {
                user_id: user_id.clone(),
                entity_type: Some("commitment".to_owned()),
                subject_key: None,
                include_deleted: false,
                limit: 10,
            }),
        )
        .await
        .expect("list active")
        .0;
        assert!(active.entities.is_empty());

        let all = handle_list(
            State(UnderstandingState { store: Some(store) }),
            Json(ListUnderstandingRequest {
                user_id,
                entity_type: Some("commitment".to_owned()),
                subject_key: None,
                include_deleted: true,
                limit: 10,
            }),
        )
        .await
        .expect("list all")
        .0;
        assert_eq!(all.entities.len(), 1);
        assert_eq!(all.entities[0].status, "deleted");
    }

    #[tokio::test]
    async fn invalid_entity_type_is_rejected() {
        let err = handle_upsert(
            State(UnderstandingState { store: None }),
            Json(UpsertUnderstandingRequest {
                user_id: "user-1".to_owned(),
                id: None,
                entity_type: "spaceship".to_owned(),
                subject_key: String::new(),
                title: String::new(),
                body: String::new(),
                attributes_json: json!({}),
                source_message_id: None,
                source_thread_id: None,
                citations: vec![],
                provenance_json: json!({}),
                confidence: None,
                last_seen_unix: None,
            }),
        )
        .await
        .expect_err("bad entity type");
        assert!(matches!(err, UnderstandingError::BadRequest(_)));
    }

    #[tokio::test]
    async fn hydrate_writes_cited_entities_from_cached_mail() {
        let store = test_store().await;
        let user_id = format!("user-{}", Uuid::new_v4());
        seed_message(
            &store,
            &user_id,
            "m-in",
            "t-in",
            "Acme renewal proposal",
            "Can you review the proposal before Friday?",
            "sarah@acme.com",
            false,
        )
        .await;
        seed_message(
            &store,
            &user_id,
            "m-out",
            "t-out",
            "Roadmap follow-up",
            "I will send the roadmap update tomorrow.",
            "me@example.com",
            true,
        )
        .await;

        let hydrated = handle_hydrate(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(HydrateUnderstandingRequest {
                user_id: user_id.clone(),
                limit: 20,
                recent_days: 30,
            }),
        )
        .await
        .expect("hydrate ok")
        .0;

        assert!(hydrated.written >= 2);
        assert!(hydrated
            .entities
            .iter()
            .any(|e| e.entity_type == "relationship_profile" && e.subject_key == "sarah@acme.com"));
        assert!(hydrated
            .entities
            .iter()
            .any(|e| e.entity_type == "commitment"
                && e.citations
                    .iter()
                    .any(|c| c.get("message_id").and_then(Value::as_str) == Some("m-out"))));
    }

    #[tokio::test]
    async fn export_and_hard_delete_cover_understanding_rows() {
        let store = test_store().await;
        let user_id = format!("user-{}", Uuid::new_v4());
        let entity = handle_upsert(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(UpsertUnderstandingRequest {
                user_id: user_id.clone(),
                id: Some("fact_export".to_owned()),
                entity_type: "memory_fact".to_owned(),
                subject_key: "me".to_owned(),
                title: "Export me".to_owned(),
                body: "Exportable durable fact.".to_owned(),
                attributes_json: json!({}),
                source_message_id: None,
                source_thread_id: None,
                citations: vec![],
                provenance_json: json!({}),
                confidence: Some(0.8),
                last_seen_unix: None,
            }),
        )
        .await
        .expect("upsert ok")
        .0
        .entity;
        let _ = handle_correct(
            State(UnderstandingState {
                store: Some(store.clone()),
            }),
            Json(CorrectUnderstandingRequest {
                user_id: user_id.clone(),
                id: entity.id.clone(),
                title: Some("Export me corrected".to_owned()),
                body: None,
                attributes_json: None,
                citations: None,
                provenance_json: None,
                confidence: None,
                corrected_by: None,
                note: Some("history matters".to_owned()),
            }),
        )
        .await
        .expect("correct ok");

        let rows = export_rows(&store, &user_id).await.expect("export rows");
        assert!(rows.iter().any(|r| r["kind"] == "understanding_entity"));
        assert!(rows.iter().any(|r| r["kind"] == "understanding_correction"));

        let deleted = hard_delete_user(&store, &user_id).await.expect("delete");
        assert!(deleted >= 2);
        assert!(export_rows(&store, &user_id)
            .await
            .expect("empty export")
            .is_empty());
    }
}
