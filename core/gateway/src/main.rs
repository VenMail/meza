//! Local dev server for Mezaam's gateway.
//!
//! Wires real in-memory backends for every subsystem so the HTTP
//! surface (turn + memory + relationships + outreach) can be exercised
//! end-to-end without cloud credentials. Real provider wiring (Groq
//! fast LLM, WhatsApp Cloud API, pgvector/AGE backends) drops in behind
//! the existing traits as each integration is provisioned.

use std::sync::Arc;

use anyhow::Context;
use mezaam_cache::{
    InMemoryExactCache, InMemoryL2Cache, InMemoryL3Cache, RuleBasedClassifier, StaticTemplates,
};
use mezaam_companion::{Companion, ResurfacingState};
use mezaam_gateway::{
    build_app,
    growth::{NoopGrowthLlm, NoopWikipedia},
    imap::ImapState,
    mail_ingest::MailIngestState,
    mailmap::NoopProactiveLlm,
    oauth_google::OauthGoogleState,
    triage::TriageState,
    digest::DigestState,
    briefings::BriefingsState,
    AppState,
};
use mezaam_memory::{InMemoryStore, PersonId};
use mezaam_outreach::{
    ConsentSource, InMemoryContactHistory, MessageDeliverer, MockDeliverer, OutreachEngine,
    WhatsAppCloudDeliverer,
};
use mezaam_proto::{ConsentGrant, ConsentGrantId, UserId};
use mezaam_recovery::{
    AttemptLedger, InMemoryAttemptLedger, InMemoryTrustees, SocialRecoveryFlow, TrusteeStore,
};
use mezaam_relationships::{
    EmergentScheduler, InteractionLog, InteractionSource, SchedulerCaps, SchedulerError,
};
use mezaam_router::{MockProvider, Router};
use parking_lot::RwLock;
use std::collections::HashMap;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    // ---- Memory spine ----------------------------------------------------
    let memory: Arc<InMemoryStore> = Arc::new(InMemoryStore::new());

    // ---- Cache ladder ----------------------------------------------------
    let l2 = Arc::new(InMemoryL2Cache::new());
    l2.seed_defaults();

    let router = Router::builder()
        .intent(Arc::new(RuleBasedClassifier))
        .l1(Arc::new(InMemoryExactCache::new()))
        .l2(l2)
        .l3(Arc::new(InMemoryL3Cache::new()))
        .l4(Arc::new(StaticTemplates))
        .fast(Arc::new(
            MockProvider::new("mock-fast").with_canned("I'm here. Tell me what's on your mind."),
        ))
        .build();
    let router_arc = Arc::new(router.clone());

    // ---- Companion -------------------------------------------------------
    let companion = Arc::new(Companion::new(memory.clone(), router));

    // ---- Outreach --------------------------------------------------------
    // Consent source: dev in-memory, populated via an out-of-band admin
    // endpoint (M4 follow-up) or by the client on first grant.
    let consent = Arc::new(InMemoryConsent::default());
    // Choose deliverer based on environment. With WA credentials set,
    // we use the real adapter; otherwise the mock so the gateway still
    // serves cleanly.
    let deliverer: Arc<dyn MessageDeliverer> = {
        let wa = WhatsAppCloudDeliverer::from_env();
        if wa.is_configured() {
            tracing::info!("outreach: WhatsApp Cloud adapter configured");
            Arc::new(wa)
        } else {
            tracing::info!(
                "outreach: WA credentials not set (MEZAAM_WA_PHONE_NUMBER_ID / \
                 MEZAAM_WA_ACCESS_TOKEN); using MockDeliverer. Dispatch will \
                 succeed without leaving the host."
            );
            Arc::new(MockDeliverer::new("dev-mock"))
        }
    };
    let history = Arc::new(InMemoryContactHistory::new());
    let outreach = OutreachEngine::new(consent, history, deliverer);

    // ---- Scheduler + interactions ---------------------------------------
    let scheduler = EmergentScheduler::new(SchedulerCaps::default());
    let interactions: Arc<dyn InteractionSource> = Arc::new(EmptyInteractionSource);

    let resurfacing = ResurfacingState::new();

    // ---- M6 recovery ----------------------------------------------------
    let attempts: Arc<dyn AttemptLedger> = Arc::new(InMemoryAttemptLedger::new());
    let trustees: Arc<dyn TrusteeStore> = Arc::new(InMemoryTrustees::new());
    let social = SocialRecoveryFlow::new(trustees.clone());

    let state = AppState {
        router: router_arc,
        memory,
        companion,
        outreach,
        scheduler,
        interactions,
        resurfacing,
        attempts,
        trustees,
        social,
        // Growth: use noop adapters in dev; swap for real providers once
        // VENMAIL_BEARER_TOKEN and external search credentials are set.
        growth_llm: Arc::new(NoopGrowthLlm),
        wikipedia: Arc::new(NoopWikipedia),
        proactive_llm: Arc::new(NoopProactiveLlm),
        imap: ImapState::new(),
        oauth_google: OauthGoogleState::new(),
        mail_ingest: MailIngestState::new(),
        triage: TriageState::new(),
        digest: DigestState::new(),
        briefings: {
            let bs = BriefingsState::new();
            if bs.llm.is_some() {
                tracing::info!("briefings: Groq provider configured");
            } else {
                tracing::warn!(
                    "briefings: GROQ_API_KEY not set — /v1/personality/* and \
                     /v1/briefings/* will return 503 until it is configured"
                );
            }
            bs
        },
    };

    let addr = std::env::var("MEZAAM_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("binding {addr}"))?;

    tracing::info!(%addr, "mezaam-gateway listening");
    axum::serve(listener, build_app(state)).await?;
    Ok(())
}

// --- Local dev consent source ---------------------------------------------

#[derive(Default)]
struct InMemoryConsent {
    inner: RwLock<HashMap<ConsentGrantId, ConsentGrant>>,
}

#[async_trait::async_trait]
impl ConsentSource for InMemoryConsent {
    async fn grant(&self, id: ConsentGrantId) -> Option<ConsentGrant> {
        self.inner.read().get(&id).cloned()
    }
}

// --- Empty interaction source ---------------------------------------------
// Dev gateway has no persistence for interactions, so the scheduler never
// fires unless clients inject logs via a future `POST /v1/relationships/
// interactions` endpoint (M5 backlog). This keeps the dev server honest:
// it will always report "no nudge" rather than fabricating fake activity.

struct EmptyInteractionSource;

#[async_trait::async_trait]
impl InteractionSource for EmptyInteractionSource {
    async fn per_person_logs(
        &self,
        _user: UserId,
    ) -> Result<Vec<(PersonId, InteractionLog)>, SchedulerError> {
        Ok(vec![])
    }
}
