//! `/v1/briefings/*` and `/v1/personality/*` — AI briefing pipeline.
//!
//! Endpoints:
//!
//!   * `POST /v1/personality/build`
//!     Fetches the user's Gmail inbox via access_token, filters out bulk /
//!     news via the triage classifier, sends the important threads to Groq,
//!     and returns a `PersonalityDoc` (markdown).
//!
//!   * `POST /v1/briefings/flashcards`
//!     Runs the full multi-pass briefing pipeline:
//!       Phase 0 → Pass 1 (triage) → Phase 2 (body/attachment/link) →
//!       Passes 2-3 (summaries) → Passes 4-6 (synthesis) → Pass 7 (cards).
//!     Returns a `BriefingSet`: 3 caveman-style cards
//!     (personal, career, news_interests) with dive-in prompts.
//!
//!     If `emails` is supplied in the request, uses the legacy single-pass
//!     `generate_flashcards` instead (testing / Venmail-sourced path).
//!
//!   * `POST /v1/briefings/ask`
//!     Voice dive-in on a single card. Returns the spoken answer.

use std::sync::Arc;

use crate::recommendations::{recommend, RecoContext, SenderTier};
use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_briefings::{
    ask_about_card, build_personality, generate_flashcards, ActionPlan, ActionRisk, BriefingCard,
    BriefingSet, Confidence, EmailLite, FeedbackState, PersonalityDoc, ProviderOpPlan,
    RecommendedAction, RecommendedActionKind, UndoPlan,
};
use mezaam_router::{GroqProvider, LlmProvider};
use mezaam_triage::{classify, Bucket, EnvelopeSignals, HeaderFacts};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

// ── State ─────────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct BriefingsState {
    pub llm: Option<Arc<GroqProvider>>,
    /// Shared HTTP client for Gmail + link-fetch calls inside the pipeline.
    pub http_client: reqwest::Client,
    /// Tenant-scoped store. When present, the pipeline dedupes across
    /// runs and records briefed items. When absent (tests) dedup is a no-op.
    pub store: Option<mezaam_store::Store>,
}

impl BriefingsState {
    #[must_use]
    pub fn new() -> Self {
        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("briefings: failed to build HTTP client");
        Self {
            llm: GroqProvider::from_env().map(Arc::new),
            http_client,
            store: None,
        }
    }

    #[must_use]
    pub fn with_provider(provider: Arc<GroqProvider>) -> Self {
        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("briefings: failed to build HTTP client");
        Self {
            llm: Some(provider),
            http_client,
            store: None,
        }
    }

    #[must_use]
    pub fn with_store(mut self, store: mezaam_store::Store) -> Self {
        self.store = Some(store);
        self
    }
}

impl Default for BriefingsState {
    fn default() -> Self {
        Self::new()
    }
}

impl axum::extract::FromRef<crate::app::AppState> for BriefingsState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.briefings.clone()
    }
}

// ── Errors ────────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum BriefingsHttpError {
    #[error("LLM provider not configured (GROQ_API_KEY missing)")]
    LlmUnavailable,
    #[error("Gmail fetch failed: {0}")]
    Gmail(String),
    #[error("LLM error: {0}")]
    Llm(String),
    #[error("invalid request: {0}")]
    Invalid(String),
}

impl IntoResponse for BriefingsHttpError {
    fn into_response(self) -> axum::response::Response {
        let code = match &self {
            Self::LlmUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::Gmail(_) => StatusCode::BAD_GATEWAY,
            Self::Llm(_) => StatusCode::BAD_GATEWAY,
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
        };
        (code, Json(serde_json::json!({ "error": self.to_string() }))).into_response()
    }
}

// ── /v1/personality/build ─────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct PersonalityBuildRequest {
    pub user_id: String,
    pub access_token: String,
    #[serde(default)]
    pub emails: Option<Vec<EmailLite>>,
}

#[derive(Debug, Serialize)]
pub struct PersonalityBuildResponse {
    pub personality: PersonalityDoc,
}

