//! Durable planner + action-plan endpoints.
//!
//! The planner is intentionally conservative for the Gmail beta: it can
//! propose, draft, and explain, but execution still goes through the
//! offline-first mail outbound queue and `/v1/mail/apply`.

use crate::openai::{DeepSeekPlanner, OpenAiResponsesPlanner};
use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_briefings::{
    ActionPlan, ActionRisk, Confidence, FeedbackState, ProviderOpPlan, UndoPlan,
};
use mezaam_router::{ChatMessage, GroqProvider, Role};
use mezaam_store::{now_unix, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::sync::Arc;
use thiserror::Error;
use uuid::Uuid;

#[derive(Clone)]
pub struct PlannerState {
    pub store: Option<Store>,
    pub openai: Option<Arc<OpenAiResponsesPlanner>>,
    pub deepseek: Option<Arc<DeepSeekPlanner>>,
    pub groq: Option<Arc<GroqProvider>>,
}

impl PlannerState {
    pub fn new() -> Self {
        Self {
            store: None,
            openai: None,
            deepseek: None,
            groq: None,
        }
    }

    pub fn with_store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_groq(mut self, groq: Option<Arc<GroqProvider>>) -> Self {
        self.groq = groq;
        self
    }

    pub fn with_openai(mut self, openai: Option<OpenAiResponsesPlanner>) -> Self {
        self.openai = openai.map(Arc::new);
        self
    }

    pub fn with_deepseek(mut self, deepseek: Option<DeepSeekPlanner>) -> Self {
        self.deepseek = deepseek.map(Arc::new);
        self
    }
}

impl Default for PlannerState {
    fn default() -> Self {
        Self::new()
    }
}

impl axum::extract::FromRef<crate::app::AppState> for PlannerState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.planner.clone()
    }
}

#[derive(Debug, Error)]
pub enum PlannerError {
    #[error("persistence not configured")]
    NoStore,
    #[error("invalid request: {0}")]
    BadRequest(String),
    #[error("planner row not found")]
    NotFound,
    #[error("db: {0}")]
    Db(String),
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
}

impl IntoResponse for PlannerError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::BadRequest(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Db(_) | Self::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(serde_json::json!({ "error": self.to_string() })),
        )
            .into_response()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionPlanRecord {
    #[serde(flatten)]
    pub plan: ActionPlan,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planner_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    pub created_at_unix: i64,
    pub updated_at_unix: i64,
}

#[derive(Debug, Deserialize)]
pub struct ActionPlanListRequest {
    pub user_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub include_reviewed: bool,
    #[serde(default = "default_limit")]
    pub limit: u32,
}

#[derive(Debug, Serialize)]
pub struct ActionPlanListResponse {
    pub plans: Vec<ActionPlanRecord>,
}

