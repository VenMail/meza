//! Mail Memory Map + proactive suggestion gateway handlers.
//!
//! | Method | Path | Description |
//! |--------|------|-------------|
//! | POST | /v1/mailmap/refresh | Rebuild MMM from latest thread/contact signals |
//! | GET  | /v1/mailmap         | Return current MMM for an account |
//! | POST | /v1/proactive/tick  | Run one hourly reasoning tick (called by Go worker) |
//! | GET  | /v1/proactive/suggestions | List current suggestions for an account |
//! | POST | /v1/proactive/suggestions/{id}/act     | Mark as Drafting, return draft context |
//! | POST | /v1/proactive/suggestions/{id}/dismiss | Dismiss a suggestion |

use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use mezaam_mailmap::{
    render,
    types::{AccountId, InboxHealth, MailMemoryMap},
};
use mezaam_proactive::{
    engine::{self, EngineError, ProactiveLlm},
    types::{ProactiveSuggestion, SuggestionId, SuggestionStatus},
};
use mezaam_proto::UserId;

/// Sub-state extracted from `AppState` for mailmap handlers.
#[derive(Clone)]
pub struct MailmapState {
    pub proactive_llm: Arc<dyn ProactiveLlm>,
}

// ---------------------------------------------------------------------------
// POST /v1/mailmap/refresh
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub user_id: UserId,
    pub account_id: AccountId,
    pub account_label: String,
}

#[derive(Debug, Serialize)]
pub struct RefreshResponse {
    pub map: MailMemoryMap,
    /// Compact string that was / will be passed to the proactive engine.
    pub rendered_preview: String,
}

pub async fn handle_refresh(
    State(_state): State<MailmapState>,
    Json(req): Json<RefreshRequest>,
) -> Json<RefreshResponse> {
    let now_unix = unix_now();

    // TODO: load real BuildInput from Postgres (thread table + contact states
    // + career events). Using an empty stub until the adapter is wired.
    let map = stub_map(req.user_id, req.account_id, &req.account_label, now_unix);
    let rendered_preview = render(&map, now_unix);

    Json(RefreshResponse {
        map,
        rendered_preview,
    })
}

// ---------------------------------------------------------------------------
// POST /v1/proactive/tick  (called by Go worker — not user-facing)
// ---------------------------------------------------------------------------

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
    let now_unix = unix_now();

    // TODO: load live MMM from Postgres.
    let map = stub_map(req.user_id, req.account_id, "work", now_unix);

    let suggestions = engine::tick(
        req.user_id,
        req.account_id,
        &map,
        state.proactive_llm.as_ref(),
        now_unix,
    )
    .await;

    // TODO: upsert suggestions to Postgres + fire push notification if
    // suggestion_count > 0 and user has push enabled.

    Ok(Json(TickResponse {
        suggestion_count: suggestions.len(),
        suggestions,
    }))
}

// ---------------------------------------------------------------------------
// GET /v1/proactive/suggestions
// ---------------------------------------------------------------------------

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
    State(_state): State<MailmapState>,
    Json(req): Json<SuggestionsRequest>,
) -> Json<SuggestionsResponse> {
    // TODO: load from Postgres WHERE status = 'pending'.
    let _ = (req.user_id, req.account_id);
    Json(SuggestionsResponse {
        suggestions: vec![],
    })
}

// ---------------------------------------------------------------------------
// POST /v1/proactive/suggestions/{id}/act
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct ActResponse {
    pub suggestion_id: SuggestionId,
    pub status: SuggestionStatus,
    /// Draft text scaffold the companion / outreach engine should elaborate.
    pub draft_scaffold: Option<String>,
}

pub async fn handle_act(
    State(_state): State<MailmapState>,
    Path(id): Path<uuid::Uuid>,
) -> Json<ActResponse> {
    // TODO: load suggestion from Postgres, set status = Drafting, build
    // a draft scaffold from the SuggestionKind, hand off to outreach engine.
    Json(ActResponse {
        suggestion_id: SuggestionId(id),
        status: SuggestionStatus::Drafting,
        draft_scaffold: Some("Draft scaffold coming soon — Postgres adapter pending.".into()),
    })
}

// ---------------------------------------------------------------------------
// POST /v1/proactive/suggestions/{id}/dismiss
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct DismissResponse {
    pub suggestion_id: SuggestionId,
    pub status: SuggestionStatus,
}

pub async fn handle_dismiss(
    State(_state): State<MailmapState>,
    Path(id): Path<uuid::Uuid>,
) -> Json<DismissResponse> {
    // TODO: set status = Dismissed in Postgres.
    Json(DismissResponse {
        suggestion_id: SuggestionId(id),
        status: SuggestionStatus::Dismissed,
    })
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum MailmapError {
    #[error("engine error: {0}")]
    Engine(#[from] EngineError),
}

impl axum::response::IntoResponse for MailmapError {
    fn into_response(self) -> axum::response::Response {
        let body = serde_json::json!({"error": self.to_string()});
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(body),
        )
            .into_response()
    }
}

// ---------------------------------------------------------------------------
// No-op ProactiveLlm for dev / tests
// ---------------------------------------------------------------------------

pub struct NoopProactiveLlm;

#[async_trait]
impl ProactiveLlm for NoopProactiveLlm {
    async fn complete(&self, _sys: &str, _user: &str) -> Result<String, EngineError> {
        Ok("[]".into())
    }
}

// ---------------------------------------------------------------------------
// Stub helpers (removed once Postgres adapters land)
// ---------------------------------------------------------------------------

fn stub_map(user_id: UserId, account_id: AccountId, label: &str, now_unix: i64) -> MailMemoryMap {
    MailMemoryMap {
        user_id,
        account_id,
        account_label: label.into(),
        soul: None,
        pending_replies: vec![],
        follow_ups: vec![],
        warm_contacts: vec![],
        cold_contacts: vec![],
        career_signals: vec![],
        health: InboxHealth {
            pending_reply_count: 0,
            follow_up_count: 0,
            cold_relationship_count: 0,
            reply_rate_pct: None,
        },
        refreshed_at_unix: now_unix,
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
