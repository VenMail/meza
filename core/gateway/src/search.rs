//! `/v1/search` — hybrid full-text + trigram + semantic email search.
//!
//! The gateway owns the DB pool (via `SearchState`). The `mezaam-search` crate
//! provides the SQL constants, types, and score-fusion logic. When the Postgres
//! adapter lands, replace `stub_search()` with a real `sqlx::query_as!` call
//! that binds the four parameters documented in `mezaam_search::sql`.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_search::{SearchHit, SearchQuery, SearchResponse};
use thiserror::Error;

/// Sub-state extracted from `AppState` for search handlers.
///
/// Will gain a `pool: sqlx::PgPool` field once the Postgres adapter lands.
#[derive(Clone)]
pub struct SearchState;

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("query text is empty")]
    EmptyQuery,
    #[error("query text too long (max 200 chars)")]
    QueryTooLong,
}

impl axum::response::IntoResponse for SearchError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::EmptyQuery | Self::QueryTooLong => StatusCode::UNPROCESSABLE_ENTITY,
        };
        (status, self.to_string()).into_response()
    }
}

/// `POST /v1/search`
///
/// Body: [`SearchQuery`] (JSON).
/// Returns: [`SearchResponse`] with hits sorted by descending relevance score.
///
/// The gateway validates the query (non-empty, ≤ 200 chars, limit clamped to 20)
/// before forwarding to the search backend.
pub async fn handle_search(
    _state: State<SearchState>,
    Json(mut query): Json<SearchQuery>,
) -> Result<Json<SearchResponse>, SearchError> {
    // Validate.
    let text = query.text.trim().to_string();
    if text.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    if text.len() > 200 {
        return Err(SearchError::QueryTooLong);
    }
    query.text = text;
    query.limit = query.limit.clamp(1, 20);

    // Stub until Postgres adapter lands.
    let hits = stub_search(&query);
    let mode_used = query.mode;

    Ok(Json(SearchResponse {
        hits,
        elapsed_ms: 0,
        mode_used,
    }))
}

/// Stub: returns an empty result set.
/// Replace with real `sqlx::query_as!` bound to `mezaam_search::sql::sql_for_mode(query.mode)`.
fn stub_search(_query: &SearchQuery) -> Vec<SearchHit> {
    vec![]
}

/// `POST /v1/search/index`
///
/// Called by the Venmail worker after fetching a thread to upsert its
/// subject summary into `search_index`. The worker POSTs a compact envelope;
/// the gateway writes to Postgres and triggers the embedder async.
///
/// Stub until Postgres + embedder worker land.
pub async fn handle_index(
    _state: State<SearchState>,
) -> StatusCode {
    StatusCode::ACCEPTED
}

impl axum::extract::FromRef<crate::app::AppState> for SearchState {
    fn from_ref(_s: &crate::app::AppState) -> Self {
        Self
    }
}