#[derive(Debug, Deserialize)]
pub struct ActionPlanFeedbackRequest {
    pub user_id: String,
    pub action_plan_id: String,
    pub feedback_state: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ActionPlanFeedbackResponse {
    pub plan: ActionPlanRecord,
}

#[derive(Debug, Deserialize)]
pub struct ThreadDraftRequest {
    pub user_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub message_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub intent: Option<String>,
    #[serde(default)]
    pub tone: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ThreadDraftResponse {
    pub plan: ActionPlanRecord,
}

#[derive(Debug, Deserialize)]
pub struct CommandCenterRequest {
    pub user_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: u32,
}

#[derive(Debug, Serialize)]
pub struct CommandCenterResponse {
    pub model_version: String,
    pub semantic_available: bool,
    pub action_plans: Vec<ActionPlanRecord>,
    pub summary: Value,
}

#[derive(Debug, Deserialize)]
pub struct AskRequest {
    pub user_id: String,
    pub question: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: u32,
}

#[derive(Debug, Serialize)]
pub struct AskResponse {
    pub answer: String,
    pub citations: Vec<String>,
    pub action_plans: Vec<ActionPlanRecord>,
    pub model_version: String,
}

fn default_limit() -> u32 {
    20
}

pub async fn handle_action_plans_list(
    State(state): State<PlannerState>,
    Json(req): Json<ActionPlanListRequest>,
) -> Result<Json<ActionPlanListResponse>, PlannerError> {
    let store = state.store.as_ref().ok_or(PlannerError::NoStore)?;
    let tenant = store.tenant(validate_user_id(&req.user_id)?).await?;
    let limit = i64::from(req.limit.clamp(1, 50));
    let rows = sqlx::query(
        r"SELECT id, planner_run_id, account_id, thread_id, message_id, type, risk,
                 confidence, requires_approval, recipients_json, draft,
                 provider_ops_json, citations_json, reasoning_summary,
                 undo_plan_json, expires_at_unix, feedback_state,
                 created_at_unix, updated_at_unix
          FROM action_plan
          WHERE (? IS NULL OR account_id = ?)
            AND (? IS NULL OR thread_id = ?)
            AND (? = 1 OR feedback_state = 'unreviewed')
          ORDER BY updated_at_unix DESC
          LIMIT ?",
    )
    .bind(req.account_id.as_deref())
    .bind(req.account_id.as_deref())
    .bind(req.thread_id.as_deref())
    .bind(req.thread_id.as_deref())
    .bind(if req.include_reviewed { 1_i64 } else { 0_i64 })
    .bind(limit)
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?;

    Ok(Json(ActionPlanListResponse {
        plans: rows.into_iter().filter_map(row_to_record).collect(),
    }))
}

pub async fn handle_action_plan_feedback(
    State(state): State<PlannerState>,
    Json(req): Json<ActionPlanFeedbackRequest>,
) -> Result<Json<ActionPlanFeedbackResponse>, PlannerError> {
    let feedback = parse_feedback(&req.feedback_state)?;
    let store = state.store.as_ref().ok_or(PlannerError::NoStore)?;
    let tenant = store.tenant(validate_user_id(&req.user_id)?).await?;
    let now = now_unix();
    let changed = sqlx::query(
        "UPDATE action_plan SET feedback_state = ?, feedback_note = ?, updated_at_unix = ? WHERE id = ?",
    )
    .bind(feedback_to_str(feedback))
    .bind(req.note.as_deref().unwrap_or(""))
    .bind(now)
    .bind(req.action_plan_id.trim())
    .execute(&tenant.pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?;
    if changed.rows_affected() == 0 {
        return Err(PlannerError::NotFound);
    }
    let plan = load_plan(&tenant.pool, req.action_plan_id.trim()).await?;
    Ok(Json(ActionPlanFeedbackResponse { plan }))
}

pub async fn handle_thread_draft(
    State(state): State<PlannerState>,
    Json(req): Json<ThreadDraftRequest>,
) -> Result<Json<ThreadDraftResponse>, PlannerError> {
    let store = state.store.as_ref().ok_or(PlannerError::NoStore)?;
    let tenant = store.tenant(validate_user_id(&req.user_id)?).await?;
    let account_id = req
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let context = load_thread_context(
        &tenant.pool,
        account_id,
        req.message_id.as_deref(),
        req.thread_id.as_deref(),
    )
    .await?;

    let (draft, model_version, reasoning) =
        draft_reply(&state, &context, req.intent.as_deref(), req.tone.as_deref()).await;
    let plan = build_reply_plan(&context, draft, model_version.clone(), reasoning);
    let record = persist_plan(
        &tenant.pool,
        "thread_draft",
        &model_version,
        &context.input_summary(),
        account_id
            .map(str::to_owned)
            .or_else(|| Some(context.account_id.clone())),
        Some(context.thread_id.clone()),
        Some(context.message_id.clone()),
        plan,
    )
    .await?;
    Ok(Json(ThreadDraftResponse { plan: record }))
}

pub async fn handle_command_center(
    State(state): State<PlannerState>,
    Json(req): Json<CommandCenterRequest>,
) -> Result<Json<CommandCenterResponse>, PlannerError> {
    let store = state.store.as_ref().ok_or(PlannerError::NoStore)?;
    let tenant = store.tenant(validate_user_id(&req.user_id)?).await?;
    let limit = i64::from(req.limit.clamp(1, 25));
    let rows = sqlx::query(
        r"SELECT COUNT(*) AS total,
                 SUM(CASE WHEN unread = 1 AND folder = 'inbox' THEN 1 ELSE 0 END) AS unread_inbox,
                 SUM(CASE WHEN is_bulk = 1 AND folder = 'inbox' THEN 1 ELSE 0 END) AS safe_clear,
                 COUNT(DISTINCT lower(from_domain)) AS domains
          FROM message_envelope
          WHERE (? IS NULL OR account_id = ?)",
    )
    .bind(req.account_id.as_deref())
    .bind(req.account_id.as_deref())
    .fetch_one(&tenant.pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?;

    let existing = latest_plans(&tenant.pool, req.account_id.as_deref(), limit).await?;
    let semantic_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM semantic_embedding")
        .fetch_one(&tenant.pool)
        .await
        .unwrap_or(0);
    Ok(Json(CommandCenterResponse {
        model_version: planner_model_version(&state),
        semantic_available: semantic_count > 0,
        action_plans: existing,
        summary: serde_json::json!({
            "total_messages": rows.get::<i64, _>("total"),
            "unread_inbox": rows.get::<Option<i64>, _>("unread_inbox").unwrap_or(0),
            "safe_clear_candidates": rows.get::<Option<i64>, _>("safe_clear").unwrap_or(0),
            "relationship_domains": rows.get::<i64, _>("domains"),
        }),
    }))
}

pub async fn handle_ask(
    State(state): State<PlannerState>,
    Json(req): Json<AskRequest>,
) -> Result<Json<AskResponse>, PlannerError> {
    let store = state.store.as_ref().ok_or(PlannerError::NoStore)?;
    let tenant = store.tenant(validate_user_id(&req.user_id)?).await?;
    let q = req.question.trim();
    if q.is_empty() {
        return Err(PlannerError::BadRequest("question is empty".into()));
    }
    let rows = sqlx::query(
        r"SELECT id, thread_id, subject, body_preview, from_address, sent_at_unix
          FROM message_envelope
          WHERE (? IS NULL OR account_id = ?)
            AND (lower(subject || ' ' || body_preview || ' ' || from_address) LIKE ?)
          ORDER BY sent_at_unix DESC
          LIMIT ?",
    )
    .bind(req.account_id.as_deref())
    .bind(req.account_id.as_deref())
    .bind(format!("%{}%", escape_like(&q.to_ascii_lowercase())))
    .bind(i64::from(req.limit.clamp(1, 10)))
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?;

    let citations = rows
        .iter()
        .filter_map(|r| r.try_get::<String, _>("id").ok())
        .collect::<Vec<_>>();
    let answer = if rows.is_empty() {
        "I could not find synced mail that supports an answer yet.".to_owned()
    } else {
        let subjects = rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>("subject").ok())
            .filter(|s| !s.trim().is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join("; ");
        format!(
            "I found {} cited thread(s). Most relevant: {subjects}",
            rows.len()
        )
    };
    Ok(Json(AskResponse {
        answer,
        citations,
        action_plans: Vec::new(),
        model_version: planner_model_version(&state),
    }))
}

#[derive(Debug, Clone)]
struct ThreadContext {
    account_id: String,
    message_id: String,
    thread_id: String,
    subject: String,
    from_address: String,
    body_preview: String,
}

impl ThreadContext {
    fn input_summary(&self) -> String {
        format!(
            "thread={} message={} from={} subject={}",
            self.thread_id, self.message_id, self.from_address, self.subject
        )
    }
}

async fn load_thread_context(
    pool: &sqlx::SqlitePool,
    account_id: Option<&str>,
    message_id: Option<&str>,
    thread_id: Option<&str>,
) -> Result<ThreadContext, PlannerError> {
    let row = if let Some(message_id) = message_id.map(str::trim).filter(|s| !s.is_empty()) {
        sqlx::query(
            r"SELECT account_id, id, thread_id, subject, from_address, body_preview
              FROM message_envelope
              WHERE id = ? AND (? IS NULL OR account_id = ?)
              ORDER BY sent_at_unix DESC LIMIT 1",
        )
        .bind(message_id)
        .bind(account_id)
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| PlannerError::Db(e.to_string()))?
    } else if let Some(thread_id) = thread_id.map(str::trim).filter(|s| !s.is_empty()) {
        sqlx::query(
            r"SELECT account_id, id, thread_id, subject, from_address, body_preview
              FROM message_envelope
              WHERE thread_id = ? AND (? IS NULL OR account_id = ?)
              ORDER BY sent_at_unix DESC LIMIT 1",
        )
        .bind(thread_id)
        .bind(account_id)
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| PlannerError::Db(e.to_string()))?
    } else {
        return Err(PlannerError::BadRequest(
            "message_id or thread_id is required".into(),
        ));
    };

    let row = row.ok_or(PlannerError::NotFound)?;
    Ok(ThreadContext {
        account_id: row.get("account_id"),
        message_id: row.get("id"),
        thread_id: row.get("thread_id"),
        subject: row.get("subject"),
        from_address: row.get("from_address"),
        body_preview: row.get("body_preview"),
    })
}

async fn draft_reply(
    state: &PlannerState,
    ctx: &ThreadContext,
    intent: Option<&str>,
    tone: Option<&str>,
) -> (String, String, String) {
    if let Some(openai) = &state.openai {
        let user = planner_user_prompt(ctx, intent, tone);
        let messages = [
            ChatMessage {
                role: Role::System,
                content: planner_system_prompt(),
            },
            ChatMessage {
                role: Role::User,
                content: user,
            },
        ];
        if let Ok(resp) = openai
            .complete_json(&messages, "thread_draft", thread_draft_schema(), 650)
            .await
        {
            if let Ok(v) = serde_json::from_str::<Value>(&resp.text) {
                if let Some((draft, reasoning)) = parse_draft_json(&v) {
                    return (draft, resp.provider, reasoning);
                }
            }
        }
    }
    if let Some(groq) = &state.groq {
        let user = planner_user_prompt(ctx, intent, tone);
        let messages = [
            ChatMessage {
                role: Role::System,
                content: planner_system_prompt(),
            },
            ChatMessage {
                role: Role::User,
                content: user,
            },
        ];
        if let Ok(resp) = groq.complete_json(&messages, true, Some(500)).await {
            if let Ok(v) = serde_json::from_str::<Value>(&resp.text) {
                if let Some((draft, reasoning)) = parse_draft_json(&v) {
                    return (draft, resp.provider, reasoning);
                }
            }
        }
    }
    if let Some(deepseek) = &state.deepseek {
        let user = planner_user_prompt(ctx, intent, tone);
        let messages = [
            ChatMessage {
                role: Role::System,
                content: planner_system_prompt(),
            },
            ChatMessage {
                role: Role::User,
                content: user,
            },
        ];
        if let Ok(resp) = deepseek.complete_json(&messages, 650).await {
            if let Ok(v) = serde_json::from_str::<Value>(&resp.text) {
                if let Some((draft, reasoning)) = parse_draft_json(&v) {
                    return (draft, resp.provider, reasoning);
                }
            }
        }
    }
    (
        fallback_draft(ctx, intent),
        "deterministic-v1".to_owned(),
        "Drafted from the cited message preview; no model provider was available or returned valid JSON."
            .to_owned(),
    )
}

fn planner_system_prompt() -> String {
    "You are Mezaam's relationship-aware email planner. Draft only from the supplied thread context, never invent facts, never claim an action is complete, and always require approval for human replies. Return JSON with draft and reasoning.".into()
}

fn planner_user_prompt(ctx: &ThreadContext, intent: Option<&str>, tone: Option<&str>) -> String {
    format!(
        "Draft a concise email reply.\nSubject: {}\nFrom: {}\nPreview: {}\nIntent: {}\nTone: {}\nReturn JSON with draft and reasoning.",
        ctx.subject,
        ctx.from_address,
        ctx.body_preview,
        intent.unwrap_or("reply helpfully"),
        tone.unwrap_or("natural and professional")
    )
}

fn thread_draft_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["draft", "reasoning"],
        "properties": {
            "draft": {
                "type": "string",
                "minLength": 1,
                "description": "The email body only. No subject line."
            },
            "reasoning": {
                "type": "string",
                "minLength": 1,
                "description": "Short user-facing explanation grounded in citations."
            }
        }
    })
}

