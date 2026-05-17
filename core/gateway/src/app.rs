//! Axum app wiring.
//!
//! The gateway is the HTTP front for the M2 memory spine, M4
//! relationships + outreach engines, and the single-turn companion
//! dispatcher. Every handler is Json-in / Json-out; streaming endpoints
//! (WSS/WebRTC audio) land later in M1's voice slice.

use std::sync::Arc;

use axum::{
    routing::{get, post},
    Router as AxumRouter,
};
use mezaam_companion::{Companion, ResurfacingState};
use mezaam_growth::engine::GrowthLlm;
use mezaam_growth::persona::WikipediaClient;
use mezaam_memory::MemoryStore;
use mezaam_outreach::OutreachEngine;
use mezaam_proactive::engine::ProactiveLlm;
use mezaam_recovery::{AttemptLedger, SocialRecoveryFlow, TrusteeStore};
use mezaam_relationships::{EmergentScheduler, InteractionSource};
use mezaam_router::Router;

use crate::{
    attachments, autonomous, briefings, calendar, client_log, digest, growth, health, imap, m5,
    mail_ingest, mail_sync, mailmap, memory, notification, oauth_google, oauth_venmail,
    opportunities, outreach, planner, recovery, relationships, search, skills, soul, stt_relay,
    tovbase, triage, tts_relay, turn, understanding,
};

/// Shared handler state. All handles are `Arc`-cheap to clone; the app
/// router clones them once per request.
#[derive(Clone)]
pub struct AppState {
    pub router: Arc<Router>,
    pub memory: Arc<dyn MemoryStore>,
    pub companion: Arc<Companion>,
    pub outreach: OutreachEngine,
    pub scheduler: EmergentScheduler,
    pub interactions: Arc<dyn InteractionSource>,
    pub resurfacing: ResurfacingState,
    pub attempts: Arc<dyn AttemptLedger>,
    pub trustees: Arc<dyn TrusteeStore>,
    pub social: SocialRecoveryFlow,
    /// Growth engine dependencies (LLM + public persona lookup).
    pub growth_llm: Arc<dyn GrowthLlm>,
    pub wikipedia: Arc<dyn WikipediaClient>,
    /// Proactive reasoning engine LLM (may share the same underlying provider).
    pub proactive_llm: Arc<dyn ProactiveLlm>,
    /// IMAP auto-detection resolver (shared, pooled HTTP + DNS clients).
    pub imap: imap::ImapState,
    /// Google OAuth proxy — mezaam.com holds the client_secret.
    pub oauth_google: oauth_google::OauthGoogleState,
    /// Venmail OTP auth proxy.
    pub oauth_venmail: oauth_venmail::OauthVenmailState,
    /// Stateless mail-ingest endpoint (direct-Gmail path, no Venmail).
    pub mail_ingest: mail_ingest::MailIngestState,
    /// Voice-first triage classifier (sender × relationship × rules).
    pub triage: triage::TriageState,
    /// Daily digest composer (morning flash cards + audio briefing).
    pub digest: digest::DigestState,
    /// Groq-powered newscaster briefings — personality + 3-card flash.
    pub briefings: briefings::BriefingsState,
    /// Skills framework — registry + per-tenant job runners.
    pub skills: skills::SkillsState,
    /// Shared opportunity catalog + per-user save/apply state.
    pub opportunities: opportunities::OpportunitiesState,
    /// Durable relationship-aware planner + action-plan review queue.
    pub planner: planner::PlannerState,
    /// Attachment metadata + blob (MinIO / filesystem) access.
    pub attachments: attachments::AttachmentsState,
    /// Gmail ingester — per-user sync loops, delta + apply surface.
    pub mail_sync: mail_sync::MailSyncState,
    /// Realtime STT relay (Speechmatics → Deepgram → Groq fallback).
    pub stt_relay: stt_relay::SttRelayConfig,
    /// Realtime TTS relay (Cartesia → Kokoro fallback).
    pub tts_relay: tts_relay::TtsRelayConfig,
    /// Tovbase (trustgate) sender enrichment — trust score, bio, profiles.
    pub tovbase: tovbase::TovbaseState,
}

impl axum::extract::FromRef<AppState> for tovbase::TovbaseState {
    fn from_ref(s: &AppState) -> Self {
        s.tovbase.clone()
    }
}

impl axum::extract::FromRef<AppState> for growth::GrowthState {
    fn from_ref(s: &AppState) -> Self {
        Self {
            llm: s.growth_llm.clone(),
            wikipedia: s.wikipedia.clone(),
        }
    }
}

