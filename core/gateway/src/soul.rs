//! `/v1/soul/*` backed by tenant SQLite understanding rows.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_mailmap::{
    AccountId, CommunicationStyle, CommunicationTheme, ContactDirection, IdentitySummary,
    RelationshipSummary, RelationshipType, ResponseSpeed, SoulProfile,
};
use mezaam_proto::UserId;
use mezaam_store::{now_unix, Store};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use thiserror::Error;

#[derive(Clone)]
pub struct SoulState {
    pub store: Option<Store>,
}

#[derive(Debug, Error)]
pub enum SoulError {
    #[error("persistence not configured")]
    NoStore,
    #[error("soul profile not found")]
    NotFound,
    #[error("insufficient signal (need relationship, preference, tone, or profile facts)")]
    InsufficientSignal,
    #[error("db: {0}")]
    Db(String),
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
}

impl axum::response::IntoResponse for SoulError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::InsufficientSignal => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Db(_) | Self::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(serde_json::json!({ "error": self.to_string() })),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct SoulRefreshRequest {
    pub user_id: UserId,
    pub account_id: Option<AccountId>,
}

#[derive(Debug, Serialize)]
pub struct SoulRefreshResponse {
    pub status: SoulRefreshStatus,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SoulRefreshStatus {
    Refreshed,
    InsufficientSignal,
    InProgress,
}

pub async fn handle_soul_refresh(
    State(state): State<SoulState>,
    Json(req): Json<SoulRefreshRequest>,
) -> Result<Json<SoulRefreshResponse>, SoulError> {
    let store = state.store.as_ref().ok_or(SoulError::NoStore)?;
    let tenant = store.tenant(&req.user_id.to_string()).await?;
    let profile = build_soul_profile(&tenant.pool, req.user_id, req.account_id).await?;
    sqlx::query(
        r"INSERT INTO cached_doc (kind, version, markdown, generated_at_unix, inputs_hash)
          VALUES ('soul', ?, ?, ?, ?)",
    )
    .bind(profile.version as i64)
    .bind(serde_json::to_string(&profile).unwrap_or_else(|_| "{}".into()))
    .bind(now_unix())
    .bind(format!("soul-{}", profile.refreshed_at_unix))
    .execute(&tenant.pool)
    .await
    .map_err(|e| SoulError::Db(e.to_string()))?;
    Ok(Json(SoulRefreshResponse {
        status: SoulRefreshStatus::Refreshed,
    }))
}

#[derive(Debug, Deserialize)]
pub struct SoulGetRequest {
    pub user_id: UserId,
    pub account_id: AccountId,
}

pub async fn handle_soul_get(
    State(state): State<SoulState>,
    Json(req): Json<SoulGetRequest>,
) -> Result<Json<SoulProfile>, SoulError> {
    let store = state.store.as_ref().ok_or(SoulError::NoStore)?;
    let tenant = store.tenant(&req.user_id.to_string()).await?;
    if let Some(row) = sqlx::query(
        "SELECT markdown FROM cached_doc WHERE kind = 'soul' ORDER BY version DESC LIMIT 1",
    )
    .fetch_optional(&tenant.pool)
    .await
    .map_err(|e| SoulError::Db(e.to_string()))?
    {
        let raw: String = row.get("markdown");
        if let Ok(profile) = serde_json::from_str::<SoulProfile>(&raw) {
            return Ok(Json(profile));
        }
    }
    Ok(Json(
        build_soul_profile(&tenant.pool, req.user_id, Some(req.account_id)).await?,
    ))
}

async fn build_soul_profile(
    pool: &sqlx::SqlitePool,
    user_id: UserId,
    account_id: Option<AccountId>,
) -> Result<SoulProfile, SoulError> {
    let rows = sqlx::query(
        r"SELECT entity_type, subject_key, title, body, attributes_json, confidence, last_seen_unix
          FROM understanding_entity
          WHERE status = 'active'
            AND entity_type IN ('user_profile', 'relationship_profile', 'preference', 'tone_profile', 'memory_fact')
          ORDER BY last_seen_unix DESC
          LIMIT 80",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| SoulError::Db(e.to_string()))?;
    if rows.is_empty() {
        return Err(SoulError::InsufficientSignal);
    }
    let account_id = account_id.unwrap_or_default();
    let mut identity = IdentitySummary::default();
    let mut inbound = Vec::new();
    let mut relationships = Vec::new();
    for row in rows {
        let entity_type: String = row.get("entity_type");
        let subject_key: String = row.get("subject_key");
        let title: String = row.get("title");
        let body: String = row.get("body");
        let confidence: f64 = row.get("confidence");
        match entity_type.as_str() {
            "user_profile" => {
                identity.role_hint = non_empty(title).or_else(|| non_empty(body.clone()));
            }
            "tone_profile" | "preference" => {
                identity.communication_style = CommunicationStyle::Conversational;
                identity.signature_phrase = non_empty(body.clone());
            }
            "relationship_profile" => {
                relationships.push(RelationshipSummary {
                    contact_id: subject_key.clone(),
                    contact_label: non_empty(title.clone()).unwrap_or(subject_key),
                    relationship_type: RelationshipType::KeyContact,
                    direction: ContactDirection::Mutual,
                    recurring_topics: non_empty(body.clone()).into_iter().collect(),
                    closeness: confidence.clamp(0.0, 1.0) as f32,
                    characterisation: if body.trim().is_empty() { title } else { body },
                });
            }
            "memory_fact" => inbound.push(CommunicationTheme {
                label: if title.trim().is_empty() {
                    "Saved memory".into()
                } else {
                    title
                },
                fraction: confidence.clamp(0.05, 1.0) as f32,
                examples: non_empty(body).into_iter().collect(),
            }),
            _ => {}
        }
    }
    if relationships.is_empty() && inbound.is_empty() && identity.role_hint.is_none() {
        return Err(SoulError::InsufficientSignal);
    }
    Ok(SoulProfile {
        user_id,
        account_id,
        identity: IdentitySummary {
            communication_style: identity.communication_style,
            response_speed: ResponseSpeed::Unknown,
            ..identity
        },
        outreach_patterns: Vec::new(),
        inbound_patterns: inbound,
        relationships,
        version: now_unix().max(1) as u32,
        refreshed_at_unix: now_unix(),
    })
}

fn non_empty(s: String) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(240).collect())
    }
}

impl axum::extract::FromRef<crate::app::AppState> for SoulState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        Self {
            store: s.mail_sync.store.clone(),
        }
    }
}
