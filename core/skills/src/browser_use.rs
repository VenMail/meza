//! Browser Use Cloud client.
//!
//! Thin async wrapper over the Browser Use v2 API:
//!
//!   * `POST /api/v2/tasks`                → create async task (202)
//!   * `GET  /api/v2/tasks/{id}/status`    → lightweight poll
//!   * `GET  /api/v2/tasks/{id}`           → full state + outputFiles + steps
//!
//! Auth is `X-Browser-Use-API-Key: <token>`. Key comes from
//! `BROWSER_USE_API_KEY` in the gateway env.
//!
//! Used by skills that need a real browser (form auto-fill,
//! `opportunity.auto_apply`, scraped-login discovery, etc). Concrete
//! skills live in `gateway/src/skill_impls.rs` and drive this client
//! with short, imperative task strings.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

const DEFAULT_BASE: &str = "https://api.browser-use.com";
const API_KEY_HEADER: &str = "X-Browser-Use-API-Key";

#[derive(Debug, Error)]
pub enum BrowserUseError {
    #[error("missing BROWSER_USE_API_KEY")]
    MissingKey,
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("api {status}: {body}")]
    Api { status: u16, body: String },
    #[error("timeout after {seconds}s waiting for task {id}")]
    Timeout { id: String, seconds: u64 },
    #[error("task failed: {0}")]
    Failed(String),
}

pub type BrowserUseResult<T> = Result<T, BrowserUseError>;

// ── Wire types ───────────────────────────────────────────────────────────────

/// Shape of `POST /api/v2/tasks`. Fields map 1:1 to the public schema
/// — callers only ever set `task`; everything else is optional.
#[derive(Debug, Clone, Serialize)]
pub struct TaskRequest {
    pub task: String,
    /// Optional seed URL the agent opens first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Schema the agent must return — if set the agent keeps refining
    /// until it produces a JSON payload matching this schema.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured_output_json: Option<Value>,
    /// Additional secret values the agent may use during the task
    /// (e.g. form autofill credentials). Keys are placeholders like
    /// `"{email}"` the task string can reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Value>,
    /// Keep the browser profile warm so successive tasks share cookies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_browser_data: Option<bool>,
    /// Files to upload during the run, keyed by placeholder name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uploaded_files: Option<Value>,
}

impl TaskRequest {
    pub fn new(task: impl Into<String>) -> Self {
        Self {
            task: task.into(),
            url: None,
            structured_output_json: None,
            secrets: None,
            save_browser_data: None,
            uploaded_files: None,
        }
    }

    pub fn with_url(mut self, u: impl Into<String>) -> Self {
        self.url = Some(u.into());
        self
    }

    pub fn with_structured_output(mut self, schema: Value) -> Self {
        self.structured_output_json = Some(schema);
        self
    }

    pub fn with_secrets(mut self, secrets: Value) -> Self {
        self.secrets = Some(secrets);
        self
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TaskCreated {
    pub id: String,
    #[serde(default)]
    #[serde(rename = "sessionId")]
    pub session_id: Option<String>,
}

/// Task terminal status. Cloud reports `created`, `started`, `paused`,
/// `finished`, `failed`, `stopped` — we collapse into a tri-state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskPhase {
    Pending,
    Running,
    Terminal,
}

/// Poll response used by both lightweight `/status` and full `/tasks/{id}`.
/// We deserialise whichever fields are present.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskState {
    pub id: String,
    pub status: String,
    #[serde(default)]
    pub output: Option<Value>,
    #[serde(default)]
    pub is_success: Option<bool>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub cost: Option<String>,
    #[serde(default)]
    pub judgement: Option<Value>,
    #[serde(default)]
    pub output_files: Option<Value>,
    #[serde(default)]
    pub steps: Option<Value>,
}

impl TaskState {
    pub fn phase(&self) -> TaskPhase {
        match self.status.as_str() {
            "created" | "paused" => TaskPhase::Pending,
            "finished" | "failed" | "stopped" | "cancelled" => TaskPhase::Terminal,
            _ => TaskPhase::Running,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self.phase(), TaskPhase::Terminal)
    }
}

// ── Client ───────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct BrowserUseClient {
    http: reqwest::Client,
    base: String,
    api_key: String,
}

impl BrowserUseClient {
    /// Build a client from an explicit key.
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            base: DEFAULT_BASE.to_owned(),
            api_key: api_key.into(),
        }
    }

    /// Build from `BROWSER_USE_API_KEY`. Returns `None` if the var is
    /// unset or empty so the caller can gracefully degrade.
    pub fn from_env() -> Option<Self> {
        let key = std::env::var("BROWSER_USE_API_KEY").ok()?;
        if key.trim().is_empty() {
            return None;
        }
        Some(Self::new(key))
    }

    pub fn with_base(mut self, base: impl Into<String>) -> Self {
        self.base = base.into();
        self
    }

    /// Fire-and-poll helper. Creates the task, then polls `/status`
    /// every 2 s until the task reaches a terminal phase or the
    /// caller's timeout elapses. Returns the final [`TaskState`] so
    /// the caller can inspect `output` / `is_success` / `output_files`.
    pub async fn run_and_wait(
        &self,
        req: TaskRequest,
        timeout: Duration,
    ) -> BrowserUseResult<TaskState> {
        let created = self.create(req).await?;
        self.wait(&created.id, timeout).await
    }

    pub async fn create(&self, req: TaskRequest) -> BrowserUseResult<TaskCreated> {
        let url = format!("{}/api/v2/tasks", self.base);
        let resp = self
            .http
            .post(&url)
            .header(API_KEY_HEADER, &self.api_key)
            .json(&req)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(BrowserUseError::Api {
                status: status.as_u16(),
                body,
            });
        }
        Ok(resp.json::<TaskCreated>().await?)
    }

    pub async fn status(&self, id: &str) -> BrowserUseResult<TaskState> {
        let url = format!("{}/api/v2/tasks/{id}/status", self.base);
        let resp = self
            .http
            .get(&url)
            .header(API_KEY_HEADER, &self.api_key)
            .send()
            .await?;
        let http_status = resp.status();
        if !http_status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(BrowserUseError::Api {
                status: http_status.as_u16(),
                body,
            });
        }
        Ok(resp.json::<TaskState>().await?)
    }

    pub async fn get(&self, id: &str) -> BrowserUseResult<TaskState> {
        let url = format!("{}/api/v2/tasks/{id}", self.base);
        let resp = self
            .http
            .get(&url)
            .header(API_KEY_HEADER, &self.api_key)
            .send()
            .await?;
        let http_status = resp.status();
        if !http_status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(BrowserUseError::Api {
                status: http_status.as_u16(),
                body,
            });
        }
        Ok(resp.json::<TaskState>().await?)
    }

    /// Poll `/status` every 2 s until terminal or timeout.
    pub async fn wait(&self, id: &str, timeout: Duration) -> BrowserUseResult<TaskState> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let state = self.status(id).await?;
            if state.is_terminal() {
                // Fetch the full record so `output_files` / `steps` /
                // `judgement` are populated for the caller.
                return self.get(id).await;
            }
            if std::time::Instant::now() >= deadline {
                return Err(BrowserUseError::Timeout {
                    id: id.to_owned(),
                    seconds: timeout.as_secs(),
                });
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    pub async fn cancel(&self, id: &str) -> BrowserUseResult<()> {
        let url = format!("{}/api/v2/tasks/{id}/stop", self.base);
        let resp = self
            .http
            .post(&url)
            .header(API_KEY_HEADER, &self.api_key)
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(BrowserUseError::Api { status, body });
        }
        Ok(())
    }
}
