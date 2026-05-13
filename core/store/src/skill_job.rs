//! Per-user skill job queue backed by the tenant SQLite file.
//!
//! A [`SkillJob`] row captures a single invocation: who requested it,
//! which skill, the input payload, and its lifecycle state. The queue is
//! drained by the in-process runner in the gateway (see
//! `core/gateway/src/skills.rs`); multi-worker safety is enforced by a
//! single atomic claim query that moves rows from `queued` to `running`.
//!
//! Sits next to `briefed.rs` in the same crate so that every store
//! surface a caller needs is reachable off a single `TenantPool`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{now_unix, StoreResult};

// ── Types ────────────────────────────────────────────────────────────────────

/// Lifecycle of a skill invocation.
///
/// `awaiting_consent` is the pause state when the skill's manifest
/// requires `approve_each` and the user has not yet confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillJobStatus {
    Queued,
    AwaitingConsent,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl SkillJobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::AwaitingConsent => "awaiting_consent",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "awaiting_consent" => Self::AwaitingConsent,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Queued,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillJob {
    pub id: String,
    pub skill_id: String,
    pub input_json: String,
    pub status: SkillJobStatus,
    pub attempts: i64,
    pub max_attempts: i64,
    pub run_after_unix: i64,
    pub result_json: Option<String>,
    pub error: Option<String>,
    pub consent_tier: String,
    pub approved_at_unix: Option<i64>,
    pub created_at_unix: i64,
    pub updated_at_unix: i64,
}

/// Shape required to enqueue a new job. Everything else is filled by the
/// store (id + timestamps + initial status).
#[derive(Debug, Clone)]
pub struct SkillJobInsert {
    pub skill_id: String,
    pub input_json: String,
    pub consent_tier: String,
    pub run_after_unix: i64,
    pub max_attempts: i64,
    /// Override the initial status. `None` → `Queued` when the tier is
    /// `passive`/`confirm`, `AwaitingConsent` when the tier is
    /// `approve_each`.
    pub initial_status: Option<SkillJobStatus>,
}

// ── Trait ────────────────────────────────────────────────────────────────────

#[async_trait]
pub trait SkillJobStore: Send + Sync {
    async fn enqueue(&self, spec: SkillJobInsert) -> StoreResult<SkillJob>;

    async fn get(&self, id: &str) -> StoreResult<Option<SkillJob>>;

    /// Recent invocations for UI listing (newest first). `skill_id`
    /// filters to a specific skill when set.
    async fn list_recent(&self, skill_id: Option<&str>, limit: i64) -> StoreResult<Vec<SkillJob>>;

    /// Atomically claim the next ready job for execution. Returns
    /// `None` when the queue is empty / nothing is due. `worker_id` is
    /// stamped on the row so stuck-job recovery can tell who stalled.
    async fn claim_next(&self, worker_id: &str) -> StoreResult<Option<SkillJob>>;

    async fn mark_succeeded(&self, id: &str, result_json: &str) -> StoreResult<()>;

    async fn mark_failed(&self, id: &str, error: &str) -> StoreResult<()>;

    /// Bump attempts + error, push the job back to `queued` with a
    /// delay so it retries later. Caller decides the delay (e.g.
    /// exponential back-off). If `attempts >= max_attempts` the caller
    /// should instead use [`mark_failed`].
    async fn reschedule(&self, id: &str, run_after_unix: i64, error: &str) -> StoreResult<()>;

    /// Approve an `awaiting_consent` job so it becomes eligible for
    /// claim. No-op when the job is already past consent.
    async fn approve(&self, id: &str) -> StoreResult<()>;

    async fn cancel(&self, id: &str) -> StoreResult<()>;
}

// ── SQLite impl ──────────────────────────────────────────────────────────────

pub struct SqliteSkillJobStore {
    pool: SqlitePool,
}

impl SqliteSkillJobStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SkillJobStore for SqliteSkillJobStore {
    async fn enqueue(&self, spec: SkillJobInsert) -> StoreResult<SkillJob> {
        let id = Uuid::new_v4().to_string();
        let now = now_unix();
        let status = spec.initial_status.unwrap_or_else(|| {
            if spec.consent_tier == "approve_each" {
                SkillJobStatus::AwaitingConsent
            } else {
                SkillJobStatus::Queued
            }
        });

        sqlx::query(
            r"INSERT INTO skill_job
                (id, skill_id, input_json, status, attempts, max_attempts,
                 run_after_unix, consent_tier, created_at_unix, updated_at_unix)
              VALUES (?, ?, ?, ?, 0, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&spec.skill_id)
        .bind(&spec.input_json)
        .bind(status.as_str())
        .bind(spec.max_attempts.max(1))
        .bind(spec.run_after_unix)
        .bind(&spec.consent_tier)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;

        Ok(SkillJob {
            id,
            skill_id: spec.skill_id,
            input_json: spec.input_json,
            status,
            attempts: 0,
            max_attempts: spec.max_attempts.max(1),
            run_after_unix: spec.run_after_unix,
            result_json: None,
            error: None,
            consent_tier: spec.consent_tier,
            approved_at_unix: None,
            created_at_unix: now,
            updated_at_unix: now,
        })
    }

    async fn get(&self, id: &str) -> StoreResult<Option<SkillJob>> {
        let row: Option<(
            String,
            String,
            String,
            String,
            i64,
            i64,
            i64,
            Option<String>,
            Option<String>,
            String,
            Option<i64>,
            i64,
            i64,
        )> = sqlx::query_as(
            r"SELECT id, skill_id, input_json, status, attempts, max_attempts,
                     run_after_unix, result_json, error, consent_tier,
                     approved_at_unix, created_at_unix, updated_at_unix
              FROM skill_job WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|r| SkillJob {
            id: r.0,
            skill_id: r.1,
            input_json: r.2,
            status: SkillJobStatus::parse(&r.3),
            attempts: r.4,
            max_attempts: r.5,
            run_after_unix: r.6,
            result_json: r.7,
            error: r.8,
            consent_tier: r.9,
            approved_at_unix: r.10,
            created_at_unix: r.11,
            updated_at_unix: r.12,
        }))
    }