impl axum::extract::FromRef<AppState> for mailmap::MailmapState {
    fn from_ref(s: &AppState) -> Self {
        Self {
            proactive_llm: s.proactive_llm.clone(),
            store: s.mail_sync.store.clone(),
        }
    }
}

pub fn build_app(state: AppState) -> AxumRouter {
    AxumRouter::new()
        .route("/healthz", get(health::healthz))
        // Single turn — goes through the companion so retrieval is attached.
        .route("/v1/turn", post(turn::handle_turn))
        .route("/v1/client/log", post(client_log::handle_client_log))
        // Notification relay — sends download link via Venmail SMTP.
        .route(
            "/v1/notify/download",
            post(notification::handle_send_download_link),
        )
        // Memory HTTP surface — capture, retrieve, forget, version.
        .route("/v1/memory/capture", post(memory::handle_capture))
        .route("/v1/memory/retrieve", post(memory::handle_retrieve))
        .route("/v1/memory/forget", post(memory::handle_forget))
        .route("/v1/memory/version", post(memory::handle_version))
        // M4 relationships.
        .route(
            "/v1/relationships/closeness",
            post(relationships::handle_closeness),
        )
        .route(
            "/v1/relationships/nudges/next",
            post(relationships::handle_nudge_step),
        )
        .route(
            "/v1/relationships/nudges/suppress",
            post(relationships::handle_nudge_suppress),
        )
        // M4 outreach.
        .route("/v1/outreach/draft", post(outreach::handle_draft_create))
        .route("/v1/outreach/approve", post(outreach::handle_approve))
        .route("/v1/outreach/dispatch", post(outreach::handle_dispatch))
        .route("/v1/outreach/discard", post(outreach::handle_discard))
        .route("/v1/outreach/pending", post(outreach::handle_pending))
        // M5 immersive loop.
        .route("/v1/checkin/plan", post(m5::handle_checkin_plan))
        .route("/v1/resurface", post(m5::handle_resurface))
        // Growth engine — career timeline, social presence, persona, recommendations.
        .route("/v1/growth/recommend", post(growth::handle_recommend))
        .route("/v1/growth/persona", post(growth::handle_persona))
        .route("/v1/growth/social", post(growth::handle_social))
        // Mail Memory Map + proactive suggestion loop.
        .route("/v1/mailmap/refresh", post(mailmap::handle_refresh))
        .route("/v1/proactive/tick", post(mailmap::handle_tick))
        .route(
            "/v1/proactive/suggestions",
            post(mailmap::handle_suggestions),
        )
        .route(
            "/v1/proactive/suggestions/:id/act",
            post(mailmap::handle_act),
        )
        .route(
            "/v1/proactive/suggestions/:id/dismiss",
            post(mailmap::handle_dismiss),
        )
        // M6 recovery + GDPR compliance.
        .route(
            "/v1/recovery/attempts/check",
            post(recovery::handle_attempts_check),
        )
        .route(
            "/v1/recovery/attempts/record",
            post(recovery::handle_attempts_record),
        )
        .route(
            "/v1/recovery/quiz/generate",
            post(recovery::handle_quiz_generate),
        )
        .route(
            "/v1/recovery/social/designate",
            post(recovery::handle_social_designate),
        )
        .route(
            "/v1/recovery/social/open",
            post(recovery::handle_social_open),
        )
        .route(
            "/v1/recovery/social/attest",
            post(recovery::handle_social_attest),
        )
        .route(
            "/v1/recovery/social/peek",
            post(recovery::handle_social_peek),
        )
        .route("/v1/compliance/export", post(recovery::handle_export))
        .route("/v1/compliance/delete", post(recovery::handle_delete))
        // Fast hybrid email search (full-text + trigram + semantic).
        .route("/v1/search", post(search::handle_search))
        .route("/v1/search/index", post(search::handle_index))
        .route(
            "/v1/planner/command_center",
            post(planner::handle_command_center),
        )
        .route(
            "/v1/planner/thread_draft",
            post(planner::handle_thread_draft),
        )
        .route("/v1/planner/ask", post(planner::handle_ask))
        .route(
            "/v1/action-plans/list",
            post(planner::handle_action_plans_list),
        )
        .route(
            "/v1/action-plans/feedback",
            post(planner::handle_action_plan_feedback),
        )
        // Soul profile — persistent model of who the user is.
        .route("/v1/soul/refresh", post(soul::handle_soul_refresh))
        .route("/v1/soul/get", post(soul::handle_soul_get))
        // Durable understanding: profiles, facts, commitments, corrections.
        .route(
            "/v1/understanding/upsert",
            post(understanding::handle_upsert),
        )
        .route("/v1/understanding/list", post(understanding::handle_list))
        .route(
            "/v1/understanding/correct",
            post(understanding::handle_correct),
        )
        .route(
            "/v1/understanding/corrections",
            post(understanding::handle_corrections),
        )
        .route(
            "/v1/understanding/forget",
            post(understanding::handle_forget),
        )
        .route(
            "/v1/understanding/hydrate",
            post(understanding::handle_hydrate),
        )
        // IMAP auto-detection (Mozilla ISPDB + DNS SRV + provider DB).
        .route("/v1/imap/autoconfig", post(imap::handle_autoconfig))
        // Google OAuth proxy — mezaam.com holds the client_secret.
        //
        // Flow: client POSTs /authorize → gets Google consent URL →
        // flutter_web_auth_2 opens it → Google redirects to /callback →
        // /callback issues 307 → mezaam://oauth-callback deep link →
        // client extracts code, POSTs /exchange → receives tokens.
        .route(
            "/v1/oauth/google/authorize",
            post(oauth_google::handle_authorize),
        )
        .route(
            "/v1/oauth/google/callback",
            get(oauth_google::handle_callback),
        )
        .route(
            "/v1/oauth/google/poll",
            post(oauth_google::handle_callback_poll),
        )
        .route(
            "/v1/oauth/google/exchange",
            post(oauth_google::handle_exchange),
        )
        .route(
            "/v1/oauth/google/refresh",
            post(oauth_google::handle_refresh),
        )
        // Venmail OTP auth proxy.
        .route(
            "/v1/oauth/venmail/request-otp",
            post(oauth_venmail::handle_request_otp),
        )
        .route(
            "/v1/oauth/venmail/verify-otp",
            post(oauth_venmail::handle_verify_otp),
        )
        .route("/v1/oauth/venmail/me", get(oauth_venmail::handle_me))
        // Stateless direct-Gmail / direct-IMAP ingest path.
        .route("/v1/mail/ingest", post(mail_ingest::handle_ingest))
        // Voice-first triage (sender × relationship × rules).
        .route("/v1/triage/classify", post(triage::handle_classify))
        .route("/v1/triage/digest", post(triage::handle_digest))
        // Daily digest composer (morning flash cards / audio briefing).
        .route("/v1/digest/compose", post(digest::handle_compose))
        // High-level generate: welcome briefing (phase 1) → real mail (phase 2).
        .route("/v1/digest/generate", post(digest::handle_generate))
        // Personality builder — one call, markdown output, client caches.
        .route(
            "/v1/personality/build",
            post(briefings::handle_personality_build),
        )
        // Three-card newscaster briefings (news / relationships / career).
        .route(
            "/v1/briefings/flashcards",
            post(briefings::handle_flashcards),
        )
        // Voice dive-in on a specific card.
        .route("/v1/briefings/ask", post(briefings::handle_ask))
        // Acknowledge briefed items so they're skipped on future runs.
        .route("/v1/briefings/ack", post(briefings::handle_ack_items))
        // Summarise a specific date range (classic mail view action).
        .route(
            "/v1/briefings/summarize_range",
            post(briefings::handle_summarize_range),
        )
        // Skills framework.
        .route("/v1/skills/list", get(skills::handle_list))
        .route("/v1/skills/invoke", post(skills::handle_invoke))
        .route("/v1/skills/jobs/get", post(skills::handle_job_get))
        .route("/v1/skills/jobs/recent", post(skills::handle_job_recent))
        .route("/v1/skills/jobs/approve", post(skills::handle_job_approve))
        .route("/v1/skills/jobs/cancel", post(skills::handle_job_cancel))
        // Shared opportunity catalog.
        .route("/v1/opportunities/list", post(opportunities::handle_list))
        .route("/v1/opportunities/get", post(opportunities::handle_get))
        .route("/v1/opportunities/save", post(opportunities::handle_save))
        // Attachment metadata + blob access.
        .route(
            "/v1/attachments/presign_put",
            post(attachments::handle_presign_put),
        )
        .route(
            "/v1/attachments/presign_get",
            post(attachments::handle_presign_get),
        )
        .route("/v1/attachments/confirm", post(attachments::handle_confirm))
        .route("/v1/attachments/upload", post(attachments::handle_upload))
        .route("/v1/attachments/list", post(attachments::handle_list))
        .route(
            "/v1/attachments/:user_id/:attachment_id/stream",
            get(attachments::handle_stream),
        )
        // Mail sync (Gmail ingester).
        .route("/v1/mail/accounts/add", post(mail_sync::handle_account_add))
        .route(
            "/v1/mail/accounts/revoke",
            post(mail_sync::handle_account_revoke),
        )
        .route(
            "/v1/mail/accounts/add_imap",
            post(mail_sync::handle_account_add_imap),
        )
        .route(
            "/v1/mail/accounts/test_imap",
            post(mail_sync::handle_test_imap),
        )
        .route("/v1/mail/sync/run", post(mail_sync::handle_sync_run))
        .route("/v1/mail/delta", post(mail_sync::handle_delta))
        .route("/v1/mail/apply", post(mail_sync::handle_apply))
        // Google Calendar bridge for accept_meeting / propose_time.
        // Same OAuth refresh token as Gmail; needs `calendar.events`.
        .route("/v1/calendar/insert", post(calendar::handle_insert))
        .route("/v1/calendar/respond", post(calendar::handle_respond))
        // Autonomous-action audit + undo. The chip in the app shell
        // calls these to render "Mezaam took N actions" and revert
        // any executed action while it's still inside its undo window.
        .route("/v1/autonomous/log", post(autonomous::handle_log))
        .route("/v1/autonomous/undo", post(autonomous::handle_undo))
        .route("/v1/autonomous/feedback", post(autonomous::handle_feedback))
        // Realtime voice relays — WebSocket. Keys stay on server; client
        // never sees provider credentials. See stt_relay.rs / tts_relay.rs.
        .route("/v1/stt/stream", get(stt_relay::handle_stream))
        .route("/v1/tts/stream", get(tts_relay::handle_stream))
        // Tovbase sender enrichment — trust score, bio, profile links.
        .route("/v1/tov/enrich", get(tovbase::enrich_handler))
        // Per-message fetch (Tier 3 full body + attachment metadata).
        .route(
            "/v1/mail/messages/:message_id",
            get(mail_sync::handle_message_get),
        )
        .with_state(state)
}

