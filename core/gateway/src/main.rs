//! Local dev server for Mezaam's gateway.
//!
//! Wires a no-op cache stack + mock provider so the HTTP surface can be
//! exercised without credentials. Real provider wiring lands as the M1
//! slice stabilizes.

use std::sync::Arc;

use anyhow::Context;
use mezaam_cache::{InMemoryExactCache, NoopL2, NoopL3, RuleBasedClassifier, StaticTemplates};
use mezaam_gateway::{build_app, AppState};
use mezaam_router::{MockProvider, Router};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let router = Router::builder()
        .intent(Arc::new(RuleBasedClassifier))
        .l1(Arc::new(InMemoryExactCache::new()))
        .l2(Arc::new(NoopL2))
        .l3(Arc::new(NoopL3))
        .l4(Arc::new(StaticTemplates))
        .fast(Arc::new(
            MockProvider::new("mock-fast").with_canned("I'm here. Tell me what's on your mind."),
        ))
        .build();
    let state = AppState {
        router: Arc::new(router),
    };

    let addr = std::env::var("MEZAAM_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("binding {addr}"))?;

    tracing::info!(%addr, "mezaam-gateway listening");
    axum::serve(listener, build_app(state)).await?;
    Ok(())
}
