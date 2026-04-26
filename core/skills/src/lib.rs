//! Skills framework.
//!
//! A `Skill` is a named, async unit of work that can be invoked by the
//! user (voice or UI), discovered by the planner (LLM-selected), or
//! fired by a periodic `SkillSchedule`. Each skill declares a
//! [`SkillManifest`] describing its id, inputs, consent tier, and side
//! effects. The runtime enqueues a [`mezaam_store::SkillJob`] for every
//! invocation and the in-process runner drains that queue.
//!
//! This crate provides the TRAIT + registry only. Concrete impls
//! (whatsapp.send_dm, opportunity.discover, opportunity.apply_assist,
//! ...) live next to the gateway so they can reuse the existing
//! outreach / LLM / HTTP clients without pulling those deps in here.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use mezaam_store::Store;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub mod browser_use;
pub use browser_use::{BrowserUseClient, BrowserUseError, TaskRequest, TaskState};

// ── Errors ───────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum SkillError {
    #[error("unknown skill: {0}")]
    UnknownSkill(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("upstream: {0}")]
    Upstream(String),
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
    #[error("internal: {0}")]
    Internal(String),
}

pub type SkillResult<T> = Result<T, SkillError>;

// ── Manifest ─────────────────────────────────────────────────────────────────

/// How much friction the user should see before a skill runs.
///
/// * `passive`       — run silently (e.g. periodic opportunity discovery).
/// * `confirm`       — run after a single "are you sure" tap (default).
/// * `approve_each`  — every invocation must be individually approved
///   (e.g. a real phone call or an external DM).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConsentTier {
    Passive,
    Confirm,
    ApproveEach,
}

impl ConsentTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passive => "passive",
            Self::Confirm => "confirm",
            Self::ApproveEach => "approve_each",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillManifest {
    /// Stable dotted id, e.g. `"opportunity.discover"`.
    pub id: String,
    /// Human-readable label shown in the UI.
    pub label: String,
    /// One-line description for voice + manifest listings.
    pub description: String,
    pub consent_tier: ConsentTier,
    /// JSON Schema for the `input` payload. Validated by the registry
    /// before the job is enqueued.
    pub input_schema: Value,
    /// Rough upper bound on execution time, seconds. UI uses this to
    /// show a meaningful "this will take…" hint; runner uses it as a
    /// soft stuck-job timeout.
    pub est_seconds: i64,
    /// Declared side effects (e.g. `"send_message"`, `"network_fetch"`,
    /// `"create_file"`). Free-form tag list for consent screens.
    pub side_effects: Vec<String>,
}

// ── Execution context ────────────────────────────────────────────────────────

/// Runtime context handed to each skill on execute. Carries everything
/// a skill could possibly need — LLM, HTTP, tenant store, user id — so
/// individual skills don't grow their own constructors.
#[derive(Clone)]
pub struct SkillCtx {
    pub user_id: String,
    pub job_id: String,
    pub store: Store,
    pub http: reqwest::Client,
    /// Tokens the user has granted (Gmail access token, etc).
    pub tokens: Arc<TokenMap>,
    /// Optional LLM provider — `None` in tests or when unconfigured.
    /// Concrete `Arc<dyn LlmProvider>` is type-erased to avoid pulling
    /// the router dep into the framework crate.
    pub llm: Option<Arc<dyn LlmProviderErased>>,
    /// Browser Use Cloud client for skills that need a real browser
    /// (form auto-fill, login-gated scrape, auto-apply). `None` when
    /// `BROWSER_USE_API_KEY` is unset — skills should degrade or fail
    /// fast rather than stubbing the behaviour.
    pub browser: Option<BrowserUseClient>,
}

/// Map of opaque token names → values (e.g. `"gmail_access"` → OAuth bearer).
#[derive(Debug, Default)]
pub struct TokenMap {
    inner: std::sync::RwLock<HashMap<String, String>>,
}

impl TokenMap {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&self, key: impl Into<String>, value: impl Into<String>) {
        if let Ok(mut w) = self.inner.write() {
            w.insert(key.into(), value.into());
        }
    }
    pub fn get(&self, key: &str) -> Option<String> {
        self.inner.read().ok()?.get(key).cloned()
    }
}

/// Erased LLM handle — skills call through this object and never see
/// the concrete provider type. Keeps the crate free of a
/// `mezaam-router` dep.
#[async_trait]
pub trait LlmProviderErased: Send + Sync {
    async fn complete(&self, prompt: &str) -> Result<String, String>;
}

// ── Output ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillOutput {
    /// Machine-readable result, serialised into the skill_job row.
    pub result: Value,
    /// Optional spoken summary Meza can read aloud ("Sent. 3 DMs.").
    pub spoken: Option<String>,
}

impl SkillOutput {
    pub fn new(result: Value) -> Self {
        Self { result, spoken: None }
    }
    pub fn with_spoken(mut self, s: impl Into<String>) -> Self {
        self.spoken = Some(s.into());
        self
    }
}

// ── Skill trait ──────────────────────────────────────────────────────────────