#[cfg(test)]
pub(crate) mod tests {
    //! Test fixtures shared by the handler-level tests. Constructs an
    //! `AppState` with in-memory everything (no mocks: real impls of
    //! `MemoryStore`, `PeopleGraph`, `L2/L3 caches`, `MockDeliverer`,
    //! `InMemoryContactHistory`). The fixtures also return a seeded
    //! `ConsentGrant` so outreach tests can drive the full flow without
    //! constructing one themselves.

    use super::*;

    use crate::growth::{NoopGrowthLlm, NoopWikipedia};
    use crate::mailmap::NoopProactiveLlm;
    use async_trait::async_trait;
    #[allow(unused_imports)]
    use async_trait::async_trait as _async_trait;
    use mezaam_cache::{
        InMemoryExactCache, InMemoryL2Cache, InMemoryL3Cache, RuleBasedClassifier, StaticTemplates,
    };
    use mezaam_companion::Companion;
    use mezaam_memory::{InMemoryStore, PersonId};
    use mezaam_outreach::{
        ConsentSource, InMemoryContactHistory, MessageDeliverer, MockDeliverer, OutreachEngine,
    };
    use mezaam_proto::{Channel, ConsentGrant, ConsentGrantId, DataType, UserId};
    use mezaam_recovery::{
        AttemptLedger, InMemoryAttemptLedger, InMemoryTrustees, SocialRecoveryFlow, TrusteeStore,
    };
    use mezaam_relationships::{
        EmergentScheduler, InteractionLog, InteractionSource, SchedulerCaps, SchedulerError,
    };
    use mezaam_router::{MockProvider, Router};
    use parking_lot::RwLock;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// A consent source backed by an in-memory map. Tests register grants
    /// before calling handlers.
    pub(crate) struct InMemoryConsent(pub RwLock<HashMap<ConsentGrantId, ConsentGrant>>);

