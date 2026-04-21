//! `/v1/briefings/*` and `/v1/personality/*` — Groq-powered newscaster flash cards.
//!
//! Endpoints:
//!
//!   * `POST /v1/personality/build`
//!     Fetches the user's Gmail inbox (via their access token), filters
//!     out bulk/news via the triage classifier, sends the important
//!     ~20 threads plus up to 40 most-recent emails to Groq, and
//!     returns a `PersonalityDoc` (markdown).
//!
//!   * `POST /v1/briefings/flashcards`
//!     Takes the personality markdown + the last 20 emails (or pulls
//!     them fresh via access_token) and returns a `BriefingSet`: three
//!     newscaster-style cards (news, relationships, career) with
//!     dive-in prompts.
//!
//!   * `POST /v1/briefings/ask`
//!     Voice dive-in on a single card. Returns the spoken answer.
//!
//! All three endpoints degrade gracefully: if no Groq key is
//! configured, they return `503` with an error body the client can
//! surface as a "briefings unavailable" chip.

use std::sync::Arc;

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_briefings::{
    ask_about_card, build_personality, generate_flashcards, BriefingCard, BriefingSet, EmailLite,
    PersonalityDoc,
};
use mezaam_router::{GroqProvider, LlmProvider};
use mezaam_triage::{classify, Bucket, EnvelopeSignals, HeaderFacts};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

// ── State ─────────────────────────────────────────────────────────────────

/// Shared briefings state — holds the Groq provider if one is
/// configured in the environment. When `llm` is `None`, every briefing
/// endpoint returns 503 so clients can show "LLM unavailable" rather
/// than silently failing.
#[derive(Clone)]
pub struct BriefingsState {
    pub llm: Option<Arc<GroqProvider>>,
}

impl BriefingsState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            llm: GroqProvider::from_env().map(Arc::new),
        }
    }

    /// Explicit injection — used by tests.
    #[must_use]
    pub fn with_provider(provider: Arc<GroqProvider>) -> Self {
        Self {
            llm: Some(provider),
        }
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

// ── Errors ────────────────────────────────────────────────────────────────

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
        (
            code,
            Json(serde_json::json!({
                "error": self.to_string(),
            })),
        )
            .into_response()
    }
}

// ── /v1/personality/build ─────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct PersonalityBuildRequest {
    pub user_id: String,
    /// Google OAuth access token. Required — we pull the user's inbox.
    pub access_token: String,
    /// Optional pre-supplied emails. When present, we skip the Gmail
    /// fetch and use these directly (for testing, or clients that
    /// prefer to pass their own set, e.g. Venmail-sourced).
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
    let llm = state.llm.as_ref().ok_or(BriefingsHttpError::LlmUnavailable)?;

    let now = now_unix();
    let emails = match req.emails {
        Some(e) => e,
        None => fetch_gmail_lite(&req.access_token, 60).await?,
    };

    if emails.is_empty() {
        return Err(BriefingsHttpError::Invalid(
            "no emails available to build personality".into(),
        ));
    }

    // Partition: important (non-news/bulk) vs. recent mix.
    let important: Vec<EmailLite> =
        emails.iter().filter(|e| !e.is_news_or_bulk).take(20).cloned().collect();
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

// ── /v1/briefings/flashcards ──────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct FlashcardsRequest {
    pub user_id: String,
    /// Google OAuth access token. Required — we pull the user's inbox.
    pub access_token: String,
    /// Client-cached personality.md. Leave empty for an LLM that has
    /// to infer from emails alone (lower quality, still works).
    #[serde(default)]
    pub personality_md: String,
    /// Optional pre-supplied emails.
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
    let llm = state.llm.as_ref().ok_or(BriefingsHttpError::LlmUnavailable)?;
    let now = now_unix();
    let emails = match req.emails {
        Some(e) => e,
        None => fetch_gmail_lite(&req.access_token, 20).await?,
    };

    if emails.is_empty() {
        return Err(BriefingsHttpError::Invalid(
            "no emails available for briefing".into(),
        ));
    }

    // Only send the most recent 20 to the LLM.
    let recent_20: Vec<EmailLite> = emails.into_iter().take(20).collect();

    tracing::info!(
        user_id = %req.user_id,
        email_count = recent_20.len(),
        has_personality = !req.personality_md.trim().is_empty(),
        "briefings/flashcards: calling Groq"
    );

    let set = generate_flashcards(&req.personality_md, &recent_20, llm.as_ref() as &dyn LlmProvider, now)
        .await
        .map_err(|e| BriefingsHttpError::Llm(e.to_string()))?;

    Ok(Json(FlashcardsResponse { briefing: set }))
}

// ── /v1/briefings/ask ─────────────────────────────────────────────────────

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
    let llm = state.llm.as_ref().ok_or(BriefingsHttpError::LlmUnavailable)?;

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

// ── Gmail → EmailLite adapter ─────────────────────────────────────────────

/// Pull up to `limit` (max 60) most-recent inbox messages from Gmail
/// and adapt to `EmailLite` with triage-derived `is_news_or_bulk`.
async fn fetch_gmail_lite(
    token: &str,
    limit: usize,
) -> Result<Vec<EmailLite>, BriefingsHttpError> {
    let limit = limit.min(60).max(1);

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| BriefingsHttpError::Gmail(e.to_string()))?;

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

    // Fetch metadata + snippet in parallel (capped at `limit`).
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
            "list-unsubscribe" => {
                list_unsub = Some(h["value"].as_str().unwrap_or("").to_owned());
            }
            "precedence" => {
                let v = h["value"].as_str().unwrap_or("").to_lowercase();
                if v == "bulk" || v == "list" || v == "junk" {
                    precedence_bulk = true;
                }
            }
            "in-reply-to" => {
                in_reply_to = Some(h["value"].as_str().unwrap_or("").to_owned());
            }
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

    // Run triage to flag bulk / news / promo.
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
        Bucket::Newsletter | Bucket::Promo | Bucket::Noise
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