fn parse_draft_json(v: &Value) -> Option<(String, String)> {
    let draft = v
        .get("draft")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let reasoning = v
        .get("reasoning")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Drafted from cited thread context.");
    Some((draft.to_owned(), reasoning.to_owned()))
}

fn fallback_draft(ctx: &ThreadContext, intent: Option<&str>) -> String {
    let intent = intent.unwrap_or("respond");
    format!(
        "Hi,\n\nThanks for the note about {}. I saw your message and will {}. I will follow up with the right details shortly.\n\nBest,",
        empty_as(&ctx.subject, "this"),
        intent
    )
}

fn build_reply_plan(
    ctx: &ThreadContext,
    draft: String,
    model_version: String,
    reasoning: String,
) -> ActionPlan {
    let citations = vec![ctx.message_id.clone()];
    let payload = serde_json::json!({
        "message_id": ctx.message_id,
        "thread_id": ctx.thread_id,
        "subject": ctx.subject,
        "to": ctx.from_address,
        "body": draft,
        "citations": citations,
        "model_version": model_version,
    });
    ActionPlan {
        id: format!("plan_{}", Uuid::new_v4()),
        action_type: "send_reply".to_owned(),
        risk: ActionRisk::High,
        confidence: Confidence::Medium,
        requires_approval: true,
        recipients: vec![ctx.from_address.clone()],
        draft: Some(draft),
        provider_ops: vec![ProviderOpPlan {
            provider: "mail".to_owned(),
            op: "send_reply".to_owned(),
            payload,
        }],
        citations,
        reasoning_summary: reasoning,
        undo_plan: Some(UndoPlan {
            available: false,
            description: "Human replies cannot be silently undone after provider send.".into(),
        }),
        expires_at_unix: None,
        feedback_state: FeedbackState::Unreviewed,
    }
}