pub async fn handle_personality_build(
    State(state): State<BriefingsState>,
    Json(req): Json<PersonalityBuildRequest>,
) -> Result<Json<PersonalityBuildResponse>, BriefingsHttpError> {
    let llm = state
        .llm
        .as_ref()
        .ok_or(BriefingsHttpError::LlmUnavailable)?;
    let now = now_unix();

    let emails = match req.emails {
        Some(e) => e,
        None => fetch_gmail_lite(&req.access_token, &state.http_client, 60).await?,
    };

    if emails.is_empty() {
        return Err(BriefingsHttpError::Invalid(
            "no emails available to build personality".into(),
        ));
    }

    let important: Vec<EmailLite> = emails
        .iter()
        .filter(|e| !e.is_news_or_bulk)
        .take(20)
        .cloned()
        .collect();
    let recent: Vec<EmailLite> = emails.iter().take(40).cloned().collect();

    tracing::info!(
        user_id = %req.user_id,
        important = important.len(),
        recent = recent.len(),
        "personality/build: calling Groq"
    );

    let doc = build_personality(&important, &recent, llm.as_ref() as &dyn LlmProvider, now)
        .await
        .map_err(|e| BriefingsHttpError::Llm(e.to_string()))?;

    Ok(Json(PersonalityBuildResponse { personality: doc }))
}

// ── /v1/briefings/flashcards ──────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct FlashcardsRequest {
    pub user_id: String,
    pub access_token: String,
    #[serde(default)]
    pub personality_md: String,
    /// User preference for "mails per category per day bucket".
    /// Product default is 20; clients may tune within 5..=50.
    #[serde(default)]
    pub briefing_card_cap: Option<u32>,
    /// Pre-supplied emails — enables the legacy single-pass path (for testing).
    /// When absent the full pipeline runs against Gmail.
    #[serde(default)]
    pub emails: Option<Vec<EmailLite>>,
}

#[derive(Debug, Serialize)]
pub struct FlashcardsResponse {
    pub briefing: BriefingSet,
}

pub async fn handle_flashcards(
    State(state): State<BriefingsState>,
    Json(req): Json<FlashcardsRequest>,
) -> Result<Json<FlashcardsResponse>, BriefingsHttpError> {
    let llm = state
        .llm
        .as_ref()
        .ok_or(BriefingsHttpError::LlmUnavailable)?;
    let now = now_unix();

    let set = if let Some(emails) = req.emails {
        // ── Testing / pre-supplied path (legacy single-pass) ──────────────────
        if emails.is_empty() {
            return Err(BriefingsHttpError::Invalid("no emails provided".into()));
        }
        tracing::info!(
            user_id = %req.user_id,
            count = emails.len(),
            "briefings/flashcards: legacy single-pass (pre-supplied emails)"
        );
        let recent: Vec<EmailLite> = emails.into_iter().take(50).collect();
        generate_flashcards(
            &req.personality_md,
            &recent,
            llm.as_ref() as &dyn LlmProvider,
            now,
        )
        .await
        .map_err(|e| BriefingsHttpError::Llm(e.to_string()))?
    } else {
        // ── Full multi-pass pipeline ──────────────────────────────────────────
        tracing::info!(
            user_id = %req.user_id,
            has_personality = !req.personality_md.trim().is_empty(),
            "briefings/flashcards: running full pipeline"
        );

        // Resolve tenant pool + build a dedup store when the gateway
        // has persistence wired. A missing store just means no cross-run
        // dedup on this call.
        let briefed = match &state.store {
            Some(store) => match store.tenant(&req.user_id).await {
                Ok(t) => Some(mezaam_store::SqliteBriefedItemStore::new(t.pool)),
                Err(e) => {
                    tracing::warn!("briefings: tenant resolve failed: {e}");
                    None
                }
            },
            None => None,
        };
        let dedup_ref: Option<&dyn mezaam_store::BriefedItemStore> = briefed
            .as_ref()
            .map(|b| b as &dyn mezaam_store::BriefedItemStore);

        // Build the AtomizeContext from the cached relationships.md /
        // memory.md views and the per-tenant since-last-visit cursor.
        // Each helper degrades to empty on error so a doc-builder
        // hiccup never blocks the briefing.
        let (atomize_ctx, prev_unix, tenant_pool_for_writeback) = match &state.store {
            Some(store) => match store.tenant(&req.user_id).await {
                Ok(t) => {
                    let pool = t.pool.clone();
                    let cap = req.briefing_card_cap.unwrap_or(20).clamp(5, 50);
                    let ctx = build_atomize_ctx(&pool, now, cap).await;
                    let prev = read_visit_cursor(&pool).await;
                    (Some(ctx), prev, Some(pool))
                }
                Err(_) => (None, None, None),
            },
            None => (None, None, None),
        };

        let opts = mezaam_briefings::pipeline::BriefingOptions {
            atomize_ctx: atomize_ctx.clone(),
            previous_briefing_unix: prev_unix,
        };

        let mut result = mezaam_briefings::pipeline::run_with_options(
            &req.access_token,
            &req.personality_md,
            llm.as_ref() as &dyn LlmProvider,
            &state.http_client,
            now,
            dedup_ref,
            mezaam_briefings::pipeline::RangeFilter::default(),
            opts,
        )
        .await
        .map_err(|e| BriefingsHttpError::Llm(e.to_string()))?;

        // Write back the visit cursor on the success path so the next
        // call carries an accurate "since last visit" header.
        if let Some(pool) = tenant_pool_for_writeback.as_ref() {
            write_visit_cursor(&pool, now).await;
        }

        // Compute and attach recommended actions for each card.
        // Uses the first (highest priority) named atom's mail as the
        // recommendation target, or falls back to the first cited email.
        attach_recommended_actions(
            &mut result,
            &atomize_ctx,
            tenant_pool_for_writeback.as_ref(),
        )
        .await;

        result
    };

    Ok(Json(FlashcardsResponse { briefing: set }))
}

