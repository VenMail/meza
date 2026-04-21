//! `/v1/soul/*` — soul profile management.
//!
//! The soul profile is a persistent, LLM-inferred model of who the user is.
//! It is updated every 14 days (or on demand via `POST /v1/soul/refresh`).
//!
//! Stub handlers: real implementation queries `soul_profile` Postgres table and
//! calls `mezaam_mailmap::soul_builder::infer()` with signals from
//! `search_index` / `thread_summary`.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_mailmap::SoulProfile;
use mezaam_proto::UserId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Sub-state extracted from `AppState` for soul handlers.
///
/// Will gain a `pool: sqlx::PgPool` and `soul_llm: Arc<dyn SoulLlm>` once
/// the real adapters land.
#[derive(Clone)]
pub struct SoulState;

#[derive(Debug, Error)]
pub enum SoulError {
    #[error("soul profile not found")]
    NotFound,
    #[error("insufficient signal (need ≥ 10 thread signals)")]
    InsufficientSignal,
}

impl axum::response::IntoResponse for SoulError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::InsufficientSignal => StatusCode::UNPROCESSABLE_ENTITY,
        };
        (status, self.to_string()).into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct SoulRefreshRequest {
    pub user_id: UserId,
    /// If provided, refresh the soul profile for this account only.
    /// If None, refresh all accounts for the user.
    pub account_id: Option<mezaam_mailmap::AccountId>,
}

#[derive(Debug, Serialize)]
pub struct SoulRefreshResponse {
    /// Status of the refresh operation.
    pub status: SoulRefreshStatus,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SoulRefreshStatus {
    /// Soul inference completed and profile saved.
    Refreshed,
    /// Not enough thread signals yet (< 10). Profile unchanged.
    InsufficientSignal,
    /// A refresh is already in progress.
    InProgress,
}

/// `POST /v1/soul/refresh`
///
/// Triggers (or re-triggers) LLM soul inference for the given user/account.
/// Returns immediately — the actual inference is async (the Go soul worker
/// polls `/v1/soul/refresh` periodically; this handler enqueues work).
///
/// Stub: returns `InsufficientSignal` until the real adapter lands.
pub async fn handle_soul_refresh(
    _state: State<SoulState>,
    Json(_req): Json<SoulRefreshRequest>,
) -> Result<Json<SoulRefreshResponse>, SoulError> {
    Ok(Json(SoulRefreshResponse {
        status: SoulRefreshStatus::InsufficientSignal,
    }))
}

#[derive(Debug, Deserialize)]
pub struct SoulGetRequest {
    pub user_id: UserId,
    pub account_id: mezaam_mailmap::AccountId,
}

/// `POST /v1/soul/get`
///
/// Fetch the current soul profile for a given account. Returns 404 if no
/// profile has been computed yet.
///
/// Stub: always returns 404 until the Postgres adapter lands.
pub async fn handle_soul_get(
    _state: State<SoulState>,
    Json(_req): Json<SoulGetRequest>,
) -> Result<Json<SoulProfile>, SoulError> {
    Err(SoulError::NotFound)
}

impl axum::extract::FromRef<crate::app::AppState> for SoulState {
    fn from_ref(_s: &crate::app::AppState) -> Self {
        Self
    }
}