    async fn list_recent(&self, skill_id: Option<&str>, limit: i64) -> StoreResult<Vec<SkillJob>> {
        let limit = limit.clamp(1, 500);
        let rows: Vec<(
            String,
            String,
            String,
            String,
            i64,
            i64,
            i64,
            Option<String>,
            Option<String>,
            String,
            Option<i64>,
            i64,
            i64,
        )> = if let Some(sid) = skill_id {
            sqlx::query_as(
                r"SELECT id, skill_id, input_json, status, attempts, max_attempts,
                         run_after_unix, result_json, error, consent_tier,
                         approved_at_unix, created_at_unix, updated_at_unix
                  FROM skill_job
                  WHERE skill_id = ?
                  ORDER BY created_at_unix DESC
                  LIMIT ?",
            )
            .bind(sid)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as(
                r"SELECT id, skill_id, input_json, status, attempts, max_attempts,
                         run_after_unix, result_json, error, consent_tier,
                         approved_at_unix, created_at_unix, updated_at_unix
                  FROM skill_job
                  ORDER BY created_at_unix DESC
                  LIMIT ?",
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };

        Ok(rows
            .into_iter()
            .map(|r| SkillJob {
                id: r.0,
                skill_id: r.1,
                input_json: r.2,
                status: SkillJobStatus::parse(&r.3),
                attempts: r.4,
                max_attempts: r.5,
                run_after_unix: r.6,
                result_json: r.7,
                error: r.8,
                consent_tier: r.9,
                approved_at_unix: r.10,
                created_at_unix: r.11,
                updated_at_unix: r.12,
            })
            .collect())
    }

    async fn claim_next(&self, worker_id: &str) -> StoreResult<Option<SkillJob>> {
        let now = now_unix();
        // Single-query atomic claim: returns the row iff we won the race.
        let row: Option<(
            String,
            String,
            String,
            String,
            i64,
            i64,
            i64,
            Option<String>,
            Option<String>,
            String,
            Option<i64>,
            i64,
            i64,
        )> = sqlx::query_as(
            r"UPDATE skill_job
              SET status = 'running',
                  attempts = attempts + 1,
                  worker_id = ?,
                  locked_at_unix = ?,
                  updated_at_unix = ?
              WHERE id = (
                  SELECT id FROM skill_job
                  WHERE status = 'queued' AND run_after_unix <= ?
                  ORDER BY run_after_unix ASC
                  LIMIT 1
              )
              RETURNING
                  id, skill_id, input_json, status, attempts, max_attempts,
                  run_after_unix, result_json, error, consent_tier,
                  approved_at_unix, created_at_unix, updated_at_unix",
        )
        .bind(worker_id)
        .bind(now)
        .bind(now)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|r| SkillJob {
            id: r.0,
            skill_id: r.1,
            input_json: r.2,
            status: SkillJobStatus::parse(&r.3),
            attempts: r.4,
            max_attempts: r.5,
            run_after_unix: r.6,
            result_json: r.7,
            error: r.8,
            consent_tier: r.9,
            approved_at_unix: r.10,
            created_at_unix: r.11,
            updated_at_unix: r.12,
        }))
    }

    async fn mark_succeeded(&self, id: &str, result_json: &str) -> StoreResult<()> {
        let now = now_unix();
        sqlx::query(
            r"UPDATE skill_job
              SET status = 'succeeded',
                  result_json = ?,
                  error = NULL,
                  updated_at_unix = ?
              WHERE id = ?",
        )
        .bind(result_json)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn mark_failed(&self, id: &str, error: &str) -> StoreResult<()> {
        let now = now_unix();
        sqlx::query(
            r"UPDATE skill_job
              SET status = 'failed', error = ?, updated_at_unix = ?
              WHERE id = ?",
        )
        .bind(error)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn reschedule(&self, id: &str, run_after_unix: i64, error: &str) -> StoreResult<()> {
        let now = now_unix();
        sqlx::query(
            r"UPDATE skill_job
              SET status = 'queued',
                  run_after_unix = ?,
                  error = ?,
                  updated_at_unix = ?
              WHERE id = ?",
        )
        .bind(run_after_unix)
        .bind(error)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn approve(&self, id: &str) -> StoreResult<()> {
        let now = now_unix();
        sqlx::query(
            r"UPDATE skill_job
              SET status = 'queued', approved_at_unix = ?, updated_at_unix = ?
              WHERE id = ? AND status = 'awaiting_consent'",
        )
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn cancel(&self, id: &str) -> StoreResult<()> {
        let now = now_unix();
        sqlx::query(
            r"UPDATE skill_job
              SET status = 'cancelled', updated_at_unix = ?
              WHERE id = ? AND status IN ('queued', 'awaiting_consent', 'running')",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
