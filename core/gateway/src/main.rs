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
    attachments::AttachmentsState,
    briefings::BriefingsState,
    build_app,
    digest::DigestState,
    growth::{NoopGrowthLlm, NoopWikipedia},
    imap::ImapState,
    llm_adapter::ErasedGroq,
    mail_ingest::MailIngestState,
    mail_sync::MailSyncState,
    mailmap::NoopProactiveLlm,
    oauth_google::OauthGoogleState,
    oauth_venmail::OauthVenmailState,
    opportunities::OpportunitiesState,
    skill_impls::{
        BrowserRunTask, OpportunityApplyAssist, OpportunityAutoApply, OpportunityDiscover, QuizAsk,
        WhatsAppSendDm,
    },
    skills::SkillsState,
    triage::TriageState,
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
use mezaam_router::{LlmProvider, MockProvider, Router};
use mezaam_skills::SkillRegistry;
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

    let mut state = AppState {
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
        oauth_venmail: OauthVenmailState::new(),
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
        skills: SkillsState::new(SkillRegistry::new()),
        opportunities: OpportunitiesState::new(),
        planner: mezaam_gateway::planner::PlannerState::new(),
        attachments: AttachmentsState::new(),
        mail_sync: MailSyncState::new(OauthGoogleState::new()),
        stt_relay: mezaam_gateway::stt_relay::SttRelayConfig::from_env(),
        tts_relay: mezaam_gateway::tts_relay::TtsRelayConfig::from_env(),
        tovbase: mezaam_gateway::tovbase::TovbaseState::from_env(),
    };

    // Share a single OauthGoogleState between the OAuth handlers and
    // mail_sync so credentials are read once.
    let mut mail_sync = MailSyncState::new(state.oauth_google.clone());

    // Optionally wire the sapics ip-location-db country backend. The
    // CSV files live wherever the operator dropped them; the env vars
    // make it trivial to swap a refreshed dataset without a redeploy.
    // Both files are optional — IPv4 only is acceptable; v6-only is too.
    let v4_path = std::env::var("MEZAAM_GEOIP_IPV4_CSV").ok();
    let v6_path = std::env::var("MEZAAM_GEOIP_IPV6_CSV").ok();
    if v4_path.is_some() || v6_path.is_some() {
        let v4 = v4_path.as_deref().map(std::path::Path::new);
        let v6 = v6_path.as_deref().map(std::path::Path::new);
        match mezaam_gateway::sapics_geoip::SapicsGeoIp::load(v4, v6) {
            Ok(geo) => {
                mail_sync = mail_sync.with_geoip(std::sync::Arc::new(geo));
                tracing::info!("geoip: sapics ip-location-db backend loaded");
            }
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "geoip: failed to load sapics CSVs — falling back to NoopGeoIp"
                );
            }
        }
    } else {
        tracing::info!(
            "geoip: MEZAAM_GEOIP_IPV4_CSV / MEZAAM_GEOIP_IPV6_CSV not set — \
             sender countries will be empty (NoopGeoIp)"
        );
    }
    state.mail_sync = mail_sync;

    // ---- Shared SQLite store (master + tenant LRU) -----------------------
    let store = match mezaam_store::Store::open(mezaam_store::StoreConfig::default()).await {
        Ok(s) => {
            tracing::info!(
                data_dir = %mezaam_store::StoreConfig::default().data_dir.display(),
                "store: opened master + tenant cache"
            );
            state.briefings = state.briefings.with_store(s.clone());
            state.opportunities = state.opportunities.clone().with_store(s.clone());
            state.planner = state
                .planner
                .clone()
                .with_openai(mezaam_gateway::openai::OpenAiResponsesPlanner::from_env())
                .with_deepseek(mezaam_gateway::openai::DeepSeekPlanner::from_env())
                .with_store(s.clone())
                .with_groq(state.briefings.llm.clone());
            state.attachments = state.attachments.clone().with_store(s.clone());

            // Blob store — MinIO / S3 if env configured, filesystem fallback.
            let data_dir = mezaam_store::StoreConfig::default().data_dir;
            match mezaam_store::blob_from_env(&data_dir).await {
                Ok(blobs) => {
                    state.attachments = state.attachments.clone().with_blobs(blobs);
                }
                Err(e) => {
                    tracing::warn!("blob: init failed, attachments disabled: {e}");
                }
            }
            state.mail_sync = state.mail_sync.clone().with_store(s.clone());
            Some(s)
        }
        Err(e) => {
            tracing::warn!("store: open failed — persistence-backed features disabled: {e}");
            None
        }
    };

    // ---- Skills registry + impls ----------------------------------------
    if let Some(s) = store {
        let registry = SkillRegistry::new();
        registry.register(std::sync::Arc::new(WhatsAppSendDm::from_env()));
        registry.register(std::sync::Arc::new(OpportunityDiscover));
        registry.register(std::sync::Arc::new(OpportunityApplyAssist));
        registry.register(std::sync::Arc::new(BrowserRunTask));
        registry.register(std::sync::Arc::new(OpportunityAutoApply));
        registry.register(std::sync::Arc::new(QuizAsk));
        tracing::info!(count = registry.manifests().len(), "skills: registered");

        let mut skills_state = SkillsState::new(registry).with_store(s);

        // Hand the same Groq provider the briefings pipeline uses to
        // skills that need an LLM (apply_assist, auto_apply).
        if let Some(groq) = state.briefings.llm.clone() {
            let as_trait: std::sync::Arc<dyn LlmProvider> = groq;
            let erased: std::sync::Arc<dyn mezaam_skills::LlmProviderErased> =
                std::sync::Arc::new(ErasedGroq::new(as_trait));
            skills_state = skills_state.with_llm(erased);
        }
        if skills_state.browser.is_some() {
            tracing::info!("skills: Browser Use Cloud client configured");
        } else {
            tracing::warn!(
                "skills: BROWSER_USE_API_KEY not set — browser.run_task and \
                 opportunity.auto_apply will return 500 until configured"
            );
        }
        state.skills = skills_state;
    } else {
        tracing::warn!("skills: store unavailable — skill invocation will return 503");
    }
    // Resume mail-sync runners for every known tenant so they start
    // pulling Gmail in the background without waiting for an HTTP
    // trigger. No-op when persistence is unavailable.
    mezaam_gateway::mail_sync::resume_runners(&state.mail_sync).await;

    let state = state;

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
