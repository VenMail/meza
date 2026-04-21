//! `POST /v1/turn` — drives a single companion turn.
//!
//! The request body is [`mezaam_companion::CompanionRequest`], so the
//! client decides whether to attach a retrieval query. The companion calls
//! the memory store (if retrieval is attached) and then dispatches through
//! the router. We return the combined [`mezaam_companion::CompanionResponse`].
//!
//! The router is still available for callers that just want a cache-first
//! turn without memory retrieval — they just omit `retrieval` in the body.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_companion::{CompanionRequest, CompanionResponse};

use crate::app::AppState;

pub async fn handle_turn(
    State(state): State<AppState>,
    Json(req): Json<CompanionRequest>,
) -> Result<Json<CompanionResponse>, (StatusCode, String)> {
    state
        .companion
        .turn(&req)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mezaam_proto::{LayerHit, TurnRequest, UserId};
    use tower::util::ServiceExt;

    // Shared fixture — built by crate::app::tests::state() so every
    // handler test agrees on in-memory backends (real L2/L3, real
    // people graph, mock deliverer).
    fn test_state() -> AppState {
        crate::app::tests::state()
    }

    #[tokio::test]
    async fn healthz_ok() {
        let app = crate::app::build_app(test_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn turn_endpoint_drives_the_ladder() {
        let app = crate::app::build_app(test_state());
        let body = serde_json::json!({
            "turn": {
                "user_id": UserId::new(),
                "text": "hey meza",
                "context_window_hash": "",
                "memory_version": 0,
            },
            "retrieval": null,
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/v1/turn")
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
        let out: CompanionResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out.turn.layer_hit, LayerHit::L0Direct);
        assert!(out.snippets.is_empty());
    }

    #[tokio::test]
    async fn turn_endpoint_without_retrieval_is_exactly_the_router_turn() {
        let app = crate::app::build_app(test_state());
        let req = TurnRequest {
            user_id: UserId::new(),
            text: "what can you do".into(),
            context_window_hash: String::new(),
            memory_version: 0,
        };
        let body = serde_json::json!({ "turn": req, "retrieval": null });
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/v1/turn")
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
        let out: CompanionResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out.turn.layer_hit, LayerHit::L4Template);
    }
}
