//! Mail Memory Map + proactive suggestion gateway handlers backed by tenant SQLite.

use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::sync::Arc;

use mezaam_mailmap::{
    render,
    types::{
        AccountId, ContactState, FollowUpNeeded, InboxCareerSignal, InboxHealth, MailMemoryMap,
        PendingThread, Urgency,
    },
};
use mezaam_proactive::{
    engine::{self, EngineError, ProactiveLlm},
    types::{ProactiveSuggestion, SuggestionId, SuggestionStatus},
};
use mezaam_proto::UserId;

#[derive(Clone)]
pub struct MailmapState {
    pub proactive_llm: Arc<dyn ProactiveLlm>,
    pub store: Option<mezaam_store::Store>,
}

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub user_id: UserId,
    pub account_id: AccountId,
    pub account_label: String,
}

#[derive(Debug, Serialize)]
pub struct RefreshResponse {
    pub map: MailMemoryMap,
    pub rendered_preview: String,
}

pub async fn handle_refresh(
    State(state): State<MailmapState>,
    Json(req): Json<RefreshRequest>,
) -> Result<Json<RefreshResponse>, MailmapError> {
    let now = unix_now();
    let map =
        build_map_from_sqlite(&state, req.user_id, req.account_id, &req.account_label, now).await?;
    let rendered_preview = render(&map, now);
    cache_map(&state, &map, &rendered_preview).await?;
    Ok(Json(RefreshResponse {
        map,
        rendered_preview,
    }))
}

#[derive(Debug, Deserialize)]
pub struct TickRequest {
    pub user_id: UserId,
    pub account_id: AccountId,
}

#[derive(Debug, Serialize)]
pub struct TickResponse {
    pub suggestion_count: usize,
    pub suggestions: Vec<ProactiveSuggestion>,
}

pub async fn handle_tick(
    State(state): State<MailmapState>,
    Json(req): Json<TickRequest>,
) -> Result<Json<TickResponse>, MailmapError> {
    let now = unix_now();
    let map = load_cached_map(&state, req.user_id, req.account_id)
        .await?
        .unwrap_or(build_map_from_sqlite(&state, req.user_id, req.account_id, "work", now).await?);
    let suggestions = engine::tick(
        req.user_id,
        req.account_id,
        &map,
        state.proactive_llm.as_ref(),
        now,
    )
    .await;
    persist_suggestions(&state, &suggestions).await?;
    Ok(Json(TickResponse {
        suggestion_count: suggestions.len(),
        suggestions,
    }))
}

#[derive(Debug, Deserialize)]
pub struct SuggestionsRequest {
    pub user_id: UserId,
    pub account_id: AccountId,
}

#[derive(Debug, Serialize)]
pub struct SuggestionsResponse {
    pub suggestions: Vec<ProactiveSuggestion>,
}

pub async fn handle_suggestions(
    State(state): State<MailmapState>,
    Json(req): Json<SuggestionsRequest>,
) -> Result<Json<SuggestionsResponse>, MailmapError> {
    Ok(Json(SuggestionsResponse {
        suggestions: load_suggestions(&state, req.user_id, req.account_id).await?,
    }))
}

#[derive(Debug, Serialize)]
pub struct ActResponse {
    pub suggestion_id: SuggestionId,
    pub status: SuggestionStatus,
    pub draft_scaffold: Option<String>,
}

pub async fn handle_act(
    State(state): State<MailmapState>,
    Path(id): Path<uuid::Uuid>,
) -> Result<Json<ActResponse>, MailmapError> {
    update_suggestion_status(&state, id, "drafting").await?;
    Ok(Json(ActResponse {
        suggestion_id: SuggestionId(id),
        status: SuggestionStatus::Drafting,
        draft_scaffold: load_suggestion_scaffold(&state, id).await?,
    }))
}

#[derive(Debug, Serialize)]
pub struct DismissResponse {
    pub suggestion_id: SuggestionId,
    pub status: SuggestionStatus,
}

pub async fn handle_dismiss(
    State(state): State<MailmapState>,
    Path(id): Path<uuid::Uuid>,
) -> Result<Json<DismissResponse>, MailmapError> {
    update_suggestion_status(&state, id, "dismissed").await?;
    Ok(Json(DismissResponse {
        suggestion_id: SuggestionId(id),
        status: SuggestionStatus::Dismissed,
    }))
}

#[derive(Debug, thiserror::Error)]
pub enum MailmapError {
    #[error("engine error: {0}")]
    Engine(#[from] EngineError),
    #[error("persistence not configured")]
    NoStore,
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
    #[error("db: {0}")]
    Db(String),
}

impl axum::response::IntoResponse for MailmapError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::NoStore => axum::http::StatusCode::SERVICE_UNAVAILABLE,
            Self::Engine(_) | Self::Store(_) | Self::Db(_) => {
                axum::http::StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (
            status,
            axum::Json(serde_json::json!({"error": self.to_string()})),
        )
            .into_response()
    }
}

pub struct NoopProactiveLlm;

