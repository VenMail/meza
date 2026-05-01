//! `/v1/opportunities/*` — read-only surface over the shared catalog.
//!
//! Endpoints:
//!
//!   * `POST /v1/opportunities/list` — filter + FTS5 search.
//!   * `POST /v1/opportunities/get`  — hydrate one by id.
//!   * `POST /v1/opportunities/save` — set per-user state
//!     (saved/hidden/applied/rejected) in the tenant file.
//!
//! Discovery runs via the `opportunity.discover` skill, not a direct
//! HTTP endpoint — rate limits + per-user scheduling live there.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_store::{
    Opportunity, OpportunityCatalog as _, OpportunityQuery, OpportunityStateStore as _,
    SqliteOpportunityCatalog, SqliteOpportunityStateStore, Store,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone)]
pub struct OpportunitiesState {
    pub store: Option<Store>,
}

impl OpportunitiesState {
    pub fn new() -> Self {
        Self { store: None }
    }
    pub fn with_store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }
}

impl Default for OpportunitiesState {
    fn default() -> Self {
        Self::new()
    }
}

impl axum::extract::FromRef<crate::app::AppState> for OpportunitiesState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.opportunities.clone()
    }
}

#[derive(Debug, Error)]
pub enum OpportunitiesHttpError {
    #[error("persistence not configured")]
    NoStore,
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
    #[error("not found")]
    NotFound,
}

impl IntoResponse for OpportunitiesHttpError {
    fn into_response(self) -> axum::response::Response {
        let code = match &self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (code, Json(serde_json::json!({ "error": self.to_string() }))).into_response()
    }
}

// ── /v1/opportunities/list ───────────────────────────────────────────────────

#[derive(Debug, Deserialize, Default)]
pub struct ListRequest {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub remote_only: bool,
    #[serde(default = "default_limit")]
    pub limit: i64,
}

fn default_limit() -> i64 {
    40
}

#[derive(Debug, Serialize)]
pub struct ListResponse {
    pub opportunities: Vec<Opportunity>,
}

pub async fn handle_list(
    State(state): State<OpportunitiesState>,
    Json(req): Json<ListRequest>,
) -> Result<Json<ListResponse>, OpportunitiesHttpError> {
    let store = state.store.ok_or(OpportunitiesHttpError::NoStore)?;
    let catalog = SqliteOpportunityCatalog::new(store.master().clone());
    let opps = catalog
        .list(OpportunityQuery {
            kind: req.kind,
            query: req.query,
            remote_only: req.remote_only,
            limit: req.limit,
        })
        .await?;
    Ok(Json(ListResponse {
        opportunities: opps,
    }))
}

// ── /v1/opportunities/get ────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct GetRequest {
    pub id: String,
}

#[derive(Debug, Serialize)]
pub struct GetResponse {
    pub opportunity: Opportunity,
}

pub async fn handle_get(
    State(state): State<OpportunitiesState>,
    Json(req): Json<GetRequest>,
) -> Result<Json<GetResponse>, OpportunitiesHttpError> {
    let store = state.store.ok_or(OpportunitiesHttpError::NoStore)?;
    let catalog = SqliteOpportunityCatalog::new(store.master().clone());
    let opportunity = catalog
        .get(&req.id)
        .await?
        .ok_or(OpportunitiesHttpError::NotFound)?;
    Ok(Json(GetResponse { opportunity }))
}

// ── /v1/opportunities/save ───────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct SaveRequest {
    pub user_id: String,
    pub opportunity_id: String,
    /// `saved`|`hidden`|`applied`|`rejected`|`new`.
    pub status: String,
}

pub async fn handle_save(
    State(state): State<OpportunitiesState>,
    Json(req): Json<SaveRequest>,
) -> Result<Json<serde_json::Value>, OpportunitiesHttpError> {
    let store = state.store.ok_or(OpportunitiesHttpError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let st = SqliteOpportunityStateStore::new(tenant.pool);
    st.set_status(&req.opportunity_id, &req.status).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