    impl InMemoryConsent {
        pub fn new() -> Self {
            Self(RwLock::new(HashMap::new()))
        }
        pub fn insert(&self, g: ConsentGrant) {
            self.0.write().insert(g.id, g);
        }
    }

    #[async_trait]
    impl ConsentSource for InMemoryConsent {
        async fn grant(&self, id: ConsentGrantId) -> Option<ConsentGrant> {
            self.0.read().get(&id).cloned()
        }
    }

    /// Empty interaction source. Scheduler step with this returns None.
    struct EmptyInteractions;

    #[async_trait]
    impl InteractionSource for EmptyInteractions {
        async fn per_person_logs(
            &self,
            _user: UserId,
        ) -> Result<Vec<(PersonId, InteractionLog)>, SchedulerError> {
            Ok(vec![])
        }
    }

    /// Build the default test state. Returns just the state — callers
    /// that need a grant should use `state_with_active_grant`.
    pub fn state() -> AppState {
        build(None, false).0
    }

    /// Build state with an ACTIVE consent grant registered in-memory.
    /// Returns (state, grant).
    pub fn state_with_active_grant() -> (AppState, ConsentGrant) {
        let user = UserId::new();
        let grant = ConsentGrant {
            id: ConsentGrantId::new(),
            user_id: user,
            person_id: None,
            channel: Channel::WaExport,
            data_types: vec![DataType::ThreadSummary],
            granted_at_unix: 0,
            revoked_at_unix: None,
        };
        let (state, _) = build(Some(grant.clone()), false);
        (state, grant)
    }