#[async_trait]
pub trait Skill: Send + Sync {
    fn manifest(&self) -> SkillManifest;
    async fn execute(&self, ctx: &SkillCtx, input: Value) -> SkillResult<SkillOutput>;
}

// ── Registry ─────────────────────────────────────────────────────────────────

/// Thread-safe lookup table of registered skills. Populated at boot in
/// the gateway; cloneable into runner + handlers.
#[derive(Clone, Default)]
pub struct SkillRegistry {
    inner: Arc<std::sync::RwLock<HashMap<String, Arc<dyn Skill>>>>,
}

impl SkillRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, skill: Arc<dyn Skill>) {
        let id = skill.manifest().id;
        if let Ok(mut w) = self.inner.write() {
            w.insert(id, skill);
        }
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn Skill>> {
        self.inner.read().ok()?.get(id).cloned()
    }

    pub fn manifests(&self) -> Vec<SkillManifest> {
        self.inner
            .read()
            .map(|r| r.values().map(|s| s.manifest()).collect())
            .unwrap_or_default()
    }
}

// ── Runner ───────────────────────────────────────────────────────────────────

/// Drains the per-tenant skill_job queue. Spawn this loop once per
/// tenant in the gateway (the gateway keeps a map of user_id →
/// JoinHandle so invocations from offline users idle at zero cost).
///
/// The runner is intentionally simple: single worker, sequential per
/// tenant. A skill that takes minutes won't block requests (the worker
/// runs in its own tokio task), only other skill jobs for the same
/// user — which matches the "one user, one agent" mental model.
pub struct SkillRunner {
    registry: SkillRegistry,
    worker_id: String,
}

impl SkillRunner {
    pub fn new(registry: SkillRegistry) -> Self {
        Self {
            registry,
            worker_id: format!("runner-{}", uuid::Uuid::new_v4()),
        }
    }

    /// Run until the returned sender drops. Each iteration: claim next
    /// due job, execute it, write result / retry / failure. Sleeps
    /// between empty polls so an idle tenant burns ~zero CPU.
    pub async fn run(
        self,
        ctx_template: SkillCtxTemplate,
        mut shutdown: tokio::sync::oneshot::Receiver<()>,
    ) {
        use mezaam_store::SkillJobStore as _;

        let store = ctx_template.store.clone();
        let tenant = match store.tenant(&ctx_template.user_id).await {
            Ok(t) => t,
            Err(e) => {
                tracing::error!(
                    user_id = %ctx_template.user_id,
                    "skill runner: tenant resolve failed at startup: {e}"
                );
                return;
            }
        };
        let job_store = mezaam_store::SqliteSkillJobStore::new(tenant.pool);

        loop {
            if shutdown.try_recv().is_ok() {
                break;
            }

            let claim = match job_store.claim_next(&self.worker_id).await {
                Ok(Some(j)) => j,
                Ok(None) => {
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => continue,
                        _ = &mut shutdown => break,
                    }
                }
                Err(e) => {
                    tracing::warn!("skill runner: claim failed: {e}");
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    continue;
                }
            };

            let Some(skill) = self.registry.get(&claim.skill_id) else {
                let _ = job_store
                    .mark_failed(&claim.id, "unknown skill")
                    .await;
                continue;
            };

            let input: Value = serde_json::from_str(&claim.input_json).unwrap_or(Value::Null);
            let ctx = ctx_template.with_job(claim.id.clone());

            match skill.execute(&ctx, input).await {
                Ok(out) => {
                    let payload = serde_json::to_string(&out)
                        .unwrap_or_else(|_| "{\"result\":null}".into());
                    if let Err(e) = job_store.mark_succeeded(&claim.id, &payload).await {
                        tracing::warn!("skill runner: mark_succeeded failed: {e}");
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    if claim.attempts + 1 >= claim.max_attempts {
                        let _ = job_store.mark_failed(&claim.id, &msg).await;
                    } else {
                        let delay = (30_i64) * (1 << claim.attempts.min(5));
                        let next_run = mezaam_store::now_unix() + delay;
                        let _ = job_store.reschedule(&claim.id, next_run, &msg).await;
                    }
                }
            }
        }

        tracing::info!(
            user_id = %ctx_template.user_id,
            "skill runner: shutting down"
        );
    }
}

/// Reusable context scaffolding — everything the runner needs to build
/// a full [`SkillCtx`] per job, minus the per-job id itself.
#[derive(Clone)]
pub struct SkillCtxTemplate {
    pub user_id: String,
    pub store: Store,
    pub http: reqwest::Client,
    pub tokens: Arc<TokenMap>,
    pub llm: Option<Arc<dyn LlmProviderErased>>,
    pub browser: Option<BrowserUseClient>,
}

impl SkillCtxTemplate {
    pub fn with_job(&self, job_id: String) -> SkillCtx {
        SkillCtx {
            user_id: self.user_id.clone(),
            job_id,
            store: self.store.clone(),
            http: self.http.clone(),
            tokens: self.tokens.clone(),
            llm: self.llm.clone(),
            browser: self.browser.clone(),
        }
    }
}
