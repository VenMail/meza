//! Opportunity catalog store.
//!
//! The catalog itself is shared across users and lives in the master
//! SQLite file. Per-user saved / hidden / applied state lives in each
//! tenant file. Discovery writers (in the `mezaam-opportunities` crate)
//! upsert via [`OpportunityCatalog`]; the gateway reads both for
//! listing + filtering.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{now_unix, StoreResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Opportunity {
    pub id: String,
    pub source: String,
    pub external_id: String,
    pub kind: String,
    pub title: String,
    pub organization: String,
    pub location: String,
    pub remote: bool,
    pub summary: String,
    pub apply_url: String,
    pub tags: String,
    pub closes_at_unix: Option<i64>,
    pub posted_at_unix: Option<i64>,
    pub discovered_at_unix: i64,
}

#[derive(Debug, Clone)]
pub struct OpportunityUpsert {
    pub source: String,
    pub external_id: String,
    pub kind: String,
    pub title: String,
    pub organization: String,
    pub location: String,
    pub remote: bool,
    pub summary: String,
    pub apply_url: String,
    pub tags: Vec<String>,
    pub closes_at_unix: Option<i64>,
    pub posted_at_unix: Option<i64>,
    /// Raw payload from the source for re-parse later.
    pub raw_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OpportunityQuery {
    pub kind: Option<String>,
    pub query: Option<String>,
    pub remote_only: bool,
    pub limit: i64,
}

// ── Catalog (master) ─────────────────────────────────────────────────────────

#[async_trait]
pub trait OpportunityCatalog: Send + Sync {
    /// Upsert by `(source, external_id)`. Returns the canonical id.
    async fn upsert(&self, spec: OpportunityUpsert) -> StoreResult<String>;

    async fn get(&self, id: &str) -> StoreResult<Option<Opportunity>>;

    /// List with optional FTS5 query + kind filter. When `query` is set
    /// the results are ranked by bm25; otherwise they're newest-first.
    async fn list(&self, q: OpportunityQuery) -> StoreResult<Vec<Opportunity>>;
}

pub struct SqliteOpportunityCatalog {
    pool: SqlitePool,
}

impl SqliteOpportunityCatalog {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl OpportunityCatalog for SqliteOpportunityCatalog {
    async fn upsert(&self, spec: OpportunityUpsert) -> StoreResult<String> {
        let now = now_unix();
        let existing: Option<(String,)> =
            sqlx::query_as("SELECT id FROM opportunity WHERE source = ? AND external_id = ?")
                .bind(&spec.source)
                .bind(&spec.external_id)
                .fetch_optional(&self.pool)
                .await?;

        let id = match existing {
            Some((id,)) => id,
            None => Uuid::new_v4().to_string(),
        };
        let tags = spec.tags.join(",");

        sqlx::query(
            r"INSERT INTO opportunity
                (id, source, external_id, kind, title, organization, location,
                 remote, summary, apply_url, tags, closes_at_unix, posted_at_unix,
                 discovered_at_unix, raw_json)
              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
              ON CONFLICT(source, external_id) DO UPDATE SET
                kind           = excluded.kind,
                title          = excluded.title,
                organization   = excluded.organization,
                location       = excluded.location,
                remote         = excluded.remote,
                summary        = excluded.summary,
                apply_url      = excluded.apply_url,
                tags           = excluded.tags,
                closes_at_unix = excluded.closes_at_unix,
                posted_at_unix = excluded.posted_at_unix,
                raw_json       = excluded.raw_json",
        )
        .bind(&id)
        .bind(&spec.source)
        .bind(&spec.external_id)
        .bind(&spec.kind)
        .bind(&spec.title)
        .bind(&spec.organization)
        .bind(&spec.location)
        .bind(i64::from(spec.remote))
        .bind(&spec.summary)
        .bind(&spec.apply_url)
        .bind(&tags)
        .bind(spec.closes_at_unix)
        .bind(spec.posted_at_unix)
        .bind(now)
        .bind(&spec.raw_json)
        .execute(&self.pool)
        .await?;

        Ok(id)
    }

    async fn get(&self, id: &str) -> StoreResult<Option<Opportunity>> {
        let row: Option<(
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            i64,
            String,
            String,
            String,
            Option<i64>,
            Option<i64>,
            i64,
        )> = sqlx::query_as(
            r"SELECT id, source, external_id, kind, title, organization, location,
                     remote, summary, apply_url, tags, closes_at_unix,
                     posted_at_unix, discovered_at_unix
              FROM opportunity WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(hydrate))
    }

