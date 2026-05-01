//! M5 immersive-loop HTTP surface.
//!
//! Two endpoints:
//!
//!   * `POST /v1/checkin/plan` — returns a [`CheckinPlan`] for the
//!     current context (pure function, stateless).
//!   * `POST /v1/resurface` — returns an optional [`ResurfacePick`]
//!     the client can render as a memory-resurface moment.
//!
//! Both endpoints are designed so the client drives frequency (emergent,
//! never cron) — see `docs/04-psychology.md`. The server holds the
//! per-user suppression + per-day counter state for resurfacing so
//! multiple devices agree.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_companion::{
    pick_resurface, plan_checkin, CheckinPlan, CheckinSignals, ResurfaceCandidate, ResurfaceMood,
    ResurfacePick, ResurfacingCaps,
};
use mezaam_proto::UserId;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app::AppState;

#[derive(Debug, Deserialize)]
pub struct CheckinPlanRequest {
    pub signals: CheckinSignals,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CheckinPlanResponse {
    pub plan: CheckinPlan,
}

pub async fn handle_checkin_plan(
    State(_state): State<AppState>,
    Json(req): Json<CheckinPlanRequest>,
) -> Result<Json<CheckinPlanResponse>, (StatusCode, String)> {
    Ok(Json(CheckinPlanResponse {
        plan: plan_checkin(&req.signals),
    }))
}

#[derive(Debug, Deserialize)]
pub struct ResurfaceRequest {
    pub user_id: UserId,
    pub mood: ResurfaceMood,
    /// Candidates the client supplies (already-decrypted snippets with
    /// age + on-device emotional-valence). Server enforces the cap on
    /// this vector size.
    pub candidates: Vec<ResurfaceCandidate>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ResurfaceResponse {
    pub pick: Option<ResurfacePick>,
}

pub async fn handle_resurface(
    State(state): State<AppState>,
    Json(req): Json<ResurfaceRequest>,
) -> Result<Json<ResurfaceResponse>, (StatusCode, String)> {
    let pick = pick_resurface(
        req.user_id,
        req.mood,
        &req.candidates,
        &state.resurfacing,
        ResurfacingCaps::default(),
        now_unix(),
    )
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(ResurfaceResponse { pick }))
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
    async fn checkin_plan_routes_nudge_priority() {
        let app = crate::app::build_app(crate::app::tests::state());
        let body = serde_json::json!({
            "signals": {
                "hours_since_last_open": 20.0,
                "local_hour": 9,
                "user_led_open": false,
                "nudge_queued": true,
                "resurface_available": false,
                "rolling_engagement": 0.5,
            }
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/v1/checkin/plan")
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
        let out: CheckinPlanResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out.plan.opener, mezaam_companion::CheckinOpener::Nudge);
    }

    #[tokio::test]
    async fn resurface_heavy_mood_returns_none() {
        let app = crate::app::build_app(crate::app::tests::state());
        let body = serde_json::json!({
            "user_id": UserId::new(),
            "mood": "heavy",
            "candidates": []
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/v1/resurface")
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
        let out: ResurfaceResponse = serde_json::from_slice(&bytes).unwrap();
        assert!(out.pick.is_none());
    }
}
