//! Axum app wiring.

use std::sync::Arc;

use axum::{
    routing::{get, post},
    Router as AxumRouter,
};
use mezaam_router::Router;

use crate::{health, turn};

#[derive(Clone)]
pub struct AppState {
    pub router: Arc<Router>,
}

pub fn build_app(state: AppState) -> AxumRouter {
    AxumRouter::new()
        .route("/healthz", get(health::healthz))
        .route("/v1/turn", post(turn::handle_turn))
        .with_state(state)
}
