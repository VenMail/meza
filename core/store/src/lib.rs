//! Tenant-scoped SQLite store for Mezaam.
//!
//! Architecture:
//!
//!   ┌───────────────────┐         ┌──────────────────────┐
//!   │  master.sqlite    │────────▶│  tenant/<uid>.sqlite │
//!   │  - tenant         │ path    │  - message_envelope  │
//!   │  - opportunity    │         │  - briefed_item      │
//!   │  - opp_embedding  │         │  - skill_job         │
//!   └───────────────────┘         │  - ...               │
//!                                 └──────────────────────┘
//!
//! The `Store` owns the master pool + a bounded LRU cache of per-user
//! tenant pools. Callers resolve a tenant by user id and receive a
//! ready-to-use `TenantPool` handle; opening a pool for a brand-new
//! user lazily creates the SQLite file, runs the tenant schema, and
//! registers it in the master `tenant` table.
//!
//! All domain stores (`BriefedItemStore`, `SkillJobStore`, ...) are
//! trait interfaces with a default SQLite impl in this crate. This
//! keeps the rest of the codebase decoupled from sqlx.

use std::{path::PathBuf, sync::Arc, time::Duration};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};
use thiserror::Error;
use tokio::sync::RwLock;

pub mod blob;
pub mod briefed;
pub mod opportunity;
pub mod skill_job;

pub use blob::{
    from_env as blob_from_env, key_for as blob_key_for, sha256_hex, BlobStore, FilesystemBlobStore,
    S3BlobStore,
};
pub use briefed::{BriefedItem, BriefedItemStore, SqliteBriefedItemStore};
pub use opportunity::{
    Opportunity, OpportunityCatalog, OpportunityQuery, OpportunityStateStore, OpportunityUpsert,
    OpportunityUserState, SqliteOpportunityCatalog, SqliteOpportunityStateStore,
};
pub use skill_job::{SkillJob, SkillJobInsert, SkillJobStatus, SkillJobStore, SqliteSkillJobStore};

// ── Errors ────────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlx: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("tenant not registered: {0}")]
    UnknownTenant(String),
    #[error("config: {0}")]
    Config(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

// ── Embedded schemas ─────────────────────────────────────────────────────────
// Baked at compile time so deployments never ship a stray .sql file.

const MASTER_SCHEMA: &str = include_str!("../../../infra/sqlite/master_schema.sql");
const TENANT_SCHEMA: &str = include_str!("../../../infra/sqlite/tenant_schema.sql");

// ── Config ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct StoreConfig {
    /// Directory that holds `master.sqlite` and the `tenants/` subfolder.
    /// Default: `./data`. Created on first use.
    pub data_dir: PathBuf,
    /// Max number of tenant pools held warm.
    pub tenant_cache_cap: usize,
    /// Per-pool connection cap.
    pub pool_max_conns: u32,
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            data_dir: std::env::var("MEZAAM_DATA_DIR")
                .map_or_else(|_| PathBuf::from("./data"), PathBuf::from),
            tenant_cache_cap: 256,
            pool_max_conns: 4,
        }
    }
}

// ── Master + tenant pools ────────────────────────────────────────────────────

#[derive(Clone)]
pub struct Store {
    inner: Arc<StoreInner>,
}

struct StoreInner {
    cfg: StoreConfig,
    master: SqlitePool,
    tenants: RwLock<TenantCache>,
}

struct TenantCache {
    cap: usize,
    order: Vec<String>,
    pools: std::collections::HashMap<String, SqlitePool>,
}

/// Handle to a single tenant's pool. Cheap to clone.
#[derive(Clone)]
pub struct TenantPool {
    pub user_id: String,
    pub pool: SqlitePool,
}