/// Read the most recent visit timestamp across all categories. The
/// per-category granularity is recorded but the briefing endpoint
/// surfaces a single "since last visit" anchor, so we collapse to MAX.
async fn read_visit_cursor(pool: &sqlx::SqlitePool) -> Option<i64> {
    let row: Result<Option<(i64,)>, sqlx::Error> =
        sqlx::query_as("SELECT MAX(last_briefing_unix) FROM briefing_visit_cursor")
            .fetch_optional(pool)
            .await;
    match row {
        Ok(Some((v,))) if v > 0 => Some(v),
        _ => None,
    }
}

async fn write_visit_cursor(pool: &sqlx::SqlitePool, now_unix: i64) {
    for cat in ["personal", "career", "news_interests"] {
        let _ = sqlx::query(
            r"INSERT INTO briefing_visit_cursor
                (category, last_briefing_unix, generated_at_unix)
              VALUES (?, ?, ?)
              ON CONFLICT(category) DO UPDATE SET
                last_briefing_unix = excluded.last_briefing_unix,
                generated_at_unix  = excluded.generated_at_unix",
        )
        .bind(cat)
        .bind(now_unix)
        .bind(now_unix)
        .execute(pool)
        .await;
    }
}

/// Compute and attach recommended actions to each briefing card.
/// Uses the first named atom's mail when possible, then falls back to
/// the first cited email. The recommendation itself is backed by the
/// synced `message_envelope` row so the UI doesn't show generic actions
/// detached from the actual sender, subject, bulk status, or unsubscribe
/// capability.
async fn attach_recommended_actions(
    set: &mut BriefingSet,
    atomize_ctx: &Option<mezaam_briefings::passes::atomize::AtomizeContext>,
    pool: Option<&sqlx::SqlitePool>,
) {
    for card in &mut set.cards {
        let Some(mail_id) = target_mail_id(card) else {
            continue;
        };
        let Some(pool) = pool else { continue };
        let Some(meta) = load_recommendation_meta(pool, &mail_id).await else {
            continue;
        };

        let target_atom = card
            .day_buckets
            .iter()
            .flat_map(|b| b.named_atoms.iter())
            .find(|atom| atom.mail_id == mail_id);
        let sender_tier = sender_tier_for(&meta.from_address, target_atom, atomize_ctx);
        let action_needed = target_atom
            .map(|atom| {
                matches!(
                    atom.reason_tier,
                    mezaam_briefings::flashcards::ReasonTier::Action
                        | mezaam_briefings::flashcards::ReasonTier::ActiveThread
                        | mezaam_briefings::flashcards::ReasonTier::OpenAsk
                )
            })
            .unwrap_or_else(|| looks_action_needed(&meta.subject, &meta.body_preview));

        let ctx = RecoContext {
            sender_address: &meta.from_address,
            sender_voice_tag: target_atom.map(|atom| atom.contact.as_str()),
            sender_tier,
            subject: &meta.subject,
            snippet: &meta.body_preview,
            urgency: if action_needed { "high" } else { "normal" },
            action_needed,
            is_bulk: meta.is_bulk,
            has_unsubscribe_url: meta.has_unsubscribe_url,
            thread_has_open_ask: target_atom
                .map(|atom| {
                    matches!(
                        atom.reason_tier,
                        mezaam_briefings::flashcards::ReasonTier::OpenAsk
                    )
                })
                .unwrap_or(false),
            responder_count: meta.responder_count,
            looks_like_meeting: looks_like_meeting_request(&meta.subject, &meta.body_preview),
            calendar_invite: None,
        };

        if let Some(action) = recommend(&ctx) {
            card.recommended_action = Some(to_briefing_action(action, &mail_id, &meta));
        }
    }
}

#[derive(Debug, Clone)]
struct RecommendationMailMeta {
    thread_id: String,
    subject: String,
    body_preview: String,
    from_address: String,
    is_bulk: bool,
    has_unsubscribe_url: bool,
    responder_count: u32,
}

