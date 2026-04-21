//! M4 relationships HTTP surface.
//!
//! Three endpoints:
//!
//!   * `POST /v1/relationships/closeness` — compute a closeness score
//!     from the client-supplied signals. The client holds the signals
//!     (emotional valence, reciprocity) since those are derived on-device.
//!   * `POST /v1/relationships/nudges/next` — step the emergent scheduler
//!     for the user and return an at-most-one nudge candidate.
//!   * `POST /v1/relationships/nudges/suppress` — record a user dismissal.
//!
//! The interaction log that drives scheduling is supplied by the gateway
//! from its own `InteractionSource` (in-memory for dev; pgvector-backed
//! in production). No PII crosses the wire.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_memory::PersonId;
use mezaam_proto::UserId;
use mezaam_relationships::{closeness_score, ClosenessScore, NudgeCandidate, Signals};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app::AppState;

// ------------------------------- DTOs --------------------------------------

#[derive(Debug, Deserialize)]
pub struct ClosenessRequest {
    pub signals: Signals,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ClosenessResponse {
    pub score: ClosenessScore,
}

#[derive(Debug, Deserialize)]
pub struct NudgeStepRequest {
    pub user_id: UserId,
}

#[derive(Debug, Serialize)]
pub struct NudgeStepResponse {
    /// `None` when no nudge is appropriate — the most common case.
    pub nudge: Option<NudgeCandidate>,
}

#[derive(Debug, Deserialize)]
pub struct NudgeSuppressRequest {
    pub user_id: UserId,
    pub person_id: PersonId,
}

#[derive(Debug, Serialize)]
pub struct NudgeSuppressResponse {
    pub ok: bool,
}

// ---------------------------- Handlers -------------------------------------

pub async fn handle_closeness(
    State(_state): State<AppState>,
    Json(req): Json<ClosenessRequest>,
) -> Result<Json<ClosenessResponse>, (StatusCode, String)> {
    // Pure function — no state needed. Exposed here so the client can
    // outsource the math when it's convenient (e.g. weights bump).
    let score = closeness_score(&req.signals);
    Ok(Json(ClosenessResponse { score }))
}

pub async fn handle_nudge_step(
    State(state): State<AppState>,
    Json(req): Json<NudgeStepRequest>,
) -> Result<Json<NudgeStepResponse>, (StatusCode, String)> {
    let nudge = state
        .scheduler
        .step(req.user_id, state.interactions.as_ref(), now_unix())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(NudgeStepResponse { nudge }))
}

pub async fn handle_nudge_suppress(
    State(state): State<AppState>,
    Json(req): Json<NudgeSuppressRequest>,
) -> Result<Json<NudgeSuppressResponse>, (StatusCode, String)> {
    state
        .scheduler
        .suppress(req.user_id, req.person_id, now_unix());
    Ok(Json(NudgeSuppressResponse { ok: true }))
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn closeness_endpoint_computes_score_from_signals() {
        let app = crate::app::build_app(crate::app::tests::state());
        let body = serde_json::json!({
            "signals": {
                "days_since_last": 0.0,
                "depth_mean": 1.0,
                "reciprocity_indicator": 1.0,
                "inter_contact_gaps_days": [7.0, 7.0, 7.0, 7.0]
            }
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/v1/relationships/closeness")
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024)
            .await
            .unwrap();
        let out: ClosenessResponse = serde_json::from_slice(&bytes).unwrap();
        assert!((out.score.value - 1.0).abs() < 1e-6);
    }
}
