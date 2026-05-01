//! Growth engine HTTP handlers.
//!
//! ## Endpoints
//!
//! | Method | Path | Description |
//! |--------|------|-------------|
//! | POST | /v1/growth/recommend | Synthesise a daily growth recommendation |
//! | POST | /v1/growth/career/events | List career events for a user |
//! | POST | /v1/growth/persona | Return the user's current persona profile |
//! | POST | /v1/growth/social | Return detected social presence |
//!
//! All handlers are stateless — they read from the `GrowthState` and delegate
//! to `mezaam-growth`. The 24-hour recommendation cache lives at the Postgres
//! layer (not in this process).

use async_trait::async_trait;
use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use mezaam_growth::{
    engine::{self, EngineError, GrowthLlm},
    persona::{self, PersonaError, WikipediaClient},
    types::{CareerEvent, GrowthRecommendation, PersonaProfile, PersonaTier, SocialPresence},
};
use mezaam_proto::UserId;

/// Subset of `AppState` that growth handlers need.
#[derive(Clone)]
pub struct GrowthState {
    pub llm: Arc<dyn GrowthLlm>,
    pub wikipedia: Arc<dyn WikipediaClient>,
}

// ---------------------------------------------------------------------------
// POST /v1/growth/recommend
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct RecommendRequest {
    pub user_id: UserId,
}

#[derive(Debug, Serialize)]
pub struct RecommendResponse {
    pub recommendation: GrowthRecommendation,
}

pub async fn handle_recommend(
    State(state): State<GrowthState>,
    Json(req): Json<RecommendRequest>,
) -> Result<Json<RecommendResponse>, GrowthError> {
    let now_unix = unix_now();

    // TODO: load career_events, social_presence, persona_profile from Postgres.
    // Using stubs until the Postgres adapters are wired (migration 0007 lands first).
    let career_events: Vec<CareerEvent> = vec![];
    let social = stub_social(req.user_id, now_unix);
    let persona = stub_persona(req.user_id, now_unix);

    let rec = engine::recommend(
        req.user_id,
        &career_events,
        &social,
        &persona,
        state.llm.as_ref(),
        now_unix,
    )
    .await
    .map_err(GrowthError::Engine)?;

    Ok(Json(RecommendResponse {
        recommendation: rec,
    }))
}

// ---------------------------------------------------------------------------
// POST /v1/growth/persona
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct PersonaRequest {
    pub user_id: UserId,
    /// Public display name the user has chosen to share (not a legal name).
    pub display_name: String,
}

#[derive(Debug, Serialize)]
pub struct PersonaResponse {
    pub profile: PersonaProfile,
}

pub async fn handle_persona(
    State(state): State<GrowthState>,
    Json(req): Json<PersonaRequest>,
) -> Result<Json<PersonaResponse>, GrowthError> {
    let now_unix = unix_now();
    let profile = persona::classify(
        req.user_id,
        &req.display_name,
        state.wikipedia.as_ref(),
        now_unix,
    )
    .await;
    Ok(Json(PersonaResponse { profile }))
}

// ---------------------------------------------------------------------------
// POST /v1/growth/social
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct SocialRequest {
    pub user_id: UserId,
}

#[derive(Debug, Serialize)]
pub struct SocialResponse {
    pub presence: SocialPresence,
}

pub async fn handle_social(
    State(_state): State<GrowthState>,
    Json(req): Json<SocialRequest>,
) -> Result<Json<SocialResponse>, GrowthError> {
    // TODO: load detected social presence from Postgres (populated by the
    // Venmail worker's social detection pass).
    let now_unix = unix_now();
    let presence = stub_social(req.user_id, now_unix);
    Ok(Json(SocialResponse { presence }))
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum GrowthError {
    #[error("engine error: {0}")]
    Engine(#[from] EngineError),
    #[error("persona error: {0}")]
    Persona(#[from] PersonaError),
}

impl axum::response::IntoResponse for GrowthError {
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
// Stub helpers (removed once Postgres adapters are wired)
// ---------------------------------------------------------------------------

fn stub_social(user_id: UserId, now_unix: i64) -> SocialPresence {
    SocialPresence {
        user_id,
        platforms: vec![],
        scanned_at_unix: now_unix,
    }
}

fn stub_persona(user_id: UserId, now_unix: i64) -> PersonaProfile {
    PersonaProfile {
        user_id,
        tier: PersonaTier::Private,
        wikipedia_title: None,
        public_bio_snippet: None,
        refreshed_at_unix: now_unix,
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// No-op GrowthLlm for tests / local dev without real credentials
// ---------------------------------------------------------------------------

pub struct NoopGrowthLlm;

#[async_trait]
impl GrowthLlm for NoopGrowthLlm {
    async fn complete(&self, _prompt: &str) -> Result<String, EngineError> {
        Ok(r#"{"actions":[{"label":"Review your recent career wins and share one publicly.","dimension":"visibility","url_hint":null}],"rationale":"Reflecting on your progress is the first step to growing further."}"#.into())
    }
}

/// No-op Wikipedia client for dev environments without network access.
pub struct NoopWikipedia;

#[async_trait]
impl WikipediaClient for NoopWikipedia {
    async fn lookup(&self, _name: &str) -> Result<Option<(String, String)>, PersonaError> {
        Ok(None)
    }
}