async fn load_recommendation_meta(
    pool: &sqlx::SqlitePool,
    mail_id: &str,
) -> Option<RecommendationMailMeta> {
    use sqlx::Row as _;

    let row = sqlx::query(
        r"SELECT thread_id, subject, body_preview, from_address, to_addresses, cc_addresses,
                 is_bulk, unsubscribe_url
          FROM message_envelope
          WHERE id = ?",
    )
    .bind(mail_id)
    .fetch_optional(pool)
    .await
    .ok()??;

    let to_addresses: String = row.get("to_addresses");
    let cc_addresses: String = row.get("cc_addresses");
    let responder_count = 1 + json_array_len(&to_addresses) + json_array_len(&cc_addresses);

    Some(RecommendationMailMeta {
        thread_id: row.get("thread_id"),
        subject: row.get("subject"),
        body_preview: row.get("body_preview"),
        from_address: row.get("from_address"),
        is_bulk: row.get::<i64, _>("is_bulk") != 0,
        has_unsubscribe_url: row
            .get::<Option<String>, _>("unsubscribe_url")
            .is_some_and(|url| !url.trim().is_empty()),
        responder_count,
    })
}

fn target_mail_id(card: &BriefingCard) -> Option<String> {
    card.day_buckets
        .iter()
        .flat_map(|bucket| bucket.named_atoms.iter().map(|atom| atom.mail_id.clone()))
        .next()
        .or_else(|| card.cited_email_ids.first().cloned())
        .or_else(|| {
            card.day_buckets
                .iter()
                .flat_map(|bucket| bucket.source_mail_ids.iter().cloned())
                .next()
        })
}

fn sender_tier_for(
    from_address: &str,
    target_atom: Option<&mezaam_briefings::flashcards::NamedAtom>,
    atomize_ctx: &Option<mezaam_briefings::passes::atomize::AtomizeContext>,
) -> SenderTier {
    let Some(ctx) = atomize_ctx else {
        return SenderTier::Tracked;
    };
    if let Some((_, tier)) = ctx.relationships.get(&from_address.to_ascii_lowercase()) {
        return map_relationship_tier(*tier);
    }
    let Some(atom) = target_atom else {
        return SenderTier::Tracked;
    };
    let contact = atom.contact.to_ascii_lowercase();
    ctx.relationships
        .values()
        .find(|(voice_tag, _)| voice_tag.to_ascii_lowercase() == contact)
        .map(|(_, tier)| map_relationship_tier(*tier))
        .unwrap_or(SenderTier::Tracked)
}

fn map_relationship_tier(tier: mezaam_briefings::passes::atomize::RelationshipTier) -> SenderTier {
    match tier {
        mezaam_briefings::passes::atomize::RelationshipTier::Close => SenderTier::Close,
        mezaam_briefings::passes::atomize::RelationshipTier::Peer => SenderTier::Peer,
        mezaam_briefings::passes::atomize::RelationshipTier::Tracked => SenderTier::Tracked,
        mezaam_briefings::passes::atomize::RelationshipTier::Vendor => SenderTier::Vendor,
    }
}