impl Store {
    pub async fn open(cfg: StoreConfig) -> StoreResult<Self> {
        tokio::fs::create_dir_all(&cfg.data_dir).await?;
        tokio::fs::create_dir_all(cfg.data_dir.join("tenants")).await?;

        let master_path = cfg.data_dir.join("master.sqlite");
        let master = connect(&master_path, cfg.pool_max_conns).await?;
        apply_schema(&master, MASTER_SCHEMA).await?;

        Ok(Self {
            inner: Arc::new(StoreInner {
                cfg: cfg.clone(),
                master,
                tenants: RwLock::new(TenantCache {
                    cap: cfg.tenant_cache_cap,
                    order: Vec::new(),
                    pools: std::collections::HashMap::new(),
                }),
            }),
        })
    }

    pub fn master(&self) -> &SqlitePool {
        &self.inner.master
    }

    /// Resolve or create a tenant pool.
    pub async fn tenant(&self, user_id: &str) -> StoreResult<TenantPool> {
        // Fast path: cached pool.
        {
            let cache = self.inner.tenants.read().await;
            if let Some(p) = cache.pools.get(user_id) {
                return Ok(TenantPool {
                    user_id: user_id.to_owned(),
                    pool: p.clone(),
                });
            }
        }

        // Slow path: register + open.
        let now = now_unix();
        let rel_path = format!("tenants/{user_id}.sqlite");
        let abs_path = self.inner.cfg.data_dir.join(&rel_path);

        // Upsert registry row.
        sqlx::query(
            r"INSERT INTO tenant (user_id, db_path, schema_version, created_at_unix, last_accessed_unix)
              VALUES (?, ?, 1, ?, ?)
              ON CONFLICT(user_id) DO UPDATE SET last_accessed_unix = excluded.last_accessed_unix",
        )
        .bind(user_id)
        .bind(&rel_path)
        .bind(now)
        .bind(now)
        .execute(self.master())
        .await?;

        let pool = connect(&abs_path, self.inner.cfg.pool_max_conns).await?;
        apply_schema(&pool, TENANT_SCHEMA).await?;

        // Cache with simple LRU eviction.
        let mut cache = self.inner.tenants.write().await;
        if cache.pools.len() >= cache.cap {
            if let Some(evict) = cache.order.first().cloned() {
                cache.order.remove(0);
                if let Some(old) = cache.pools.remove(&evict) {
                    old.close().await;
                }
            }
        }
        cache.pools.insert(user_id.to_owned(), pool.clone());
        cache.order.retain(|u| u != user_id);
        cache.order.push(user_id.to_owned());

        Ok(TenantPool {
            user_id: user_id.to_owned(),
            pool,
        })
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

async fn connect(path: &std::path::Path, max_conns: u32) -> StoreResult<SqlitePool> {
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(max_conns)
        .connect_with(opts)
        .await?;
    Ok(pool)
}

async fn apply_schema(pool: &SqlitePool, ddl: &str) -> StoreResult<()> {
    // We split the script into individual statements and run them one at a
    // time so that idempotent ALTER TABLE migrations (used to upgrade an
    // existing tenant DB to a newer schema) can be tolerated when the
    // column / table already exists. SQLite has no `ADD COLUMN IF NOT
    // EXISTS`, so the only safe pattern is "try, swallow the specific
    // duplicate error".
    for stmt in split_sql(ddl) {
        let trimmed = stmt.trim();
        if trimmed.is_empty() {
            continue;
        }
        match sqlx::query(trimmed).execute(pool).await {
            Ok(_) => {}
            Err(e) => {
                if is_benign_migration_error(&e) {
                    continue;
                }
                return Err(StoreError::from(e));
            }
        }
    }
    Ok(())
}

/// Split a SQL script on top-level `;` boundaries. Naïve but sufficient —
/// our schema files don't use `;` inside string literals, and trigger
/// bodies (`BEGIN … END;`) are kept whole by tracking depth.
///
/// Word-boundary keyword detection (no trim): `BEGIN` only fires when
/// the last token of `buf` is exactly `BEGIN` and the lookahead char is
/// whitespace, so trailing whitespace after the keyword does not
/// re-trigger the increment on every following space.
fn split_sql(ddl: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut in_string = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut depth_begin = 0i32;
    let bytes = ddl.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        let next = if i + 1 < bytes.len() {
            bytes[i + 1] as char
        } else {
            '\0'
        };
        if in_line_comment {
            buf.push(c);
            if c == '\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            buf.push(c);
            if c == '*' && next == '/' {
                buf.push(next);
                in_block_comment = false;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if !in_string {
            if c == '-' && next == '-' {
                in_line_comment = true;
                buf.push(c);
                i += 1;
                continue;
            }
            if c == '/' && next == '*' {
                in_block_comment = true;
                buf.push(c);
                i += 1;
                continue;
            }
            if c == '\'' {
                in_string = true;
                buf.push(c);
                i += 1;
                continue;
            }
            // Track BEGIN…END blocks (used by triggers). Word-bounded
            // keyword detection — `buf` must literally end with the
            // keyword (no trailing whitespace), and the lookahead char
            // must be whitespace or `;` so we don't re-fire on every
            // following space.
            if c.is_whitespace() && ends_with_keyword(&buf, "BEGIN") {
                depth_begin += 1;
            }
            if depth_begin > 0 && (c == ';' || c.is_whitespace()) && ends_with_keyword(&buf, "END")
            {
                depth_begin -= 1;
            }
            if c == ';' && depth_begin == 0 {
                buf.push(c);
                out.push(std::mem::take(&mut buf));
                i += 1;
                continue;
            }
        } else if c == '\'' {
            // Lookahead for escaped quote.
            if next == '\'' {
                buf.push(c);
                buf.push(next);
                i += 2;
                continue;
            }
            in_string = false;
        }
        buf.push(c);
        i += 1;
    }
    if !buf.trim().is_empty() {
        out.push(buf);
    }
    out
}

/// True iff `buf` ends with `kw` (case-insensitive ASCII) AND the
/// character immediately before `kw` is not alphanumeric / `_` (so
/// `BEGIN` matches but `STARTBEGIN` does not). Does NOT trim trailing
/// whitespace — callers gate on the lookahead char instead, which
/// lets us catch the keyword exactly once.
fn ends_with_keyword(buf: &str, kw: &str) -> bool {
    let bb = buf.as_bytes();
    let kb = kw.as_bytes();
    if bb.len() < kb.len() {
        return false;
    }
    let start = bb.len() - kb.len();
    for j in 0..kb.len() {
        if bb[start + j].to_ascii_uppercase() != kb[j].to_ascii_uppercase() {
            return false;
        }
    }
    if start > 0 {
        let prev = bb[start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return false;
        }
    }
    true
}

/// Treat duplicate-column / already-exists errors as benign so the schema
/// file can carry idempotent migrations alongside its CREATE TABLE block.
fn is_benign_migration_error(e: &sqlx::Error) -> bool {
    let msg = e.to_string().to_ascii_lowercase();
    msg.contains("duplicate column name") || msg.contains("already exists")
}

#[inline]
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod schema_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    /// Apply the embedded tenant schema to an in-memory DB and check
    /// that the post-Sprint-1 columns + tables actually exist. Catches
    /// regressions in the split_sql helper when triggers or migrations
    /// are reshuffled.
    #[tokio::test]
    async fn tenant_schema_applies_with_new_columns_and_tables() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("open in-memory");
        apply_schema(&pool, TENANT_SCHEMA)
            .await
            .expect("apply schema");

        // New envelope columns.
        let cols: Vec<(i64, String, String)> =
            sqlx::query_as("SELECT cid, name, type FROM pragma_table_info('message_envelope')")
                .fetch_all(&pool)
                .await
                .expect("table_info");
        let names: Vec<&str> = cols.iter().map(|(_, n, _)| n.as_str()).collect();
        for required in [
            "in_reply_to",
            "references_chain",
            "origin_ip",
            "origin_country",
            "origin_city",
            "origin_relay",
            "is_bulk",
            "list_id",
            "unsubscribe_url",
            "auth_dkim",
            "auth_spf",
            "auth_dmarc",
            "auto_submitted",
        ] {
            assert!(
                names.contains(&required),
                "column {required} missing — schema migration regressed"
            );
        }

        // New tables.
        for table in [
            "briefing_visit_cursor",
            "autonomous_action_log",
            "cached_doc",
            "understanding_entity",
            "understanding_correction",
            "mail_task",
            "planner_run",
            "action_plan",
            "semantic_document",
            "semantic_embedding",
            "mail_memory_map",
            "proactive_suggestion",
        ] {
            let row: Option<(String,)> =
                sqlx::query_as("SELECT name FROM sqlite_master WHERE type='table' AND name=?")
                    .bind(table)
                    .fetch_optional(&pool)
                    .await
                    .expect("sqlite_master");
            assert!(row.is_some(), "table {table} missing");
        }

        let understanding_cols: Vec<(i64, String, String)> =
            sqlx::query_as("SELECT cid, name, type FROM pragma_table_info('understanding_entity')")
                .fetch_all(&pool)
                .await
                .expect("understanding table_info");
        let understanding_names: Vec<&str> = understanding_cols
            .iter()
            .map(|(_, n, _)| n.as_str())
            .collect();
        for required in [
            "entity_type",
            "subject_key",
            "attributes_json",
            "source_message_id",
            "source_thread_id",
            "citations_json",
            "provenance_json",
            "confidence",
            "status",
            "correction_of_id",
            "corrected_by",
            "last_seen_unix",
            "deleted_at_unix",
            "delete_reason",
        ] {
            assert!(
                understanding_names.contains(&required),
                "understanding column {required} missing - schema migration regressed"
            );
        }

        let version: Option<(String,)> =
            sqlx::query_as("SELECT value FROM schema_meta WHERE key = 'version'")
                .fetch_optional(&pool)
                .await
                .expect("schema version");
        assert_eq!(version.as_ref().map(|v| v.0.as_str()), Some("5"));

        let account_cols: Vec<(i64, String, String)> =
            sqlx::query_as("SELECT cid, name, type FROM pragma_table_info('mail_account')")
                .fetch_all(&pool)
                .await
                .expect("mail_account table_info");
        let account_names: Vec<&str> = account_cols.iter().map(|(_, n, _)| n.as_str()).collect();
        for required in [
            "gmail_history_id",
            "gmail_watch_expiration_unix",
            "gmail_watch_topic",
            "sync_state_json",
            "provider_capabilities_json",
        ] {
            assert!(
                account_names.contains(&required),
                "mail_account column {required} missing - schema migration regressed"
            );
        }

        let ledger_cols: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT cid, name, type FROM pragma_table_info('autonomous_action_log')",
        )
        .fetch_all(&pool)
        .await
        .expect("ledger table_info");
        let ledger_names: Vec<&str> = ledger_cols.iter().map(|(_, n, _)| n.as_str()).collect();
        for required in [
            "trigger_source",
            "citations_json",
            "risk",
            "confidence",
            "provider_request_id",
            "provider_result_json",
            "undo_available",
            "feedback_state",
            "feedback_note",
        ] {
            assert!(
                ledger_names.contains(&required),
                "ledger column {required} missing — schema migration regressed"
            );
        }

        // Re-apply: must stay idempotent.
        apply_schema(&pool, TENANT_SCHEMA).await.expect("re-apply");
    }

    /// The split_sql helper must keep `BEGIN…END;` trigger bodies as a
    /// single statement so the `;` inside the body doesn't terminate
    /// the trigger early. Direct unit test.
    #[test]
    fn split_sql_keeps_trigger_bodies_intact() {
        let ddl = r"
            CREATE TABLE t (a INTEGER);
            CREATE TRIGGER t_ai AFTER INSERT ON t BEGIN
                UPDATE t SET a = a + 1;
                INSERT INTO t (a) VALUES (0);
            END;
            CREATE INDEX t_idx ON t(a);
        ";
        let parts = split_sql(ddl);
        assert_eq!(parts.len(), 3);
        assert!(parts[1].contains("CREATE TRIGGER"));
        assert!(parts[1].contains("INSERT INTO t (a) VALUES (0)"));
        assert!(parts[1].trim_end().ends_with("END;"));
    }
}
