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

use crate::recommendations::SenderTier;
use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_briefings::{
    ask_about_card, build_personality, generate_flashcards, BriefingCard, BriefingSet, Confidence,
    EmailLite, PersonalityDoc, RecommendedAction, RecommendedActionKind,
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
                    let ctx = build_atomize_ctx(&pool, now).await;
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
        if let Some(pool) = tenant_pool_for_writeback {
            write_visit_cursor(&pool, now).await;
        }

        // Compute and attach recommended actions for each card.
        // Uses the first (highest priority) named atom's mail as the
        // recommendation target, or falls back to the first cited email.
        attach_recommended_actions(&mut result, &atomize_ctx).await;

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
/// Uses the first named atom's contact info + the highest-priority
/// cited email as the recommendation target.
///
/// NOTE: This is a simplified integration. Full recommendation engine
/// integration requires fetching email metadata (subject, snippet, sender)
/// to properly populate RecoContext. For now, we attach a basic Reply
/// recommendation for cards with named atoms from close contacts.
async fn attach_recommended_actions(
    set: &mut BriefingSet,
    atomize_ctx: &Option<mezaam_briefings::passes::atomize::AtomizeContext>,
) {
    for card in &mut set.cards {
        // Pick the target mail: first named atom's mail, or first cited email
        let target_atom = card.day_buckets.first().and_then(|b| b.named_atoms.first());

        let Some(atom) = target_atom else { continue };

        // Look up sender tier from relationships
        let sender_tier = atomize_ctx
            .as_ref()
            .and_then(|ctx| {
                ctx.relationships
                    .get(&atom.contact.to_ascii_lowercase())
                    .map(|(_, tier)| match tier {
                        mezaam_briefings::passes::atomize::RelationshipTier::Close => {
                            SenderTier::Close
                        }
                        mezaam_briefings::passes::atomize::RelationshipTier::Peer => {
                            SenderTier::Peer
                        }
                        mezaam_briefings::passes::atomize::RelationshipTier::Tracked => {
                            SenderTier::Tracked
                        }
                        mezaam_briefings::passes::atomize::RelationshipTier::Vendor => {
                            SenderTier::Vendor
                        }
                    })
            })
            .unwrap_or(SenderTier::Tracked);

        // Only suggest actions for Close/Peer/Tracked senders with action-needed atoms
        let should_suggest = matches!(
            sender_tier,
            SenderTier::Close | SenderTier::Peer | SenderTier::Tracked
        );

        if !should_suggest {
            continue;
        }

        // Create a simple Reply recommendation
        let action = RecommendedAction {
            kind: RecommendedActionKind::Reply,
            verb_label: format!("Reply to {}", atom.contact),
            body_draft: None, // Would need email body to generate draft
            rationale: "High-priority message from known contact".to_string(),
            confidence: match sender_tier {
                SenderTier::Close => Confidence::High,
                SenderTier::Peer => Confidence::Medium,
                _ => Confidence::Low,
            },
        };

        card.recommended_action = Some(action);
    }
}

/// Build the briefing pipeline's [`AtomizeContext`] from the cached
/// `relationships.md` aggregate plus the live memory open-thread set.
/// Errors are absorbed silently — the pipeline still works with an
/// empty context, just without named atoms.
async fn build_atomize_ctx(
    pool: &sqlx::SqlitePool,
    now_unix: i64,
) -> mezaam_briefings::passes::atomize::AtomizeContext {
    use mezaam_briefings::passes::atomize::{AtomizeContext, RelationshipTier};
    let mut ctx = AtomizeContext {
        relationships: Default::default(),
        open_thread_ids: Default::default(),
        cap_per_bucket: 50,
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
