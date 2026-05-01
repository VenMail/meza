//! `/v1/skills/*` — skill invocation + job tracking.
//!
//! Endpoints:
//!
//!   * `GET  /v1/skills/list`           — all registered manifests.
//!   * `POST /v1/skills/invoke`         — enqueue a job.
//!   * `POST /v1/skills/jobs/get`       — fetch one job by id.
//!   * `POST /v1/skills/jobs/recent`    — recent jobs for the user.
//!   * `POST /v1/skills/jobs/approve`   — approve an `awaiting_consent` job.
//!   * `POST /v1/skills/jobs/cancel`    — cancel a queued/running job.
//!
//! The gateway owns a single [`SkillRegistry`] populated at boot. Each
//! invocation resolves the caller's tenant pool and enqueues a row into
//! that pool's `skill_job` table — never a shared server queue, so
//! isolation is enforced by file.
//!
//! Runners are lazy: the first invocation for a user spawns a tokio
//! task that drains that user's queue. A [`RunnerRegistry`] tracks
//! live workers so repeat invocations don't fan out multiple drainers.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_skills::{
    BrowserUseClient, ConsentTier, LlmProviderErased, SkillCtxTemplate, SkillManifest,
    SkillRegistry, SkillRunner, TokenMap,
};
use mezaam_store::{SkillJob, SkillJobInsert, SkillJobStatus, SkillJobStore, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::sync::{oneshot, Mutex};

// ── Shared runner registry ───────────────────────────────────────────────────

/// Tracks the shutdown handle for each tenant's running worker so we
/// don't spawn duplicates. Dropping the sender terminates the loop
/// cleanly (next iteration sees shutdown).
#[derive(Default)]
pub struct RunnerRegistry {
    inner: Mutex<HashMap<String, oneshot::Sender<()>>>,
}

impl RunnerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn ensure_running(
        &self,
        user_id: String,
        registry: SkillRegistry,
        store: Store,
        http: reqwest::Client,
        tokens: Arc<TokenMap>,
        llm: Option<Arc<dyn LlmProviderErased>>,
        browser: Option<BrowserUseClient>,
    ) {
        let mut guard = self.inner.lock().await;
        if guard.contains_key(&user_id) {
            return;
        }
        let (tx, rx) = oneshot::channel();
        let template = SkillCtxTemplate {
            user_id: user_id.clone(),
            store,
            http,
            tokens,
            llm,
            browser,
        };
        let runner = SkillRunner::new(registry);
        let user_for_task = user_id.clone();
        tokio::spawn(async move {
            tracing::info!(user_id = %user_for_task, "skill runner spawning");
            runner.run(template, rx).await;
        });
        guard.insert(user_id, tx);
    }
}

// ── State ────────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct SkillsState {
    pub registry: SkillRegistry,
    pub store: Option<Store>,
    pub http: reqwest::Client,
    pub tokens: Arc<TokenMap>,
    pub llm: Option<Arc<dyn LlmProviderErased>>,
    pub browser: Option<BrowserUseClient>,
    pub runners: Arc<RunnerRegistry>,
}

impl SkillsState {
    pub fn new(registry: SkillRegistry) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            registry,
            store: None,
            http,
            tokens: Arc::new(TokenMap::new()),
            llm: None,
            browser: BrowserUseClient::from_env(),
            runners: Arc::new(RunnerRegistry::new()),
        }
    }

    pub fn with_store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_llm(mut self, llm: Arc<dyn LlmProviderErased>) -> Self {
        self.llm = Some(llm);
        self
    }

    pub fn with_browser(mut self, client: BrowserUseClient) -> Self {
        self.browser = Some(client);
        self
    }
}

impl axum::extract::FromRef<crate::app::AppState> for SkillsState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.skills.clone()
    }
}

// ── Errors ───────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum SkillsHttpError {
    #[error("persistence not configured")]
    NoStore,
    #[error("unknown skill: {0}")]
    UnknownSkill(String),
    #[error("invalid request: {0}")]
    Invalid(String),
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
    #[error("not found: {0}")]
    NotFound(String),
}