fn looks_action_needed(subject: &str, snippet: &str) -> bool {
    let text = format!("{subject} {snippet}").to_ascii_lowercase();
    [
        "action required",
        "can you",
        "could you",
        "please",
        "need your",
        "waiting on",
        "approval",
        "review",
        "respond",
        "reply",
        "?",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn looks_like_meeting_request(subject: &str, snippet: &str) -> bool {
    let text = format!("{subject} {snippet}").to_ascii_lowercase();
    [
        "meeting",
        "calendar",
        "invite",
        "zoom",
        "google meet",
        "call",
        "sync",
        "coffee",
        "availability",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn json_array_len(raw: &str) -> u32 {
    serde_json::from_str::<Vec<Value>>(raw)
        .map(|items| items.len() as u32)
        .unwrap_or(0)
}

fn to_briefing_action(
    action: crate::recommendations::RecommendedAction,
    mail_id: &str,
    meta: &RecommendationMailMeta,
) -> RecommendedAction {
    let provider_op = provider_op_for_action(&action, mail_id, meta);
    let op_name = provider_op.op.clone();
    let confidence = match action.confidence {
        crate::recommendations::Confidence::High => Confidence::High,
        crate::recommendations::Confidence::Medium => Confidence::Medium,
        crate::recommendations::Confidence::Low => Confidence::Low,
    };
    let body_draft = action.body_draft.clone();
    RecommendedAction {
        kind: match action.kind {
            crate::recommendations::RecommendedActionKind::Reply => RecommendedActionKind::Reply,
            crate::recommendations::RecommendedActionKind::ReplyAll => {
                RecommendedActionKind::ReplyAll
            }
            crate::recommendations::RecommendedActionKind::Decline => {
                RecommendedActionKind::Decline
            }
            crate::recommendations::RecommendedActionKind::AcceptMeeting => {
                RecommendedActionKind::AcceptMeeting
            }
            crate::recommendations::RecommendedActionKind::ProposeTime => {
                RecommendedActionKind::ProposeTime
            }
            crate::recommendations::RecommendedActionKind::Archive => {
                RecommendedActionKind::Archive
            }
            crate::recommendations::RecommendedActionKind::Snooze => RecommendedActionKind::Snooze,
            crate::recommendations::RecommendedActionKind::Unsubscribe => {
                RecommendedActionKind::Unsubscribe
            }
            crate::recommendations::RecommendedActionKind::ForwardTo => {
                RecommendedActionKind::ForwardTo
            }
            crate::recommendations::RecommendedActionKind::MarkDone => {
                RecommendedActionKind::MarkDone
            }
        },
        verb_label: action.verb_label,
        body_draft: body_draft.clone(),
        rationale: action.rationale.clone(),
        confidence,
        action_plan: Some(ActionPlan {
            id: uuid::Uuid::new_v4().to_string(),
            action_type: op_name.clone(),
            risk: risk_for_provider_op(&op_name),
            confidence,
            requires_approval: requires_approval(&op_name),
            recipients: recipients_for_action(&op_name, meta),
            draft: body_draft,
            provider_ops: vec![provider_op],
            citations: vec![mail_id.to_owned()],
            reasoning_summary: action.rationale,
            undo_plan: undo_plan_for_action(&op_name),
            expires_at_unix: None,
            feedback_state: FeedbackState::Unreviewed,
        }),
    }
}

fn provider_op_for_action(
    action: &crate::recommendations::RecommendedAction,
    mail_id: &str,
    meta: &RecommendationMailMeta,
) -> ProviderOpPlan {
    let op = match action.kind {
        crate::recommendations::RecommendedActionKind::Reply => "send_reply",
        crate::recommendations::RecommendedActionKind::ReplyAll => "send_reply_all",
        crate::recommendations::RecommendedActionKind::Decline => "send_reply",
        crate::recommendations::RecommendedActionKind::AcceptMeeting => "accept_meeting",
        crate::recommendations::RecommendedActionKind::ProposeTime => "propose_time",
        crate::recommendations::RecommendedActionKind::Archive => "archive",
        crate::recommendations::RecommendedActionKind::Snooze => "snooze",
        crate::recommendations::RecommendedActionKind::Unsubscribe => "unsubscribe",
        crate::recommendations::RecommendedActionKind::ForwardTo => "forward_to_contact",
        crate::recommendations::RecommendedActionKind::MarkDone => "mark_read",
    }
    .to_owned();
    let mut payload = serde_json::json!({
        "message_id": mail_id,
        "thread_id": meta.thread_id,
        "subject": meta.subject,
        "to": meta.from_address,
        "body": action.body_draft,
    });
    if let Some(calendar_payload) = &action.calendar_payload {
        payload["calendar_payload"] = serde_json::to_value(calendar_payload).unwrap_or(Value::Null);
    }
    ProviderOpPlan {
        provider: "mail".to_owned(),
        op,
        payload,
    }
}

fn risk_for_provider_op(op: &str) -> ActionRisk {
    match op {
        "archive" | "mark_read" | "snooze" => ActionRisk::Low,
        "unsubscribe" | "propose_time" | "accept_meeting" | "schedule_meeting"
        | "decline_meeting" => ActionRisk::Medium,
        "send_reply" | "send_reply_all" | "forward_to_contact" => ActionRisk::High,
        _ => ActionRisk::Medium,
    }
}

fn requires_approval(op: &str) -> bool {
    matches!(
        op,
        "send_reply"
            | "send_reply_all"
            | "forward_to_contact"
            | "unsubscribe"
            | "propose_time"
            | "accept_meeting"
            | "schedule_meeting"
            | "decline_meeting"
    )
}

fn recipients_for_action(op: &str, meta: &RecommendationMailMeta) -> Vec<String> {
    if matches!(
        op,
        "send_reply" | "send_reply_all" | "forward_to_contact" | "propose_time" | "decline_meeting"
    ) {
        vec![meta.from_address.clone()]
    } else {
        Vec::new()
    }
}

fn undo_plan_for_action(op: &str) -> Option<UndoPlan> {
    match op {
        "archive" | "mark_read" | "snooze" => Some(UndoPlan {
            available: true,
            description: "Can be reversed while the local provider action is still queued."
                .to_owned(),
        }),
        "unsubscribe" => Some(UndoPlan {
            available: false,
            description: "Unsubscribe requests cannot be reliably undone once accepted upstream."
                .to_owned(),
        }),
        _ => None,
    }
}

/// Build the briefing pipeline's [`AtomizeContext`] from the cached
/// `relationships.md` aggregate plus the live memory open-thread set.
/// Errors are absorbed silently — the pipeline still works with an
/// empty context, just without named atoms.
async fn build_atomize_ctx(
    pool: &sqlx::SqlitePool,
    now_unix: i64,
    cap_per_bucket: u32,
) -> mezaam_briefings::passes::atomize::AtomizeContext {
    use mezaam_briefings::passes::atomize::{AtomizeContext, RelationshipTier};
    let mut ctx = AtomizeContext {
        relationships: Default::default(),
        open_thread_ids: Default::default(),
        cap_per_bucket,
        force_day_bucket: false,
        tz_offset_secs: 0,
    };
    if let Ok(contacts) = crate::relationships_doc::aggregate_for_atomize(pool, now_unix).await {
        for c in contacts {
            ctx.relationships.insert(
                c.address.to_ascii_lowercase(),
                (c.voice_tag, RelationshipTier::from_label(c.tier)),
            );
        }
    }
    if let Ok(set) = crate::memory_doc::open_thread_ids(pool, now_unix).await {
        ctx.open_thread_ids = set;
    }
    if let Ok(doc) = crate::memory_doc::build(pool, now_unix).await {
        let _ = sqlx::query(
            r"INSERT INTO cached_doc (kind, version, markdown, generated_at_unix, inputs_hash)
              VALUES ('memory', ?, ?, ?, ?)
              ON CONFLICT(kind, version) DO UPDATE SET
                markdown = excluded.markdown,
                generated_at_unix = excluded.generated_at_unix,
                inputs_hash = excluded.inputs_hash",
        )
        .bind(now_unix)
        .bind(doc.markdown)
        .bind(doc.generated_at_unix)
        .bind(format!(
            "active:{}:open:{}:closed:{}",
            doc.active_count, doc.open_ask_count, doc.recently_closed_count
        ))
        .execute(pool)
        .await;
    }
    ctx
}

// ── /v1/briefings/summarize_range ─────────────────────────────────────────────
// Classic mail view sends this when the user taps "Summarise unread in
// range". Same pipeline as /flashcards but with an explicit Gmail date
// window + optional label ids instead of the default "newer_than:90d".

#[derive(Debug, Deserialize)]
pub struct SummariseRangeRequest {
    pub user_id: String,
    pub access_token: String,
    #[serde(default)]
    pub personality_md: String,
    pub from_unix: i64,
    pub to_unix: i64,
    #[serde(default)]
    pub label_ids: Vec<String>,
}

pub async fn handle_summarize_range(
    State(state): State<BriefingsState>,
    Json(req): Json<SummariseRangeRequest>,
) -> Result<Json<FlashcardsResponse>, BriefingsHttpError> {
    let llm = state
        .llm
        .as_ref()
        .ok_or(BriefingsHttpError::LlmUnavailable)?;
    let now = now_unix();

    if req.from_unix >= req.to_unix {
        return Err(BriefingsHttpError::Invalid(
            "from_unix must be < to_unix".into(),
        ));
    }

    let briefed = match &state.store {
        Some(store) => match store.tenant(&req.user_id).await {
            Ok(t) => Some(mezaam_store::SqliteBriefedItemStore::new(t.pool)),
            Err(e) => {
                tracing::warn!("summarize_range: tenant resolve failed: {e}");
                None
            }
        },
        None => None,
    };
    let dedup_ref: Option<&dyn mezaam_store::BriefedItemStore> = briefed
        .as_ref()
        .map(|b| b as &dyn mezaam_store::BriefedItemStore);

    let range = mezaam_briefings::pipeline::RangeFilter {
        from_unix: Some(req.from_unix),
        to_unix: Some(req.to_unix),
        label_ids: req.label_ids,
    };

    let set = mezaam_briefings::pipeline::run_with_range(
        &req.access_token,
        &req.personality_md,
        llm.as_ref() as &dyn LlmProvider,
        &state.http_client,
        now,
        dedup_ref,
        range,
    )
    .await
    .map_err(|e| BriefingsHttpError::Llm(e.to_string()))?;

    Ok(Json(FlashcardsResponse { briefing: set }))
}

// ── /v1/briefings/ack ─────────────────────────────────────────────────────────
// Client marks one or more email ids as "acted on"; pipeline hard-skips
// them on future runs. Safe to call multiple times.

#[derive(Debug, Deserialize)]
pub struct AckRequest {
    pub user_id: String,
    #[serde(default)]
    pub email_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct AckResponse {
    pub acknowledged: usize,
}

pub async fn handle_ack_items(
    State(state): State<BriefingsState>,
    Json(req): Json<AckRequest>,
) -> Result<Json<AckResponse>, BriefingsHttpError> {
    let store = state
        .store
        .as_ref()
        .ok_or_else(|| BriefingsHttpError::Invalid("persistence not configured".into()))?;
    let tenant = store
        .tenant(&req.user_id)
        .await
        .map_err(|e| BriefingsHttpError::Invalid(format!("tenant resolve: {e}")))?;

    use mezaam_store::BriefedItemStore as _;
    let s = mezaam_store::SqliteBriefedItemStore::new(tenant.pool);
    s.ack_items("email", &req.email_ids)
        .await
        .map_err(|e| BriefingsHttpError::Invalid(e.to_string()))?;

    Ok(Json(AckResponse {
        acknowledged: req.email_ids.len(),
    }))
}

// ── /v1/briefings/ask ─────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct AskRequest {
    pub user_id: String,
    pub card: BriefingCard,
    pub question: String,
    #[serde(default)]
    pub personality_md: String,
    #[serde(default)]
    pub cited_emails: Vec<EmailLite>,
}

#[derive(Debug, Serialize)]
pub struct AskResponse {
    pub spoken_answer: String,
}

pub async fn handle_ask(
    State(state): State<BriefingsState>,
    Json(req): Json<AskRequest>,
) -> Result<Json<AskResponse>, BriefingsHttpError> {
    let llm = state
        .llm
        .as_ref()
        .ok_or(BriefingsHttpError::LlmUnavailable)?;

    if req.question.trim().is_empty() {
        return Err(BriefingsHttpError::Invalid("empty question".into()));
    }

    let answer = ask_about_card(
        &req.card,
        &req.question,
        &req.personality_md,
        &req.cited_emails,
        llm.as_ref() as &dyn LlmProvider,
    )
    .await
    .map_err(|e| BriefingsHttpError::Llm(e.to_string()))?;

    Ok(Json(AskResponse {
        spoken_answer: answer,
    }))
}

// ── Gmail → EmailLite adapter (for personality building) ─────────────────────

/// Pull up to `limit` recent inbox messages for personality building.
/// Uses `format=metadata` — snippet only, no full body.
async fn fetch_gmail_lite(
    token: &str,
    client: &reqwest::Client,
    limit: usize,
) -> Result<Vec<EmailLite>, BriefingsHttpError> {
    let limit = limit.clamp(1, 60);

    let list: Value = client
        .get("https://gmail.googleapis.com/gmail/v1/users/me/messages")
        .bearer_auth(token)
        .query(&[
            ("maxResults", limit.to_string().as_str()),
            ("labelIds", "INBOX"),
            ("q", "newer_than:90d"),
        ])
        .send()
        .await
        .map_err(|e| BriefingsHttpError::Gmail(e.to_string()))?
        .json()
        .await
        .map_err(|e| BriefingsHttpError::Gmail(format!("list parse: {e}")))?;

    let ids: Vec<String> = list["messages"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    if ids.is_empty() {
        return Ok(vec![]);
    }

    let fetch_futs = ids.iter().take(limit).map(|id| {
        let c = client.clone();
        let t = token.to_owned();
        let i = id.clone();
        async move {
            c.get(format!(
                "https://gmail.googleapis.com/gmail/v1/users/me/messages/{i}"
            ))
            .bearer_auth(&t)
            .query(&[
                ("format", "metadata"),
                ("metadataHeaders", "From"),
                ("metadataHeaders", "Subject"),
                ("metadataHeaders", "Date"),
                ("metadataHeaders", "List-Unsubscribe"),
                ("metadataHeaders", "Precedence"),
                ("metadataHeaders", "In-Reply-To"),
            ])
            .send()
            .await?
            .json::<Value>()
            .await
        }
    });

    let raw: Vec<Value> = futures::future::join_all(fetch_futs)
        .await
        .into_iter()
        .filter_map(Result::ok)
        .collect();

    let mut out = Vec::with_capacity(raw.len());
    for msg in raw {
        if let Some(lite) = adapt_gmail_message(&msg) {
            out.push(lite);
        }
    }
    Ok(out)
}

fn adapt_gmail_message(msg: &Value) -> Option<EmailLite> {
    let id = msg["id"].as_str()?.to_owned();
    let thread_id = msg["threadId"].as_str().unwrap_or("").to_owned();
    let snippet = msg["snippet"].as_str().unwrap_or("").to_owned();
    let headers = msg["payload"]["headers"].as_array()?;

    let mut from = String::new();
    let mut subject = String::new();
    let mut list_unsub: Option<String> = None;
    let mut precedence_bulk = false;
    let mut in_reply_to: Option<String> = None;

    for h in headers {
        match h["name"].as_str().unwrap_or("").to_lowercase().as_str() {
            "from" => from = h["value"].as_str().unwrap_or("").to_owned(),
            "subject" => subject = h["value"].as_str().unwrap_or("").to_owned(),
            "list-unsubscribe" => list_unsub = Some(h["value"].as_str().unwrap_or("").to_owned()),
            "precedence" => {
                let v = h["value"].as_str().unwrap_or("").to_lowercase();
                if matches!(v.as_str(), "bulk" | "list" | "junk") {
                    precedence_bulk = true;
                }
            }
            "in-reply-to" => in_reply_to = Some(h["value"].as_str().unwrap_or("").to_owned()),
            _ => {}
        }
    }

    if from.is_empty() {
        return None;
    }

    let from_address = extract_address(&from);
    let from_display = extract_display(&from);
    let from_domain = from_address
        .split('@')
        .nth(1)
        .unwrap_or("")
        .trim_end_matches('>')
        .to_lowercase();

    let signals = EnvelopeSignals {
        headers: HeaderFacts {
            subject: subject.clone(),
            from_address: from.clone(),
            list_unsubscribe: list_unsub,
            precedence_bulk,
            in_reply_to,
            dmarc_pass: true,
        },
        relationship: None,
        from_domain,
        body_text: String::new(),
    };
    let verdict = classify(&signals);
    let is_news_or_bulk = matches!(
        verdict.bucket,
        Bucket::Newsletter | Bucket::Promo | Bucket::Commerce | Bucket::Noise
    );

    let date_unix = msg["internalDate"]
        .as_str()
        .and_then(|s| s.parse::<i64>().ok())
        .map(|ms| ms / 1000)
        .unwrap_or(0);

    Some(EmailLite {
        id,
        thread_id,
        from_display,
        from_address,
        subject,
        snippet,
        date_unix,
        is_news_or_bulk,
    })
}

fn extract_display(from: &str) -> String {
    if let Some(bracket) = from.find('<') {
        let d = from[..bracket].trim().trim_matches('"').to_owned();
        if d.is_empty() {
            from.to_owned()
        } else {
            d
        }
    } else {
        from.to_owned()
    }
}

fn extract_address(from: &str) -> String {
    if let Some(start) = from.find('<') {
        if let Some(end) = from.rfind('>') {
            return from[start + 1..end].trim().to_owned();
        }
    }
    from.trim().to_owned()
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> RecommendationMailMeta {
        RecommendationMailMeta {
            thread_id: "thread-1".to_owned(),
            subject: "Planning".to_owned(),
            body_preview: "Can you make Tuesday?".to_owned(),
            from_address: "ada@example.com".to_owned(),
            is_bulk: false,
            has_unsubscribe_url: false,
            responder_count: 1,
        }
    }

    #[test]
    fn provider_op_preserves_calendar_payload() {
        let action = crate::recommendations::RecommendedAction {
            kind: crate::recommendations::RecommendedActionKind::AcceptMeeting,
            verb_label: "Accept invite from Ada".to_owned(),
            body_draft: Some("Ada, locked in.".to_owned()),
            rationale: "Known peer sent a concrete invite.".to_owned(),
            confidence: crate::recommendations::Confidence::High,
            calendar_payload: Some(crate::recommendations::CalendarPayload {
                summary: "Planning".to_owned(),
                description: Some("Roadmap sync".to_owned()),
                location: Some("Meet".to_owned()),
                start_unix: 1_777_125_600,
                end_unix: 1_777_129_200,
                organizer_email: Some("ada@example.com".to_owned()),
                attendees: vec!["me@example.com".to_owned(), "ada@example.com".to_owned()],
                source_ical_uid: Some("uid-abc@example.com".to_owned()),
            }),
        };

        let provider_op = provider_op_for_action(&action, "msg-1", &meta());

        assert_eq!(provider_op.op, "accept_meeting");
        assert_eq!(
            provider_op
                .payload
                .pointer("/calendar_payload/source_ical_uid")
                .and_then(Value::as_str),
            Some("uid-abc@example.com")
        );
        assert_eq!(
            provider_op
                .payload
                .pointer("/calendar_payload/attendees/1")
                .and_then(Value::as_str),
            Some("ada@example.com")
        );
    }
}