    /// Build state with a REVOKED consent grant registered in-memory.
    pub fn state_with_revoked_grant() -> (AppState, ConsentGrant) {
        let user = UserId::new();
        let mut grant = ConsentGrant {
            id: ConsentGrantId::new(),
            user_id: user,
            person_id: None,
            channel: Channel::WaExport,
            data_types: vec![DataType::ThreadSummary],
            granted_at_unix: 0,
            revoked_at_unix: Some(1),
        };
        grant.revoked_at_unix = Some(1);
        let (state, _) = build(Some(grant.clone()), false);
        (state, grant)
    }

    fn build(grant: Option<ConsentGrant>, _unused: bool) -> (AppState, Arc<InMemoryConsent>) {
        let memory: Arc<InMemoryStore> = Arc::new(InMemoryStore::new());
        let l2 = Arc::new(InMemoryL2Cache::new());
        l2.seed_defaults();
        let router = Router::builder()
            .intent(Arc::new(RuleBasedClassifier))
            .l1(Arc::new(InMemoryExactCache::new()))
            .l2(l2)
            .l3(Arc::new(InMemoryL3Cache::new()))
            .l4(Arc::new(StaticTemplates))
            .fast(Arc::new(MockProvider::new("mock-fast").with_canned("hi")))
            .build();
        let router_arc = Arc::new(router.clone());
        let companion = Arc::new(Companion::new(memory.clone(), router));

        let consent = Arc::new(InMemoryConsent::new());
        if let Some(g) = grant {
            consent.insert(g);
        }
        let deliverer: Arc<dyn MessageDeliverer> = Arc::new(MockDeliverer::new("test-deliverer"));
        let history = Arc::new(InMemoryContactHistory::new());
        let outreach = OutreachEngine::new(consent.clone(), history, deliverer);

        let scheduler = EmergentScheduler::new(SchedulerCaps::default());
        let interactions: Arc<dyn InteractionSource> = Arc::new(EmptyInteractions);

        let resurfacing = ResurfacingState::new();
        let attempts: Arc<dyn AttemptLedger> = Arc::new(InMemoryAttemptLedger::new());
        let trustees: Arc<dyn TrusteeStore> = Arc::new(InMemoryTrustees::new());
        let social = SocialRecoveryFlow::new(trustees.clone());

        (
            AppState {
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
                growth_llm: Arc::new(NoopGrowthLlm),
                wikipedia: Arc::new(NoopWikipedia),
                proactive_llm: Arc::new(NoopProactiveLlm),
                imap: crate::imap::ImapState::new(),
                oauth_google: crate::oauth_google::OauthGoogleState::new(),
                oauth_venmail: crate::oauth_venmail::OauthVenmailState::new(),
                mail_ingest: crate::mail_ingest::MailIngestState::new(),
                triage: crate::triage::TriageState::new(),
                digest: crate::digest::DigestState::new(),
                briefings: crate::briefings::BriefingsState::new(),
                skills: crate::skills::SkillsState::new(mezaam_skills::SkillRegistry::new()),
                opportunities: crate::opportunities::OpportunitiesState::new(),
                planner: crate::planner::PlannerState::new(),
                attachments: crate::attachments::AttachmentsState::new(),
                mail_sync: crate::mail_sync::MailSyncState::new(
                    crate::oauth_google::OauthGoogleState::new(),
                ),
                stt_relay: crate::stt_relay::SttRelayConfig::default(),
                tts_relay: crate::tts_relay::TtsRelayConfig::default(),
                tovbase: crate::tovbase::TovbaseState::from_env(),
            },
            consent,
        )
    }
}