async fn persist_plan(
    pool: &sqlx::SqlitePool,
    run_type: &str,
    model_version: &str,
    input_summary: &str,
    account_id: Option<String>,
    thread_id: Option<String>,
    message_id: Option<String>,
    plan: ActionPlan,
) -> Result<ActionPlanRecord, PlannerError> {
    let now = now_unix();
    let planner_run_id = format!("run_{}", Uuid::new_v4());
    let output_json = serde_json::to_string(&plan).unwrap_or_else(|_| "{}".into());
    sqlx::query(
        r"INSERT INTO planner_run
            (id, run_type, provider, model_version, input_summary, input_hash,
             output_json, created_at_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&planner_run_id)
    .bind(run_type)
    .bind(provider_from_model(model_version))
    .bind(model_version)
    .bind(input_summary)
    .bind(sha256_hex(input_summary))
    .bind(&output_json)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?;
    insert_plan_row(
        pool,
        Some(&planner_run_id),
        account_id.as_deref(),
        thread_id.as_deref(),
        message_id.as_deref(),
        &plan,
        now,
    )
    .await?;
    load_plan(pool, &plan.id).await
}

async fn insert_plan_row(
    pool: &sqlx::SqlitePool,
    planner_run_id: Option<&str>,
    account_id: Option<&str>,
    thread_id: Option<&str>,
    message_id: Option<&str>,
    plan: &ActionPlan,
    now: i64,
) -> Result<(), PlannerError> {
    sqlx::query(
        r"INSERT INTO action_plan
            (id, planner_run_id, account_id, thread_id, message_id, type, risk,
             confidence, requires_approval, recipients_json, draft,
             provider_ops_json, citations_json, reasoning_summary, undo_plan_json,
             expires_at_unix, feedback_state, created_at_unix, updated_at_unix)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
          ON CONFLICT(id) DO UPDATE SET
             feedback_state = excluded.feedback_state,
             updated_at_unix = excluded.updated_at_unix",
    )
    .bind(&plan.id)
    .bind(planner_run_id)
    .bind(account_id)
    .bind(thread_id)
    .bind(message_id)
    .bind(&plan.action_type)
    .bind(risk_to_str(plan.risk))
    .bind(confidence_to_str(plan.confidence))
    .bind(if plan.requires_approval { 1_i64 } else { 0_i64 })
    .bind(serde_json::to_string(&plan.recipients).unwrap_or_else(|_| "[]".into()))
    .bind(plan.draft.as_deref())
    .bind(serde_json::to_string(&plan.provider_ops).unwrap_or_else(|_| "[]".into()))
    .bind(serde_json::to_string(&plan.citations).unwrap_or_else(|_| "[]".into()))
    .bind(&plan.reasoning_summary)
    .bind(
        plan.undo_plan
            .as_ref()
            .and_then(|u| serde_json::to_string(u).ok()),
    )
    .bind(plan.expires_at_unix)
    .bind(feedback_to_str(plan.feedback_state))
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?;
    Ok(())
}

async fn load_plan(
    pool: &sqlx::SqlitePool,
    plan_id: &str,
) -> Result<ActionPlanRecord, PlannerError> {
    let row = sqlx::query(
        r"SELECT id, planner_run_id, account_id, thread_id, message_id, type, risk,
                 confidence, requires_approval, recipients_json, draft,
                 provider_ops_json, citations_json, reasoning_summary,
                 undo_plan_json, expires_at_unix, feedback_state,
                 created_at_unix, updated_at_unix
          FROM action_plan WHERE id = ?",
    )
    .bind(plan_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?
    .ok_or(PlannerError::NotFound)?;
    row_to_record(row).ok_or_else(|| PlannerError::Db("invalid action_plan row".into()))
}

async fn latest_plans(
    pool: &sqlx::SqlitePool,
    account_id: Option<&str>,
    limit: i64,
) -> Result<Vec<ActionPlanRecord>, PlannerError> {
    let rows = sqlx::query(
        r"SELECT id, planner_run_id, account_id, thread_id, message_id, type, risk,
                 confidence, requires_approval, recipients_json, draft,
                 provider_ops_json, citations_json, reasoning_summary,
                 undo_plan_json, expires_at_unix, feedback_state,
                 created_at_unix, updated_at_unix
          FROM action_plan
          WHERE feedback_state = 'unreviewed'
            AND (? IS NULL OR account_id = ?)
          ORDER BY updated_at_unix DESC
          LIMIT ?",
    )
    .bind(account_id)
    .bind(account_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| PlannerError::Db(e.to_string()))?;
    Ok(rows.into_iter().filter_map(row_to_record).collect())
}

fn row_to_record(row: sqlx::sqlite::SqliteRow) -> Option<ActionPlanRecord> {
    let recipients = json_vec(row.get::<String, _>("recipients_json"));
    let provider_ops = json_provider_ops(row.get::<String, _>("provider_ops_json"));
    let citations = json_vec(row.get::<String, _>("citations_json"));
    let undo_plan = row
        .get::<Option<String>, _>("undo_plan_json")
        .and_then(|s| serde_json::from_str::<UndoPlan>(&s).ok());
    Some(ActionPlanRecord {
        plan: ActionPlan {
            id: row.get("id"),
            action_type: row.get("type"),
            risk: parse_risk(&row.get::<String, _>("risk")),
            confidence: parse_confidence(&row.get::<String, _>("confidence")),
            requires_approval: row.get::<i64, _>("requires_approval") != 0,
            recipients,
            draft: row.get("draft"),
            provider_ops,
            citations,
            reasoning_summary: row.get("reasoning_summary"),
            undo_plan,
            expires_at_unix: row.get("expires_at_unix"),
            feedback_state: parse_feedback_lossy(&row.get::<String, _>("feedback_state")),
        },
        planner_run_id: row.get("planner_run_id"),
        account_id: row.get("account_id"),
        thread_id: row.get("thread_id"),
        message_id: row.get("message_id"),
        created_at_unix: row.get("created_at_unix"),
        updated_at_unix: row.get("updated_at_unix"),
    })
}

fn validate_user_id(raw: &str) -> Result<&str, PlannerError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(PlannerError::BadRequest("user_id is empty".into()));
    }
    Ok(s)
}

