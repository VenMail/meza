//! POST /v1/turn — dev/testing endpoint that drives a single turn through
//! the router.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_proto::{TurnRequest, TurnResponse};

use crate::app::AppState;

pub async fn handle_turn(
    State(state): State<AppState>,
    Json(req): Json<TurnRequest>,
) -> Result<Json<TurnResponse>, (StatusCode, String)> {
    state
        .router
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
    use mezaam_cache::{InMemoryExactCache, NoopL2, NoopL3, RuleBasedClassifier, StaticTemplates};
    use mezaam_proto::{LayerHit, UserId};
    use mezaam_router::{MockProvider, Router};
    use std::sync::Arc;
    use tower::util::ServiceExt;

    fn test_state() -> AppState {
        let router = Router::builder()
            .intent(Arc::new(RuleBasedClassifier))
            .l1(Arc::new(InMemoryExactCache::new()))
            .l2(Arc::new(NoopL2))
            .l3(Arc::new(NoopL3))
            .l4(Arc::new(StaticTemplates))
            .fast(Arc::new(
                MockProvider::new("mock-fast").with_canned("hello"),
            ))
            .build();
        AppState {
            router: Arc::new(router),
        }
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
            "user_id": UserId::new(),
            "text": "hey meza",
            "context_window_hash": "",
            "memory_version": 0,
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
        let out: TurnResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out.layer_hit, LayerHit::L0Direct);
    }
}