#[async_trait]
impl ProactiveLlm for NoopProactiveLlm {
    async fn complete(&self, _sys: &str, _user: &str) -> Result<String, EngineError> {
        Ok("[]".into())
    }
}

async fn build_map_from_sqlite(
    state: &MailmapState,
    user_id: UserId,
    account_id: AccountId,
    label: &str,
    now: i64,
) -> Result<MailMemoryMap, MailmapError> {
    let store = state.store.as_ref().ok_or(MailmapError::NoStore)?;
    let tenant = store.tenant(&user_id.to_string()).await?;
    let account = account_id.to_string();
    let rows = sqlx::query(
        r"SELECT thread_id, subject, from_address, from_domain, is_outbound, sent_at_unix
          FROM message_envelope
          WHERE account_id = ?
          ORDER BY sent_at_unix DESC
          LIMIT 200",
    )
    .bind(&account)
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| MailmapError::Db(e.to_string()))?;

    let mut pending = Vec::new();
    let mut follow_ups = Vec::new();
    let mut contacts = Vec::new();
    let mut career = Vec::new();
    for row in rows.iter().take(40) {
        let thread_id: String = row.get("thread_id");
        let subject: String = row.get("subject");
        let from_domain: String = row.get("from_domain");
        let from_address: String = row.get("from_address");
        let sent_at: i64 = row.get("sent_at_unix");
        let days = ((now - sent_at).max(0) / 86_400) as u32;
        let label = label_from_email(&from_address).unwrap_or_else(|| from_domain.clone());
        if row.get::<i64, _>("is_outbound") == 1 {
            follow_ups.push(FollowUpNeeded {
                thread_id,
                subject_summary: short(&subject),
                from_domain,
                counterparty_label: Some(label),
                days_since_sent: days,
            });
        } else {
            pending.push(PendingThread {
                thread_id,
                subject_summary: short(&subject),
                from_domain,
                counterparty_label: Some(label.clone()),
                days_waiting: days,
                urgency: Urgency::from_days_waiting(days),
            });
            contacts.push(ContactState {
                contact_id: from_address.clone(),
                label,
                days_since_last_contact: days,
                cadence_days: None,
                is_overdue: days > 30,
                last_topic: Some(short(&subject)),
            });
        }
        if looks_like_opportunity(&subject) {
            career.push(InboxCareerSignal {
                kind_label: "Opportunity".into(),
                title: short(&subject),
                days_ago: days,
            });
        }
    }
    let cold_contacts = contacts
        .iter()
        .filter(|c| c.is_overdue)
        .cloned()
        .collect::<Vec<_>>();
    let warm_contacts = contacts
        .into_iter()
        .filter(|c| !c.is_overdue)
        .collect::<Vec<_>>();
    Ok(MailMemoryMap {
        user_id,
        account_id,
        account_label: label.to_owned(),
        soul: None,
        health: InboxHealth {
            pending_reply_count: pending.len() as u32,
            follow_up_count: follow_ups.len() as u32,
            cold_relationship_count: cold_contacts.len() as u32,
            reply_rate_pct: None,
        },
        pending_replies: pending,
        follow_ups,
        warm_contacts,
        cold_contacts,
        career_signals: career,
        refreshed_at_unix: now,
    })
}

async fn cache_map(
    state: &MailmapState,
    map: &MailMemoryMap,
    rendered: &str,
) -> Result<(), MailmapError> {
    let store = state.store.as_ref().ok_or(MailmapError::NoStore)?;
    let tenant = store.tenant(&map.user_id.to_string()).await?;
    sqlx::query(
        r"INSERT INTO mail_memory_map
            (account_id, account_label, map_json, rendered_preview, inputs_hash, refreshed_at_unix)
          VALUES (?, ?, ?, ?, ?, ?)
          ON CONFLICT(account_id) DO UPDATE SET
            account_label = excluded.account_label,
            map_json = excluded.map_json,
            rendered_preview = excluded.rendered_preview,
            inputs_hash = excluded.inputs_hash,
            refreshed_at_unix = excluded.refreshed_at_unix",
    )
    .bind(map.account_id.to_string())
    .bind(&map.account_label)
    .bind(serde_json::to_string(map).unwrap_or_else(|_| "{}".into()))
    .bind(rendered)
    .bind(format!("map-{}", map.refreshed_at_unix))
    .bind(map.refreshed_at_unix)
    .execute(&tenant.pool)
    .await
    .map_err(|e| MailmapError::Db(e.to_string()))?;
    Ok(())
}

async fn load_cached_map(
    state: &MailmapState,
    user_id: UserId,
    account_id: AccountId,
) -> Result<Option<MailMemoryMap>, MailmapError> {
    let store = state.store.as_ref().ok_or(MailmapError::NoStore)?;
    let tenant = store.tenant(&user_id.to_string()).await?;
    let row = sqlx::query("SELECT map_json FROM mail_memory_map WHERE account_id = ?")
        .bind(account_id.to_string())
        .fetch_optional(&tenant.pool)
        .await
        .map_err(|e| MailmapError::Db(e.to_string()))?;
    Ok(row
        .and_then(|r| r.try_get::<String, _>("map_json").ok())
        .and_then(|raw| serde_json::from_str::<MailMemoryMap>(&raw).ok()))
}