fn json_vec(raw: String) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default()
}

fn json_provider_ops(raw: String) -> Vec<ProviderOpPlan> {
    serde_json::from_str::<Vec<ProviderOpPlan>>(&raw).unwrap_or_default()
}

fn risk_to_str(risk: ActionRisk) -> &'static str {
    match risk {
        ActionRisk::Low => "low",
        ActionRisk::Medium => "medium",
        ActionRisk::High => "high",
    }
}

fn parse_risk(raw: &str) -> ActionRisk {
    match raw {
        "low" => ActionRisk::Low,
        "high" => ActionRisk::High,
        _ => ActionRisk::Medium,
    }
}

fn confidence_to_str(c: Confidence) -> &'static str {
    match c {
        Confidence::High => "high",
        Confidence::Medium => "medium",
        Confidence::Low => "low",
    }
}

fn parse_confidence(raw: &str) -> Confidence {
    match raw {
        "high" => Confidence::High,
        "low" => Confidence::Low,
        _ => Confidence::Medium,
    }
}

fn feedback_to_str(f: FeedbackState) -> &'static str {
    match f {
        FeedbackState::Unreviewed => "unreviewed",
        FeedbackState::Approved => "approved",
        FeedbackState::Edited => "edited",
        FeedbackState::Rejected => "rejected",
    }
}