    async fn list(&self, q: OpportunityQuery) -> StoreResult<Vec<Opportunity>> {
        let limit = q.limit.clamp(1, 200);
        let mut rows: Vec<(
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            i64,
            String,
            String,
            String,
            Option<i64>,
            Option<i64>,
            i64,
        )>;

        if let Some(text) = q.query.as_ref().filter(|s| !s.trim().is_empty()) {
            rows = sqlx::query_as(
                r"SELECT o.id, o.source, o.external_id, o.kind, o.title,
                         o.organization, o.location, o.remote, o.summary,
                         o.apply_url, o.tags, o.closes_at_unix, o.posted_at_unix,
                         o.discovered_at_unix
                  FROM opportunity_fts f
                  JOIN opportunity o ON o.rowid = f.rowid
                  WHERE opportunity_fts MATCH ?
                  ORDER BY bm25(opportunity_fts), o.discovered_at_unix DESC
                  LIMIT ?",
            )
            .bind(sanitize_fts(text))
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        } else {
            rows = sqlx::query_as(
                r"SELECT id, source, external_id, kind, title, organization,
                         location, remote, summary, apply_url, tags,
                         closes_at_unix, posted_at_unix, discovered_at_unix
                  FROM opportunity
                  ORDER BY discovered_at_unix DESC
                  LIMIT ?",
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        }

        if let Some(kind) = q.kind.as_ref().filter(|s| !s.is_empty()) {
            rows.retain(|r| r.3 == *kind);
        }
        if q.remote_only {
            rows.retain(|r| r.7 == 1);
        }
        Ok(rows.into_iter().map(hydrate).collect())
    }
}

fn hydrate(
    r: (
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        i64,
        String,
        String,
        String,
        Option<i64>,
        Option<i64>,
        i64,
    ),
) -> Opportunity {
    Opportunity {
        id: r.0,
        source: r.1,
        external_id: r.2,
        kind: r.3,
        title: r.4,
        organization: r.5,
        location: r.6,
        remote: r.7 == 1,
        summary: r.8,
        apply_url: r.9,
        tags: r.10,
        closes_at_unix: r.11,
        posted_at_unix: r.12,
        discovered_at_unix: r.13,
    }
}

/// Strip FTS5 special tokens so user-typed free text cannot blow up the
/// query parser (e.g. a lone `AND` or an unmatched quote).
fn sanitize_fts(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' | '*' | ':' | '(' | ')' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out.split_whitespace()
        .filter(|t| {
            !matches!(
                t.to_ascii_uppercase().as_str(),
                "AND" | "OR" | "NOT" | "NEAR"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ── Per-user state (tenant) ──────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpportunityUserState {
    pub opportunity_id: String,
    pub status: String,
    pub apply_assist_job_id: Option<String>,
    pub applied_at_unix: Option<i64>,
    pub updated_at_unix: i64,
}

#[async_trait]
pub trait OpportunityStateStore: Send + Sync {
    async fn set_status(&self, opportunity_id: &str, status: &str) -> StoreResult<()>;

    async fn link_apply_assist(&self, opportunity_id: &str, job_id: &str) -> StoreResult<()>;

    async fn get(&self, opportunity_id: &str) -> StoreResult<Option<OpportunityUserState>>;
}

pub struct SqliteOpportunityStateStore {
    pool: SqlitePool,
}

impl SqliteOpportunityStateStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl OpportunityStateStore for SqliteOpportunityStateStore {
    async fn set_status(&self, opportunity_id: &str, status: &str) -> StoreResult<()> {
        let now = now_unix();
        let applied_at = if status == "applied" { Some(now) } else { None };
        sqlx::query(
            r"INSERT INTO opportunity_user_state
                (opportunity_id, status, applied_at_unix, created_at_unix, updated_at_unix)
              VALUES (?, ?, ?, ?, ?)
              ON CONFLICT(opportunity_id) DO UPDATE SET
                status          = excluded.status,
                applied_at_unix = COALESCE(excluded.applied_at_unix,
                                           opportunity_user_state.applied_at_unix),
                updated_at_unix = excluded.updated_at_unix",
        )
        .bind(opportunity_id)
        .bind(status)
        .bind(applied_at)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn link_apply_assist(&self, opportunity_id: &str, job_id: &str) -> StoreResult<()> {
        let now = now_unix();
        sqlx::query(
            r"INSERT INTO opportunity_user_state
                (opportunity_id, status, apply_assist_job_id, created_at_unix, updated_at_unix)
              VALUES (?, 'saved', ?, ?, ?)
              ON CONFLICT(opportunity_id) DO UPDATE SET
                apply_assist_job_id = excluded.apply_assist_job_id,
                updated_at_unix     = excluded.updated_at_unix",
        )
        .bind(opportunity_id)
        .bind(job_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get(&self, opportunity_id: &str) -> StoreResult<Option<OpportunityUserState>> {
        let row: Option<(String, String, Option<String>, Option<i64>, i64)> = sqlx::query_as(
            r"SELECT opportunity_id, status, apply_assist_job_id,
                         applied_at_unix, updated_at_unix
                  FROM opportunity_user_state
                  WHERE opportunity_id = ?",
        )
        .bind(opportunity_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| OpportunityUserState {
            opportunity_id: r.0,
            status: r.1,
            apply_assist_job_id: r.2,
            applied_at_unix: r.3,
            updated_at_unix: r.4,
        }))
    }
}