async fn persist_suggestions(
    state: &MailmapState,
    suggestions: &[ProactiveSuggestion],
) -> Result<(), MailmapError> {
    let store = state.store.as_ref().ok_or(MailmapError::NoStore)?;
    for suggestion in suggestions {
        let tenant = store.tenant(&suggestion.user_id.to_string()).await?;
        sqlx::query(
            r"INSERT INTO proactive_suggestion
                (id, account_id, status, suggestion_json, draft_scaffold, created_at_unix, updated_at_unix)
              VALUES (?, ?, 'pending', ?, ?, ?, ?)
              ON CONFLICT(id) DO UPDATE SET
                suggestion_json = excluded.suggestion_json,
                updated_at_unix = excluded.updated_at_unix",
        )
        .bind(suggestion.id.0.to_string())
        .bind(suggestion.account_id.to_string())
        .bind(serde_json::to_string(suggestion).unwrap_or_else(|_| "{}".into()))
        .bind(suggestion.cta_label())
        .bind(suggestion.generated_at_unix)
        .bind(unix_now())
        .execute(&tenant.pool)
        .await
        .map_err(|e| MailmapError::Db(e.to_string()))?;
    }
    Ok(())
}

async fn load_suggestions(
    state: &MailmapState,
    user_id: UserId,
    account_id: AccountId,
) -> Result<Vec<ProactiveSuggestion>, MailmapError> {
    let store = state.store.as_ref().ok_or(MailmapError::NoStore)?;
    let tenant = store.tenant(&user_id.to_string()).await?;
    let rows = sqlx::query(
        r"SELECT suggestion_json FROM proactive_suggestion
          WHERE account_id = ? AND status = 'pending'
          ORDER BY updated_at_unix DESC LIMIT 20",
    )
    .bind(account_id.to_string())
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| MailmapError::Db(e.to_string()))?;
    Ok(rows
        .into_iter()
        .filter_map(|r| r.try_get::<String, _>("suggestion_json").ok())
        .filter_map(|raw| serde_json::from_str::<ProactiveSuggestion>(&raw).ok())
        .collect())
}

async fn update_suggestion_status(
    state: &MailmapState,
    id: uuid::Uuid,
    status: &str,
) -> Result<(), MailmapError> {
    let store = state.store.as_ref().ok_or(MailmapError::NoStore)?;
    for tenant in tenants_with_suggestion(store, id).await? {
        sqlx::query("UPDATE proactive_suggestion SET status = ?, updated_at_unix = ? WHERE id = ?")
            .bind(status)
            .bind(unix_now())
            .bind(id.to_string())
            .execute(&tenant.pool)
            .await
            .map_err(|e| MailmapError::Db(e.to_string()))?;
    }
    Ok(())
}

async fn load_suggestion_scaffold(
    state: &MailmapState,
    id: uuid::Uuid,
) -> Result<Option<String>, MailmapError> {
    let store = state.store.as_ref().ok_or(MailmapError::NoStore)?;
    for tenant in tenants_with_suggestion(store, id).await? {
        if let Some(row) =
            sqlx::query("SELECT draft_scaffold FROM proactive_suggestion WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(&tenant.pool)
                .await
                .map_err(|e| MailmapError::Db(e.to_string()))?
        {
            return Ok(row.get("draft_scaffold"));
        }
    }
    Ok(None)
}

async fn tenants_with_suggestion(
    store: &mezaam_store::Store,
    id: uuid::Uuid,
) -> Result<Vec<mezaam_store::TenantPool>, MailmapError> {
    let users = sqlx::query("SELECT user_id FROM tenant")
        .fetch_all(store.master())
        .await
        .map_err(|e| MailmapError::Db(e.to_string()))?;
    let mut out = Vec::new();
    for row in users {
        let user_id: String = row.get("user_id");
        let tenant = store.tenant(&user_id).await?;
        let exists: Option<(String,)> =
            sqlx::query_as("SELECT id FROM proactive_suggestion WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(&tenant.pool)
                .await
                .map_err(|e| MailmapError::Db(e.to_string()))?;
        if exists.is_some() {
            out.push(tenant);
        }
    }
    Ok(out)
}

fn short(raw: &str) -> String {
    let s = raw.trim();
    if s.chars().count() > 80 {
        s.chars().take(79).collect::<String>() + "…"
    } else {
        s.to_owned()
    }
}

fn label_from_email(email: &str) -> Option<String> {
    Some(email.split('@').next()?.replace(['.', '_', '-'], " "))
}

fn looks_like_opportunity(subject: &str) -> bool {
    let s = subject.to_ascii_lowercase();
    [
        "intro",
        "funding",
        "grant",
        "role",
        "opportunity",
        "partnership",
    ]
    .iter()
    .any(|needle| s.contains(needle))
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
