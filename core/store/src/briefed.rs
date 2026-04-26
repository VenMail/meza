//! Cross-run dedup + acknowledgement tracking for the briefings pipeline.
//!
//! The pipeline queries `fresh_for_user()` before ranking to subtract
//! already-briefed items, and calls `record_briefed()` at the end to
//! mark the set that actually made it into cards. Clients mark cards
//! acknowledged via `ack_items()`, which hard-skips those ids forever.

use async_trait::async_trait;
use sqlx::SqlitePool;

use crate::{now_unix, StoreResult};

#[derive(Debug, Clone)]
pub struct BriefedItem {
    pub item_id: String,
    pub item_type: String,
    pub briefed_at_unix: i64,
    pub re_brief_after_unix: i64,
    pub ack_at_unix: Option<i64>,
    pub last_card_id: Option<String>,
}

#[async_trait]
pub trait BriefedItemStore: Send + Sync {
    /// Return the subset of `candidate_ids` that should be SKIPPED because
    /// they were briefed recently (before their `re_brief_after_unix`) OR
    /// already acknowledged. Caller subtracts this from its candidate set.
    async fn skip_ids(
        &self,
        item_type: &str,
        candidate_ids: &[String],
        now_unix: i64,
    ) -> StoreResult<Vec<String>>;

    /// Record a batch of items as briefed. Upsert semantics: existing rows
    /// get their `briefed_at_unix` / `re_brief_after_unix` refreshed.
    async fn record_briefed(
        &self,
        item_type: &str,
        item_ids: &[String],
        card_id: Option<&str>,
        re_brief_after_unix: i64,
    ) -> StoreResult<()>;

    /// Mark a batch of items as acknowledged by the user. Acknowledged
    /// items are skipped unconditionally on future runs.
    async fn ack_items(&self, item_type: &str, item_ids: &[String]) -> StoreResult<()>;
}

// ── SQLite impl ──────────────────────────────────────────────────────────────

pub struct SqliteBriefedItemStore {
    pool: SqlitePool,
}

impl SqliteBriefedItemStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl BriefedItemStore for SqliteBriefedItemStore {
    async fn skip_ids(
        &self,
        item_type: &str,
        candidate_ids: &[String],
        now_unix: i64,
    ) -> StoreResult<Vec<String>> {
        if candidate_ids.is_empty() {
            return Ok(Vec::new());
        }

        // SQLite doesn't accept array bind — build a parameterized IN clause.
        let placeholders = vec!["?"; candidate_ids.len()].join(",");
        let sql = format!(
            "SELECT item_id FROM briefed_item
             WHERE item_type = ?
               AND item_id IN ({placeholders})
               AND (ack_at_unix IS NOT NULL OR re_brief_after_unix > ?)"
        );

        let mut q = sqlx::query_scalar::<_, String>(&sql).bind(item_type);
        for id in candidate_ids {
            q = q.bind(id);
        }
        q = q.bind(now_unix);

        let skip = q.fetch_all(&self.pool).await?;
        Ok(skip)
    }

    async fn record_briefed(
        &self,
        item_type: &str,
        item_ids: &[String],
        card_id: Option<&str>,
        re_brief_after_unix: i64,
    ) -> StoreResult<()> {
        if item_ids.is_empty() {
            return Ok(());
        }
        let now = now_unix();
        let mut tx = self.pool.begin().await?;
        for id in item_ids {
            sqlx::query(
                r"INSERT INTO briefed_item
                    (item_id, item_type, briefed_at_unix, re_brief_after_unix, last_card_id)
                  VALUES (?, ?, ?, ?, ?)
                  ON CONFLICT(item_id, item_type) DO UPDATE SET
                    briefed_at_unix     = excluded.briefed_at_unix,
                    re_brief_after_unix = excluded.re_brief_after_unix,
                    last_card_id        = COALESCE(excluded.last_card_id, briefed_item.last_card_id)",
            )
            .bind(id)
            .bind(item_type)
            .bind(now)
            .bind(re_brief_after_unix)
            .bind(card_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn ack_items(&self, item_type: &str, item_ids: &[String]) -> StoreResult<()> {
        if item_ids.is_empty() {
            return Ok(());
        }
        let now = now_unix();
        let placeholders = vec!["?"; item_ids.len()].join(",");
        let sql = format!(
            "UPDATE briefed_item SET ack_at_unix = ?
             WHERE item_type = ? AND item_id IN ({placeholders})"
        );
        let mut q = sqlx::query(&sql).bind(now).bind(item_type);
        for id in item_ids {
            q = q.bind(id);
        }
        q.execute(&self.pool).await?;
        Ok(())
    }
}