fn parse_feedback(raw: &str) -> Result<FeedbackState, PlannerError> {
    match raw.trim() {
        "unreviewed" => Ok(FeedbackState::Unreviewed),
        "approved" => Ok(FeedbackState::Approved),
        "edited" => Ok(FeedbackState::Edited),
        "rejected" => Ok(FeedbackState::Rejected),
        other => Err(PlannerError::BadRequest(format!(
            "unsupported feedback_state {other}"
        ))),
    }
}

fn parse_feedback_lossy(raw: &str) -> FeedbackState {
    parse_feedback(raw).unwrap_or(FeedbackState::Unreviewed)
}

fn planner_model_version(state: &PlannerState) -> String {
    if let Some(openai) = &state.openai {
        openai.model_version()
    } else if state.groq.is_some() {
        "groq-json".to_owned()
    } else if let Some(deepseek) = &state.deepseek {
        deepseek.model_version()
    } else {
        "deterministic-v1".to_owned()
    }
}

fn provider_from_model(model_version: &str) -> &'static str {
    if model_version.starts_with("openai") {
        "openai"
    } else if model_version.starts_with("deepseek") {
        "deepseek"
    } else if model_version.starts_with("groq") {
        "groq"
    } else {
        "deterministic"
    }
}

fn sha256_hex(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    hex::encode(hasher.finalize())
}