impl IntoResponse for SkillsHttpError {
    fn into_response(self) -> axum::response::Response {
        let code = match &self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::UnknownSkill(_) => StatusCode::NOT_FOUND,
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (code, Json(serde_json::json!({ "error": self.to_string() }))).into_response()
    }
}

// ── GET /v1/skills/list ──────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct SkillsListResponse {
    pub skills: Vec<SkillManifest>,
}

pub async fn handle_list(State(state): State<SkillsState>) -> Json<SkillsListResponse> {
    Json(SkillsListResponse {
        skills: state.registry.manifests(),
    })
}

// ── POST /v1/skills/invoke ───────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct InvokeRequest {
    pub user_id: String,
    pub skill_id: String,
    #[serde(default)]
    pub input: Value,
    /// Optional Gmail access token; threads into the skill ctx for
    /// skills that need it (e.g. `opportunity.apply_assist` pulling
    /// user history).
    #[serde(default)]
    pub access_token: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InvokeResponse {
    pub job: SkillJobView,
}

pub async fn handle_invoke(
    State(state): State<SkillsState>,
    Json(req): Json<InvokeRequest>,
) -> Result<Json<InvokeResponse>, SkillsHttpError> {
    let store = state.store.clone().ok_or(SkillsHttpError::NoStore)?;

    let skill = state
        .registry
        .get(&req.skill_id)
        .ok_or_else(|| SkillsHttpError::UnknownSkill(req.skill_id.clone()))?;
    let manifest = skill.manifest();

    if let Some(tok) = req.access_token.as_ref().filter(|s| !s.is_empty()) {
        state.tokens.set("gmail_access", tok.clone());
    }

    let tenant = store.tenant(&req.user_id).await?;
    let job_store = mezaam_store::SqliteSkillJobStore::new(tenant.pool);

    let input_json = serde_json::to_string(&req.input)
        .map_err(|e| SkillsHttpError::Invalid(format!("input: {e}")))?;

    let job = job_store
        .enqueue(SkillJobInsert {
            skill_id: req.skill_id,
            input_json,
            consent_tier: manifest.consent_tier.as_str().to_owned(),
            run_after_unix: mezaam_store::now_unix(),
            max_attempts: 3,
            initial_status: None,
        })
        .await?;

    // Kick off (idempotently) the runner for this user. If the tier is
    // `approve_each` the runner will see the row in `awaiting_consent`
    // and skip it until approval lands.
    state
        .runners
        .ensure_running(
            req.user_id.clone(),
            state.registry.clone(),
            store,
            state.http.clone(),
            state.tokens.clone(),
            state.llm.clone(),
            state.browser.clone(),
        )
        .await;

    Ok(Json(InvokeResponse {
        job: SkillJobView::from(job),
    }))
}

// ── POST /v1/skills/jobs/get ─────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct JobGetRequest {
    pub user_id: String,
    pub job_id: String,
}

#[derive(Debug, Serialize)]
pub struct JobGetResponse {
    pub job: SkillJobView,
}

pub async fn handle_job_get(
    State(state): State<SkillsState>,
    Json(req): Json<JobGetRequest>,
) -> Result<Json<JobGetResponse>, SkillsHttpError> {
    let store = state.store.ok_or(SkillsHttpError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let js = mezaam_store::SqliteSkillJobStore::new(tenant.pool);
    let job = js
        .get(&req.job_id)
        .await?
        .ok_or_else(|| SkillsHttpError::NotFound(req.job_id.clone()))?;
    Ok(Json(JobGetResponse {
        job: SkillJobView::from(job),
    }))
}

// ── POST /v1/skills/jobs/recent ──────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct JobRecentRequest {
    pub user_id: String,
    #[serde(default)]
    pub skill_id: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: i64,
}

fn default_limit() -> i64 {
    50
}

#[derive(Debug, Serialize)]
pub struct JobListResponse {
    pub jobs: Vec<SkillJobView>,
}