fn escape_like(raw: &str) -> String {
    raw.replace('\\', r"\\")
        .replace('%', r"\%")
        .replace('_', r"\_")
}

fn empty_as(raw: &str, fallback: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        fallback.to_owned()
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_store::StoreConfig;

    async fn test_state() -> (PlannerState, String) {
        let user_id = "user-test".to_owned();
        let data_dir = std::env::temp_dir().join(format!("mezaam-planner-{}", Uuid::new_v4()));
        let store = Store::open(StoreConfig {
            data_dir,
            tenant_cache_cap: 4,
            pool_max_conns: 1,
        })
        .await
        .expect("open store");
        let tenant = store.tenant(&user_id).await.expect("tenant");
        sqlx::query(
            r"INSERT INTO message_envelope
                (id, account_id, thread_id, message_uid, subject, body_preview,
                 from_address, from_domain, sent_at_unix, received_at_unix,
                 server_seq, updated_at_unix)
              VALUES ('m1', 'gmail:a', 't1', 'm1', 'Roadmap', 'Can you send the roadmap?',
                      'ada@example.com', 'example.com', 10, 10, 1, 10)",
        )
        .execute(&tenant.pool)
        .await
        .expect("seed mail");
        (PlannerState::new().with_store(store), user_id)
    }

    #[tokio::test]
    async fn thread_draft_persists_action_plan() {
        let (state, user_id) = test_state().await;
        let resp = handle_thread_draft(
            State(state.clone()),
            Json(ThreadDraftRequest {
                user_id: user_id.clone(),
                account_id: Some("gmail:a".into()),
                message_id: Some("m1".into()),
                thread_id: None,
                intent: Some("send a concise update".into()),
                tone: None,
            }),
        )
        .await
        .expect("draft")
        .0;
        assert_eq!(resp.plan.plan.action_type, "send_reply");
        assert_eq!(resp.plan.account_id.as_deref(), Some("gmail:a"));

        let listed = handle_action_plans_list(
            State(state),
            Json(ActionPlanListRequest {
                user_id,
                account_id: None,
                thread_id: None,
                include_reviewed: false,
                limit: 10,
            }),
        )
        .await
        .expect("list")
        .0;
        assert_eq!(listed.plans.len(), 1);
    }

    #[tokio::test]
    async fn feedback_rejects_invalid_state() {
        let (state, user_id) = test_state().await;
        let err = handle_action_plan_feedback(
            State(state),
            Json(ActionPlanFeedbackRequest {
                user_id,
                action_plan_id: "missing".into(),
                feedback_state: "maybe".into(),
                note: None,
            }),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, PlannerError::BadRequest(_)));
    }
}