pub async fn handle_job_recent(
    State(state): State<SkillsState>,
    Json(req): Json<JobRecentRequest>,
) -> Result<Json<JobListResponse>, SkillsHttpError> {
    let store = state.store.ok_or(SkillsHttpError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let js = mezaam_store::SqliteSkillJobStore::new(tenant.pool);
    let jobs = js.list_recent(req.skill_id.as_deref(), req.limit).await?;
    Ok(Json(JobListResponse {
        jobs: jobs.into_iter().map(SkillJobView::from).collect(),
    }))
}

// ── POST /v1/skills/jobs/approve ─────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct JobActionRequest {
    pub user_id: String,
    pub job_id: String,
    /// Optional answers payload merged into the job's input before the
    /// runner resumes. Used by `quiz.ask` to deliver the user's replies
    /// back to the skill that launched the quiz.
    #[serde(default)]
    pub answers: Option<Value>,
}

pub async fn handle_job_approve(
    State(state): State<SkillsState>,
    Json(req): Json<JobActionRequest>,
) -> Result<Json<serde_json::Value>, SkillsHttpError> {
    let store = state.store.clone().ok_or(SkillsHttpError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;

    // If the caller supplied answers, splice them into the job's
    // input_json under the `answers` key so the skill sees them when
    // the runner picks the job back up.
    if let Some(answers) = req.answers.as_ref() {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT input_json FROM skill_job WHERE id = ?")
                .bind(&req.job_id)
                .fetch_optional(&tenant.pool)
                .await
                .map_err(mezaam_store::StoreError::from)?;
        if let Some((current,)) = row {
            let mut v: Value = serde_json::from_str(&current).unwrap_or(Value::Null);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("answers".into(), answers.clone());
            } else {
                v = serde_json::json!({"answers": answers});
            }
            let new_input = serde_json::to_string(&v).unwrap_or_else(|_| current.clone());
            sqlx::query("UPDATE skill_job SET input_json = ? WHERE id = ?")
                .bind(&new_input)
                .bind(&req.job_id)
                .execute(&tenant.pool)
                .await
                .map_err(mezaam_store::StoreError::from)?;
        }
    }

    let js = mezaam_store::SqliteSkillJobStore::new(tenant.pool);
    js.approve(&req.job_id).await?;

    // Ensure the runner is live so the newly-eligible job gets picked up.
    state
        .runners
        .ensure_running(
            req.user_id.clone(),
            state.registry.clone(),
            store,
            state.http.clone(),
            state.tokens.clone(),
            state.llm.clone(),
            state.browser.clone(),
        )
        .await;

    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn handle_job_cancel(
    State(state): State<SkillsState>,
    Json(req): Json<JobActionRequest>,
) -> Result<Json<serde_json::Value>, SkillsHttpError> {
    let store = state.store.ok_or(SkillsHttpError::NoStore)?;
    let tenant = store.tenant(&req.user_id).await?;
    let js = mezaam_store::SqliteSkillJobStore::new(tenant.pool);
    js.cancel(&req.job_id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ── DTO view ────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct SkillJobView {
    pub id: String,
    pub skill_id: String,
    pub status: String,
    pub attempts: i64,
    pub max_attempts: i64,
    pub consent_tier: String,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub created_at_unix: i64,
    pub updated_at_unix: i64,
}

impl From<SkillJob> for SkillJobView {
    fn from(j: SkillJob) -> Self {
        let result = j
            .result_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        Self {
            id: j.id,
            skill_id: j.skill_id,
            status: match j.status {
                SkillJobStatus::Queued => "queued",
                SkillJobStatus::AwaitingConsent => "awaiting_consent",
                SkillJobStatus::Running => "running",
                SkillJobStatus::Succeeded => "succeeded",
                SkillJobStatus::Failed => "failed",
                SkillJobStatus::Cancelled => "cancelled",
            }
            .to_owned(),
            attempts: j.attempts,
            max_attempts: j.max_attempts,
            consent_tier: j.consent_tier,
            result,
            error: j.error,
            created_at_unix: j.created_at_unix,
            updated_at_unix: j.updated_at_unix,
        }
    }
}

// ── Default consent helper ───────────────────────────────────────────────────

#[allow(dead_code)]
pub const DEFAULT_CONSENT: ConsentTier = ConsentTier::Confirm;
