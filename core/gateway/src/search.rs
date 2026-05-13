//! `/v1/search` -- hybrid email search.
//!
//! The long-term production path is Postgres + pgvector (the SQL constants live
//! in `mezaam-search`). Today, the gateway can already provide useful mail
//! search by querying the same tenant SQLite cache that Gmail/IMAP sync writes.

use std::{collections::HashSet, time::Instant};

use crate::openai::{deterministic_local_embedding, OpenAiEmbeddingProvider};
use axum::{extract::State, http::StatusCode, Json};
use mezaam_search::{fuse_scores, MatchedVia, SearchHit, SearchMode, SearchResponse};
use mezaam_store::{now_unix, Store};
use serde::Deserialize;
use sqlx::Row;
use thiserror::Error;

/// Sub-state extracted from `AppState` for search handlers.
#[derive(Clone)]
pub struct SearchState {
    pub store: Option<Store>,
}

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("persistence not configured")]
    NoStore,
    #[error("query text is empty")]
    EmptyQuery,
    #[error("query text too long (max 200 chars)")]
    QueryTooLong,
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
    #[error("upstream: {0}")]
    Upstream(String),
}

impl axum::response::IntoResponse for SearchError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::EmptyQuery | Self::QueryTooLong => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Store(_) | Self::Upstream(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(serde_json::json!({"error": self.to_string()}))).into_response()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GatewaySearchQuery {
    pub user_id: String,
    pub account_id: Option<String>,
    #[serde(alias = "query")]
    pub text: String,
    #[serde(default)]
    pub mode: SearchMode,
    #[serde(default = "default_limit")]
    pub limit: u32,
    #[serde(default)]
    pub only_unread: bool,
    #[serde(default)]
    pub only_inbox: bool,
    #[serde(default)]
    pub only_with_attachments: bool,
    #[serde(default = "default_include_bulk")]
    pub include_bulk: bool,
    #[serde(default)]
    pub from_contains: Option<String>,
    #[serde(default)]
    pub newer_than_unix: Option<i64>,
    #[serde(default)]
    pub older_than_unix: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct SearchIndexRequest {
    pub user_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default = "default_index_limit")]
    pub limit: u32,
    /// Explicit test/dev escape hatch. Production semantic indexing requires
    /// a configured embedding provider.
    #[serde(default)]
    pub allow_local_embeddings: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct SearchIndexResponse {
    pub indexed: usize,
    pub semantic_available: bool,
    pub provider: String,
    pub model: String,
}

fn default_limit() -> u32 {
    10
}

fn default_include_bulk() -> bool {
    true
}

fn default_index_limit() -> u32 {
    500
}

impl GatewaySearchQuery {
    #[cfg(test)]
    fn new(user_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            user_id: user_id.into(),
            account_id: None,
            text: text.into(),
            mode: SearchMode::Hybrid,
            limit: default_limit(),
            only_unread: false,
            only_inbox: false,
            only_with_attachments: false,
            include_bulk: default_include_bulk(),
            from_contains: None,
            newer_than_unix: None,
            older_than_unix: None,
        }
    }
}

struct SearchFilters {
    account_id: Option<String>,
    only_unread: i64,
    only_inbox: i64,
    only_with_attachments: i64,
    include_bulk: i64,
    from_pattern: Option<String>,
    newer_than_unix: Option<i64>,
    older_than_unix: Option<i64>,
}

impl SearchFilters {
    fn from_query(query: &GatewaySearchQuery) -> Self {
        let account_id = query.account_id.as_deref().map(str::trim).and_then(|s| {
            if s.is_empty() {
                None
            } else {
                Some(s.to_owned())
            }
        });
        let from_pattern = query
            .from_contains
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                let clipped = s.chars().take(120).collect::<String>();
                format!("%{}%", escape_like(&clipped.to_ascii_lowercase()))
            });
        Self {
            account_id,
            only_unread: if query.only_unread { 1 } else { 0 },
            only_inbox: if query.only_inbox { 1 } else { 0 },
            only_with_attachments: if query.only_with_attachments { 1 } else { 0 },
            include_bulk: if query.include_bulk { 1 } else { 0 },
            from_pattern,
            newer_than_unix: query.newer_than_unix,
            older_than_unix: query.older_than_unix,
        }
    }
}

/// `POST /v1/search`
///
/// Body: [`GatewaySearchQuery`] (JSON). `user_id` is the tenant id used by
/// the mail sync pipeline, not necessarily a UUID; this keeps search aligned
/// with Flutter's durable `user-<uuid>` ids.
/// Returns: [`SearchResponse`] with thread hits sorted by descending relevance.
pub async fn handle_search(
    State(state): State<SearchState>,
    Json(mut query): Json<GatewaySearchQuery>,
) -> Result<Json<SearchResponse>, SearchError> {
    let text = query.text.trim().to_string();
    if text.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    if text.chars().count() > 200 {
        return Err(SearchError::QueryTooLong);
    }
    query.text = text;
    query.limit = query.limit.clamp(1, 20);

    let store = state.store.as_ref().ok_or(SearchError::NoStore)?;
    let started = Instant::now();
    let hits = sqlite_search(store, &query).await?;

    Ok(Json(SearchResponse {
        hits,
        elapsed_ms: started.elapsed().as_millis() as u64,
        mode_used: query.mode,
    }))
}

async fn sqlite_search(
    store: &Store,
    query: &GatewaySearchQuery,
) -> Result<Vec<SearchHit>, SearchError> {
    let tenant = store.tenant(query.user_id.trim()).await?;
    let filters = SearchFilters::from_query(query);
    let limit = i64::from(query.limit);
    let mut hits = Vec::new();
    let mut seen = HashSet::new();

    if matches!(query.mode, SearchMode::FullText | SearchMode::Hybrid) {
        hits.extend(sqlite_fts_hits(&tenant.pool, &query.text, &filters, limit, &mut seen).await?);
    }

    if hits.len() < query.limit as usize
        && matches!(query.mode, SearchMode::FullText | SearchMode::Hybrid)
    {
        let remaining = i64::from(query.limit) - hits.len() as i64;
        hits.extend(
            sqlite_attachment_hits(
                &tenant.pool,
                &query.text,
                &filters,
                remaining.max(0),
                &mut seen,
            )
            .await?,
        );
    }

    if hits.len() < query.limit as usize
        && matches!(query.mode, SearchMode::Fuzzy | SearchMode::Hybrid)
    {
        let remaining = i64::from(query.limit) - hits.len() as i64;
        hits.extend(
            sqlite_like_hits(
                &tenant.pool,
                &query.text,
                &filters,
                remaining.max(0),
                &mut seen,
            )
            .await?,
        );
    }

    if hits.len() < query.limit as usize
        && matches!(query.mode, SearchMode::Semantic | SearchMode::Hybrid)
    {
        let remaining = i64::from(query.limit) - hits.len() as i64;
        hits.extend(
            sqlite_semantic_hits(
                &tenant.pool,
                &query.text,
                &filters,
                remaining.max(0),
                &mut seen,
            )
            .await?,
        );
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.days_ago.cmp(&b.days_ago))
    });
    hits.truncate(query.limit as usize);
    Ok(hits)
}

async fn sqlite_semantic_hits(
    pool: &sqlx::SqlitePool,
    raw_query: &str,
    filters: &SearchFilters,
    limit: i64,
    seen: &mut HashSet<String>,
) -> Result<Vec<SearchHit>, SearchError> {
    if limit <= 0 {
        return Ok(Vec::new());
    }
    let query_vec = match semantic_query_vector(pool, raw_query).await? {
        Some(v) => v,
        None => return Ok(Vec::new()),
    };
    let rows = sqlx::query(
        r"SELECT d.account_id, d.thread_id, d.source_id, d.title, d.body,
                 d.citations_json, e.vector_blob, e.dim,
                 latest.subject, latest.body_preview, latest.from_address,
                 latest.from_domain, latest.folder, latest.unread,
                 latest.has_attachments, latest.is_bulk,
                 COALESCE(latest.sent_at_unix, d.updated_at_unix) AS latest_at
          FROM semantic_document d
          JOIN semantic_embedding e ON e.document_id = d.id
          LEFT JOIN message_envelope latest ON latest.rowid = (
              SELECT rowid
              FROM message_envelope
              WHERE thread_id = d.thread_id
                AND (? IS NULL OR account_id = ?)
              ORDER BY sent_at_unix DESC, server_seq DESC
              LIMIT 1
          )
          WHERE (? IS NULL OR d.account_id = ?)
            AND (? = 0 OR latest.unread = 1)
            AND (? = 0 OR latest.folder = 'inbox')
            AND (? = 0 OR latest.has_attachments = 1)
            AND (? = 1 OR latest.is_bulk = 0)
            AND (? IS NULL OR COALESCE(latest.sent_at_unix, d.updated_at_unix) >= ?)
            AND (? IS NULL OR COALESCE(latest.sent_at_unix, d.updated_at_unix) < ?)
            AND (? IS NULL OR lower(COALESCE(latest.from_address, '') || ' ' || COALESCE(latest.from_domain, '')) LIKE ? ESCAPE '\')
          LIMIT 200",
    )
    .bind(filters.account_id.as_deref())
    .bind(filters.account_id.as_deref())
    .bind(filters.account_id.as_deref())
    .bind(filters.account_id.as_deref())
    .bind(filters.only_unread)
    .bind(filters.only_inbox)
    .bind(filters.only_with_attachments)
    .bind(filters.include_bulk)
    .bind(filters.newer_than_unix)
    .bind(filters.newer_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.from_pattern.as_deref())
    .bind(filters.from_pattern.as_deref())
    .fetch_all(pool)
    .await
    .map_err(|e| SearchError::Upstream(e.to_string()))?;

    let mut scored = Vec::new();
    for row in rows {
        let dim: i64 = row.get("dim");
        if dim as usize != query_vec.len() {
            continue;
        }
        let blob: Vec<u8> = row.get("vector_blob");
        let Some(vec) = decode_f32_blob(&blob, dim as usize) else {
            continue;
        };
        let sim = cosine(&query_vec, &vec);
        if sim < 0.30 {
            continue;
        }
        scored.push((sim, row));
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut hits = Vec::new();
    for (sim, row) in scored.into_iter().take(limit as usize) {
        let account: Option<String> = row.get("account_id");
        let thread_id: Option<String> = row.get("thread_id");
        let Some(thread_id) = thread_id else { continue };
        let key = format!("{}:{thread_id}", account.as_deref().unwrap_or(""));
        if !seen.insert(key) {
            continue;
        }
        hits.push(semantic_row_to_hit(&row, sim, raw_query));
    }
    Ok(hits)
}

async fn semantic_query_vector(
    pool: &sqlx::SqlitePool,
    raw_query: &str,
) -> Result<Option<Vec<f32>>, SearchError> {
    let row = sqlx::query(
        "SELECT dim, provider, model FROM semantic_embedding ORDER BY updated_at_unix DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| SearchError::Upstream(e.to_string()))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let dim: i64 = row.get("dim");
    if dim <= 0 {
        return Ok(None);
    }
    let provider: String = row.get("provider");
    if provider == "local" {
        return Ok(Some(deterministic_local_embedding(raw_query, dim as usize)));
    }
    if provider == "openai" {
        let Some(embedder) = OpenAiEmbeddingProvider::from_env() else {
            return Ok(None);
        };
        let embedding = embedder
            .embed(raw_query)
            .await
            .map_err(|e| SearchError::Upstream(e.to_string()))?;
        if embedding.values.len() == dim as usize {
            return Ok(Some(embedding.values));
        }
    }
    Ok(None)
}

fn semantic_row_to_hit(row: &sqlx::sqlite::SqliteRow, sim: f32, raw_query: &str) -> SearchHit {
    let thread_id: Option<String> = row.get("thread_id");
    let title: String = row.get("title");
    let body: String = row.get("body");
    let subject: Option<String> = row.get("subject");
    let _body_preview: Option<String> = row.get("body_preview");
    let from_address: Option<String> = row.get("from_address");
    let from_domain: Option<String> = row.get("from_domain");
    let folder: Option<String> = row.get("folder");
    let unread: Option<i64> = row.get("unread");
    let has_attachments: Option<i64> = row.get("has_attachments");
    let is_bulk: Option<i64> = row.get("is_bulk");
    let latest_at: i64 = row.get("latest_at");
    let subject_summary = subject
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            if title.trim().is_empty() {
                None
            } else {
                Some(title.clone())
            }
        })
        .unwrap_or_else(|| truncate_summary(&body));
    let from_address = from_address.unwrap_or_default();
    let from_domain = from_domain
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| domain_from_email(&from_address));
    SearchHit {
        thread_id: thread_id.unwrap_or_else(|| row.get::<String, _>("source_id")),
        subject_summary: subject_summary.clone(),
        from_domain,
        counterparty_label: label_from_email(&from_address),
        days_ago: ((now_unix() - latest_at).max(0) / 86_400) as u32,
        score: fuse_scores(None, None, Some(sim.clamp(0.0, 1.0))),
        matched_via: MatchedVia {
            full_text: false,
            fuzzy: false,
            semantic: true,
        },
        why: Some(format!("semantic match for \"{}\"", raw_query.trim())),
        citation: Some(format!(
            "{}: {}",
            if from_address.is_empty() {
                "semantic index"
            } else {
                &from_address
            },
            subject_summary
        )),
        labels: result_labels(
            folder.as_deref().unwrap_or(""),
            unread.unwrap_or(0),
            has_attachments.unwrap_or(0),
            is_bulk.unwrap_or(0),
        ),
    }
}

async fn sqlite_fts_hits(
    pool: &sqlx::SqlitePool,
    raw_query: &str,
    filters: &SearchFilters,
    limit: i64,
    seen: &mut HashSet<String>,
) -> Result<Vec<SearchHit>, SearchError> {
    let fts_query = sanitize_fts_query(raw_query);
    if fts_query.is_empty() || limit <= 0 {
        return Ok(Vec::new());
    }

    let rows = sqlx::query(
        r"WITH matched AS (
              SELECT e.account_id,
                     e.thread_id,
                     MAX(e.sent_at_unix) AS latest_at
              FROM message_fts
              JOIN message_envelope e ON e.rowid = message_fts.rowid
              WHERE message_fts MATCH ?
                AND (? IS NULL OR e.account_id = ?)
                AND (? = 0 OR e.unread = 1)
                AND (? = 0 OR e.folder = 'inbox')
                AND (? = 0 OR e.has_attachments = 1)
                AND (? = 1 OR e.is_bulk = 0)
                AND (? IS NULL OR e.sent_at_unix >= ?)
                AND (? IS NULL OR e.sent_at_unix < ?)
                AND (? IS NULL OR lower(e.from_address || ' ' || e.from_domain) LIKE ? ESCAPE '\')
              GROUP BY e.account_id, e.thread_id
          )
          SELECT m.account_id, m.thread_id, latest.subject, latest.body_preview,
                 latest.from_address, latest.from_domain, latest.folder,
                 latest.unread, latest.has_attachments, latest.is_bulk,
                 m.latest_at
          FROM matched m
          JOIN message_envelope latest ON latest.rowid = (
              SELECT rowid
              FROM message_envelope
              WHERE account_id = m.account_id AND thread_id = m.thread_id
              ORDER BY sent_at_unix DESC, server_seq DESC
              LIMIT 1
          )
          ORDER BY m.latest_at DESC
          LIMIT ?",
    )
    .bind(fts_query)
    .bind(filters.account_id.as_deref())
    .bind(filters.account_id.as_deref())
    .bind(filters.only_unread)
    .bind(filters.only_inbox)
    .bind(filters.only_with_attachments)
    .bind(filters.include_bulk)
    .bind(filters.newer_than_unix)
    .bind(filters.newer_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.from_pattern.as_deref())
    .bind(filters.from_pattern.as_deref())
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| SearchError::Upstream(e.to_string()))?;

    let mut hits = Vec::with_capacity(rows.len());
    for row in rows {
        let account: String = row.get("account_id");
        let thread_id: String = row.get("thread_id");
        let key = format!("{account}:{thread_id}");
        if !seen.insert(key) {
            continue;
        }
        hits.push(row_to_hit(
            &row,
            MatchedVia {
                full_text: true,
                fuzzy: false,
                semantic: false,
            },
            score_for_text(raw_query, &row, true),
            raw_query,
            "keyword match",
        ));
    }
    Ok(hits)
}

async fn sqlite_attachment_hits(
    pool: &sqlx::SqlitePool,
    raw_query: &str,
    filters: &SearchFilters,
    limit: i64,
    seen: &mut HashSet<String>,
) -> Result<Vec<SearchHit>, SearchError> {
    let fts_query = sanitize_fts_query(raw_query);
    if fts_query.is_empty() || limit <= 0 {
        return Ok(Vec::new());
    }

    let rows = sqlx::query(
        r"WITH matched AS (
              SELECT e.account_id,
                     e.thread_id,
                     MAX(e.sent_at_unix) AS latest_at
              FROM attachment_fts
              JOIN attachment_meta a ON a.rowid = attachment_fts.rowid
              JOIN message_envelope e ON e.id = a.message_id
              WHERE attachment_fts MATCH ?
                AND (? IS NULL OR e.account_id = ?)
                AND (? = 0 OR e.unread = 1)
                AND (? = 0 OR e.folder = 'inbox')
                AND (? = 0 OR e.has_attachments = 1)
                AND (? = 1 OR e.is_bulk = 0)
                AND (? IS NULL OR e.sent_at_unix >= ?)
                AND (? IS NULL OR e.sent_at_unix < ?)
                AND (? IS NULL OR lower(e.from_address || ' ' || e.from_domain) LIKE ? ESCAPE '\')
              GROUP BY e.account_id, e.thread_id
          )
          SELECT m.account_id, m.thread_id, latest.subject, latest.body_preview,
                 latest.from_address, latest.from_domain, latest.folder,
                 latest.unread, latest.has_attachments, latest.is_bulk,
                 m.latest_at
          FROM matched m
          JOIN message_envelope latest ON latest.rowid = (
              SELECT rowid
              FROM message_envelope
              WHERE account_id = m.account_id AND thread_id = m.thread_id
              ORDER BY sent_at_unix DESC, server_seq DESC
              LIMIT 1
          )
          ORDER BY m.latest_at DESC
          LIMIT ?",
    )
    .bind(fts_query)
    .bind(filters.account_id.as_deref())
    .bind(filters.account_id.as_deref())
    .bind(filters.only_unread)
    .bind(filters.only_inbox)
    .bind(filters.only_with_attachments)
    .bind(filters.include_bulk)
    .bind(filters.newer_than_unix)
    .bind(filters.newer_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.from_pattern.as_deref())
    .bind(filters.from_pattern.as_deref())
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| SearchError::Upstream(e.to_string()))?;

    let mut hits = Vec::with_capacity(rows.len());
    for row in rows {
        let account: String = row.get("account_id");
        let thread_id: String = row.get("thread_id");
        let key = format!("{account}:{thread_id}");
        if !seen.insert(key) {
            continue;
        }
        hits.push(row_to_hit(
            &row,
            MatchedVia {
                full_text: true,
                fuzzy: false,
                semantic: false,
            },
            fuse_scores(Some(0.74), None, None),
            raw_query,
            "attachment filename or extracted keyword matched",
        ));
    }
    Ok(hits)
}

async fn sqlite_like_hits(
    pool: &sqlx::SqlitePool,
    raw_query: &str,
    filters: &SearchFilters,
    limit: i64,
    seen: &mut HashSet<String>,
) -> Result<Vec<SearchHit>, SearchError> {
    if limit <= 0 {
        return Ok(Vec::new());
    }
    let pattern = format!("%{}%", escape_like(&raw_query.to_ascii_lowercase()));
    let rows = sqlx::query(
        r"WITH matched AS (
              SELECT e.account_id,
                     e.thread_id,
                     MAX(e.sent_at_unix) AS latest_at,
                     MAX(
                       CASE WHEN lower(e.subject) LIKE ? ESCAPE '\' THEN 3 ELSE 0 END +
                       CASE WHEN lower(e.from_address) LIKE ? ESCAPE '\' THEN 2 ELSE 0 END +
                       CASE WHEN lower(e.from_domain) LIKE ? ESCAPE '\' THEN 2 ELSE 0 END +
                       CASE WHEN lower(e.body_preview) LIKE ? ESCAPE '\' THEN 1 ELSE 0 END
                     ) AS score_hint
              FROM message_envelope e
              WHERE (? IS NULL OR e.account_id = ?)
                AND (? = 0 OR e.unread = 1)
                AND (? = 0 OR e.folder = 'inbox')
                AND (? = 0 OR e.has_attachments = 1)
                AND (? = 1 OR e.is_bulk = 0)
                AND (? IS NULL OR e.sent_at_unix >= ?)
                AND (? IS NULL OR e.sent_at_unix < ?)
                AND (? IS NULL OR lower(e.from_address || ' ' || e.from_domain) LIKE ? ESCAPE '\')
                AND (
                  lower(e.subject) LIKE ? ESCAPE '\'
                  OR lower(e.from_address) LIKE ? ESCAPE '\'
                  OR lower(e.from_domain) LIKE ? ESCAPE '\'
                  OR lower(e.body_preview) LIKE ? ESCAPE '\'
                )
              GROUP BY e.account_id, e.thread_id
          )
          SELECT m.account_id, m.thread_id, latest.subject, latest.body_preview,
                 latest.from_address, latest.from_domain, latest.folder,
                 latest.unread, latest.has_attachments, latest.is_bulk,
                 m.latest_at, m.score_hint
          FROM matched m
          JOIN message_envelope latest ON latest.rowid = (
              SELECT rowid
              FROM message_envelope
              WHERE account_id = m.account_id AND thread_id = m.thread_id
              ORDER BY sent_at_unix DESC, server_seq DESC
              LIMIT 1
          )
          ORDER BY m.score_hint DESC, m.latest_at DESC
          LIMIT ?",
    )
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(filters.account_id.as_deref())
    .bind(filters.account_id.as_deref())
    .bind(filters.only_unread)
    .bind(filters.only_inbox)
    .bind(filters.only_with_attachments)
    .bind(filters.include_bulk)
    .bind(filters.newer_than_unix)
    .bind(filters.newer_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.older_than_unix)
    .bind(filters.from_pattern.as_deref())
    .bind(filters.from_pattern.as_deref())
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(&pattern)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| SearchError::Upstream(e.to_string()))?;

    let mut hits = Vec::with_capacity(rows.len());
    for row in rows {
        let account: String = row.get("account_id");
        let thread_id: String = row.get("thread_id");
        let key = format!("{account}:{thread_id}");
        if !seen.insert(key) {
            continue;
        }
        hits.push(row_to_hit(
            &row,
            MatchedVia {
                full_text: false,
                fuzzy: true,
                semantic: false,
            },
            score_for_text(raw_query, &row, false),
            raw_query,
            "fallback fuzzy match",
        ));
    }
    Ok(hits)
}

fn row_to_hit(
    row: &sqlx::sqlite::SqliteRow,
    matched_via: MatchedVia,
    score: f32,
    raw_query: &str,
    source: &str,
) -> SearchHit {
    let thread_id: String = row.get("thread_id");
    let subject: String = row.get("subject");
    let body_preview: String = row.get("body_preview");
    let from_address: String = row.get("from_address");
    let from_domain: String = row.get("from_domain");
    let folder: String = row.get("folder");
    let unread: i64 = row.get("unread");
    let has_attachments: i64 = row.get("has_attachments");
    let is_bulk: i64 = row.get("is_bulk");
    let latest_at: i64 = row.get("latest_at");
    let days_ago = ((now_unix() - latest_at).max(0) / 86_400) as u32;
    let subject_summary = if subject.trim().is_empty() {
        truncate_summary(&body_preview)
    } else {
        subject.clone()
    };
    let counterparty_label = label_from_email(&from_address);
    let from_domain = if from_domain.trim().is_empty() {
        domain_from_email(&from_address)
    } else {
        from_domain
    };

    SearchHit {
        thread_id,
        subject_summary: subject_summary.clone(),
        from_domain,
        counterparty_label: counterparty_label.clone(),
        days_ago,
        score,
        matched_via,
        why: Some(match_reason(raw_query, row, source)),
        citation: Some(format!(
            "{}: {}",
            counterparty_label.unwrap_or_else(|| from_address.clone()),
            subject_summary
        )),
        labels: result_labels(&folder, unread, has_attachments, is_bulk),
    }
}

fn match_reason(row_query: &str, row: &sqlx::sqlite::SqliteRow, source: &str) -> String {
    let q = row_query.to_ascii_lowercase();
    let subject: String = row.get("subject");
    let body: String = row.get("body_preview");
    let from: String = row.get("from_address");
    let domain: String = row.get("from_domain");
    let subject_l = subject.to_ascii_lowercase();
    let body_l = body.to_ascii_lowercase();
    let from_l = from.to_ascii_lowercase();
    let domain_l = domain.to_ascii_lowercase();
    let mut parts = vec![source.to_owned()];
    if !q.is_empty() {
        if subject_l.contains(&q) {
            parts.push("subject matched".to_owned());
        }
        if body_l.contains(&q) {
            parts.push("preview matched".to_owned());
        }
        if from_l.contains(&q) || domain_l.contains(&q) {
            parts.push("sender matched".to_owned());
        }
    }
    parts.join("; ")
}

fn result_labels(folder: &str, unread: i64, has_attachments: i64, is_bulk: i64) -> Vec<String> {
    let mut labels = Vec::new();
    if unread == 1 {
        labels.push("unread".to_owned());
    }
    if folder.eq_ignore_ascii_case("inbox") {
        labels.push("inbox".to_owned());
    } else if !folder.trim().is_empty() {
        labels.push(folder.to_owned());
    }
    if has_attachments == 1 {
        labels.push("attachment".to_owned());
    }
    if is_bulk == 1 {
        labels.push("bulk".to_owned());
    }
    labels
}

fn score_for_text(raw_query: &str, row: &sqlx::sqlite::SqliteRow, exact_backend: bool) -> f32 {
    let q = raw_query.to_ascii_lowercase();
    let terms = q
        .split_whitespace()
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    let subject: String = row.get("subject");
    let body: String = row.get("body_preview");
    let from: String = row.get("from_address");
    let domain: String = row.get("from_domain");
    let subject_l = subject.to_ascii_lowercase();
    let body_l = body.to_ascii_lowercase();
    let from_l = from.to_ascii_lowercase();
    let domain_l = domain.to_ascii_lowercase();

    let contains_all = |hay: &str| terms.iter().all(|term| hay.contains(term));
    let relevance = if subject_l.contains(&q) {
        1.0
    } else if contains_all(&subject_l) {
        0.9
    } else if from_l.contains(&q) || domain_l.contains(&q) {
        0.82
    } else if contains_all(&body_l) {
        0.68
    } else if exact_backend {
        0.55
    } else {
        0.45
    };

    if exact_backend {
        fuse_scores(Some(relevance), None, None)
    } else {
        fuse_scores(None, Some(relevance), None)
    }
}

fn sanitize_fts_query(raw: &str) -> String {
    raw.split_whitespace()
        .map(str::trim)
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn escape_like(raw: &str) -> String {
    raw.replace('\\', r"\\")
        .replace('%', r"\%")
        .replace('_', r"\_")
}

fn truncate_summary(raw: &str) -> String {
    const MAX: usize = 120;
    let s = raw.trim();
    if s.chars().count() <= MAX {
        return s.to_owned();
    }
    s.chars().take(MAX - 1).collect::<String>() + "..."
}

fn domain_from_email(email: &str) -> String {
    email
        .rsplit_once('@')
        .map(|(_, domain)| domain.trim().to_ascii_lowercase())
        .unwrap_or_default()
}

fn label_from_email(email: &str) -> Option<String> {
    let local = email.split('@').next()?.trim();
    if local.is_empty() {
        return None;
    }
    Some(
        local
            .split(['.', '_', '-'])
            .filter(|part| !part.is_empty())
            .map(|part| {
                let mut chars = part.chars();
                match chars.next() {
                    Some(first) => {
                        first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
                    }
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn decode_f32_blob(blob: &[u8], dim: usize) -> Option<Vec<f32>> {
    if blob.len() != dim.checked_mul(4)? {
        return None;
    }
    let mut out = Vec::with_capacity(dim);
    for chunk in blob.chunks_exact(4) {
        out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Some(out)
}

fn encode_f32_blob(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut an = 0.0_f32;
    let mut bn = 0.0_f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        an += x * x;
        bn += y * y;
    }
    if an == 0.0 || bn == 0.0 {
        0.0
    } else {
        dot / (an.sqrt() * bn.sqrt())
    }
}

/// `POST /v1/search/index`
///
/// FTS is maintained by SQLite triggers. This endpoint builds the optional
/// semantic-document sidecar. Without a configured embedder it returns an
/// explicit unavailable response instead of generating fake semantic matches.
pub async fn handle_index(
    State(state): State<SearchState>,
    Json(req): Json<SearchIndexRequest>,
) -> Result<Json<SearchIndexResponse>, SearchError> {
    let response = index_semantic_for_user(
        state.store.as_ref().ok_or(SearchError::NoStore)?,
        req.user_id.trim(),
        req.account_id.as_deref(),
        req.limit,
        req.allow_local_embeddings,
    )
    .await?;
    Ok(Json(response))
}

pub async fn index_semantic_for_user(
    store: &Store,
    user_id: &str,
    account_id: Option<&str>,
    limit: u32,
    allow_local_embeddings: bool,
) -> Result<SearchIndexResponse, SearchError> {
    let tenant = store.tenant(user_id).await?;
    let limit = i64::from(limit.clamp(1, 5_000));
    let rows = sqlx::query(
        r"SELECT id, account_id, thread_id, subject, body_preview, from_address, updated_at_unix
          FROM message_envelope
          WHERE (? IS NULL OR account_id = ?)
          ORDER BY updated_at_unix DESC, server_seq DESC
          LIMIT ?",
    )
    .bind(account_id)
    .bind(account_id)
    .bind(limit)
    .fetch_all(&tenant.pool)
    .await
    .map_err(|e| SearchError::Upstream(e.to_string()))?;

    let now = now_unix();
    let mut indexed = 0usize;
    let embedder = OpenAiEmbeddingProvider::from_env();
    let use_local = embedder.is_none() && allow_local_embeddings;
    if embedder.is_none() && !use_local {
        return Ok(SearchIndexResponse {
            indexed: 0,
            semantic_available: false,
            provider: "none".into(),
            model: "not-configured".into(),
        });
    }
    let mut provider = embedder
        .as_ref()
        .map(|e| e.provider_name().to_owned())
        .unwrap_or_else(|| "local".to_owned());
    let mut model = embedder
        .as_ref()
        .map(|e| e.model_name().to_owned())
        .unwrap_or_else(|| "local-term-vector-v1".to_owned());
    for row in rows {
        let id: String = row.get("id");
        let account_id: String = row.get("account_id");
        let thread_id: String = row.get("thread_id");
        let subject: String = row.get("subject");
        let body: String = row.get("body_preview");
        let from: String = row.get("from_address");
        let doc_id = format!("message:{id}");
        let title = if subject.trim().is_empty() {
            truncate_summary(&body)
        } else {
            subject.clone()
        };
        let semantic_text = format!("{subject}\n{from}\n{body}");
        let vec = if let Some(embedder) = &embedder {
            let output = embedder
                .embed(&semantic_text)
                .await
                .map_err(|e| SearchError::Upstream(e.to_string()))?;
            provider = output.provider;
            model = output.model;
            output.values
        } else {
            deterministic_local_embedding(&semantic_text, 128)
        };
        sqlx::query(
            r"INSERT INTO semantic_document
                (id, source_kind, source_id, account_id, thread_id, title, body,
                 citations_json, updated_at_unix)
              VALUES (?, 'message', ?, ?, ?, ?, ?, ?, ?)
              ON CONFLICT(source_kind, source_id) DO UPDATE SET
                 account_id = excluded.account_id,
                 thread_id = excluded.thread_id,
                 title = excluded.title,
                 body = excluded.body,
                 citations_json = excluded.citations_json,
                 updated_at_unix = excluded.updated_at_unix",
        )
        .bind(&doc_id)
        .bind(&id)
        .bind(&account_id)
        .bind(&thread_id)
        .bind(&title)
        .bind(&body)
        .bind(serde_json::json!([id]).to_string())
        .bind(now)
        .execute(&tenant.pool)
        .await
        .map_err(|e| SearchError::Upstream(e.to_string()))?;
        sqlx::query(
            r"INSERT INTO semantic_embedding
                (document_id, provider, model, dim, vector_blob, normalized, updated_at_unix)
              VALUES (?, ?, ?, ?, ?, 1, ?)
              ON CONFLICT(document_id) DO UPDATE SET
                 provider = excluded.provider,
                 model = excluded.model,
                 dim = excluded.dim,
                 vector_blob = excluded.vector_blob,
                 normalized = 1,
                 updated_at_unix = excluded.updated_at_unix",
        )
        .bind(&doc_id)
        .bind(&provider)
        .bind(&model)
        .bind(vec.len() as i64)
        .bind(encode_f32_blob(&vec))
        .bind(now)
        .execute(&tenant.pool)
        .await
        .map_err(|e| SearchError::Upstream(e.to_string()))?;
        indexed += 1;
    }
    Ok(SearchIndexResponse {
        indexed,
        semantic_available: indexed > 0,
        provider,
        model,
    })
}

impl axum::extract::FromRef<crate::app::AppState> for SearchState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        Self {
            store: s.mail_sync.store.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use mezaam_mailmap::AccountId;
    use mezaam_store::StoreConfig;
    use uuid::Uuid;

    async fn test_store() -> Store {
        let data_dir = std::env::temp_dir().join(format!("mezaam-search-{}", Uuid::new_v4()));
        Store::open(StoreConfig {
            data_dir,
            tenant_cache_cap: 8,
            pool_max_conns: 1,
        })
        .await
        .expect("open store")
    }

    async fn seed_message(
        store: &Store,
        user: &str,
        account: AccountId,
        id: &str,
        thread_id: &str,
        subject: &str,
        body_preview: &str,
        from_address: &str,
        sent_at: i64,
    ) {
        let tenant = store.tenant(user).await.expect("tenant");
        let from_domain = from_address
            .rsplit_once('@')
            .map(|(_, domain)| domain)
            .unwrap_or_default();
        sqlx::query(
            r"INSERT INTO message_envelope
                (id, account_id, thread_id, message_uid, subject, body_preview,
                 from_address, from_domain, sent_at_unix, received_at_unix,
                 server_seq, updated_at_unix)
              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(account.to_string())
        .bind(thread_id)
        .bind(format!("uid-{id}"))
        .bind(subject)
        .bind(body_preview)
        .bind(from_address)
        .bind(from_domain)
        .bind(sent_at)
        .bind(sent_at)
        .bind(sent_at)
        .bind(sent_at)
        .execute(&tenant.pool)
        .await
        .expect("insert message");
    }

    async fn seed_attachment(
        store: &Store,
        user: &str,
        message_id: &str,
        filename: &str,
        keywords: &str,
    ) {
        let tenant = store.tenant(user).await.expect("tenant");
        sqlx::query(
            r"INSERT INTO attachment_meta
                (id, message_id, filename, content_type, filetype, size_bytes,
                 sha256, keywords, created_at_unix)
              VALUES (?, ?, ?, 'application/octet-stream', '', 42, ?, ?, ?)",
        )
        .bind(format!("att-{message_id}"))
        .bind(message_id)
        .bind(filename)
        .bind(format!("sha-{message_id}"))
        .bind(keywords)
        .bind(now_unix())
        .execute(&tenant.pool)
        .await
        .expect("insert attachment");
    }

    #[tokio::test]
    async fn search_returns_thread_hits_from_sqlite_fts() {
        let store = test_store().await;
        let user = format!("user-{}", Uuid::new_v4());
        let account = AccountId::new();
        seed_message(
            &store,
            &user,
            account,
            "m1",
            "thread-acme",
            "Acme renewal proposal",
            "Need approval before Friday.",
            "sarah@acme.com",
            now_unix(),
        )
        .await;

        let response = handle_search(
            State(SearchState { store: Some(store) }),
            Json(GatewaySearchQuery::new(user, "acme renewal")),
        )
        .await
        .expect("search ok")
        .0;

        assert_eq!(response.hits.len(), 1);
        assert_eq!(response.hits[0].thread_id, "thread-acme");
        assert!(response.hits[0].matched_via.full_text);
        assert_eq!(response.hits[0].from_domain, "acme.com");
        assert!(response.hits[0]
            .citation
            .as_deref()
            .unwrap_or_default()
            .contains("Acme renewal proposal"));
        assert!(response.hits[0]
            .why
            .as_deref()
            .unwrap_or_default()
            .contains("keyword"));
    }

    #[tokio::test]
    async fn search_respects_account_filter() {
        let store = test_store().await;
        let user = format!("user-{}", Uuid::new_v4());
        let account_a = AccountId::new();
        let account_b = AccountId::new();
        seed_message(
            &store,
            &user,
            account_a,
            "m1",
            "thread-a",
            "Roadmap review",
            "Acme context",
            "a@example.com",
            now_unix(),
        )
        .await;
        seed_message(
            &store,
            &user,
            account_b,
            "m2",
            "thread-b",
            "Roadmap review",
            "Different mailbox",
            "b@example.com",
            now_unix(),
        )
        .await;

        let mut query = GatewaySearchQuery::new(user, "roadmap");
        query.account_id = Some(account_b.to_string());
        let response = handle_search(State(SearchState { store: Some(store) }), Json(query))
            .await
            .expect("search ok")
            .0;

        assert_eq!(response.hits.len(), 1);
        assert_eq!(response.hits[0].thread_id, "thread-b");
    }

    #[tokio::test]
    async fn search_filters_and_attachment_hits_are_cited() {
        let store = test_store().await;
        let user = format!("user-{}", Uuid::new_v4());
        let account = AccountId::new();
        let tenant = store.tenant(&user).await.expect("tenant");
        seed_message(
            &store,
            &user,
            account,
            "m1",
            "thread-budget",
            "Quarterly plan",
            "See the attached model.",
            "finance@acme.com",
            now_unix(),
        )
        .await;
        sqlx::query(
            "UPDATE message_envelope SET unread = 1, has_attachments = 1, folder = 'inbox' WHERE id = 'm1'",
        )
        .execute(&tenant.pool)
        .await
        .expect("flag message");
        seed_attachment(&store, &user, "m1", "budget.xlsx", "forecast runway").await;

        seed_message(
            &store,
            &user,
            account,
            "m2",
            "thread-old",
            "Forecast note",
            "No file here.",
            "archive@example.com",
            now_unix() - 90 * 86_400,
        )
        .await;

        let mut query = GatewaySearchQuery::new(user, "forecast");
        query.only_inbox = true;
        query.only_with_attachments = true;
        query.from_contains = Some("acme".to_owned());
        query.newer_than_unix = Some(now_unix() - 30 * 86_400);
        let response = handle_search(State(SearchState { store: Some(store) }), Json(query))
            .await
            .expect("search ok")
            .0;

        assert_eq!(response.hits.len(), 1);
        let hit = &response.hits[0];
        assert_eq!(hit.thread_id, "thread-budget");
        assert!(hit.labels.iter().any(|l| l == "attachment"));
        assert!(hit.labels.iter().any(|l| l == "inbox"));
        assert!(hit
            .why
            .as_deref()
            .unwrap_or_default()
            .contains("attachment"));
        assert!(hit
            .citation
            .as_deref()
            .unwrap_or_default()
            .contains("Quarterly plan"));
    }

    #[tokio::test]
    async fn semantic_search_is_disabled_until_indexed() {
        let store = test_store().await;
        let user = format!("user-{}", Uuid::new_v4());
        let account = AccountId::new();
        seed_message(
            &store,
            &user,
            account,
            "m1",
            "thread-semantic",
            "Investor update",
            "We discussed runway and hiring.",
            "founder@example.com",
            now_unix(),
        )
        .await;

        let mut query = GatewaySearchQuery::new(user, "runway hiring");
        query.mode = SearchMode::Semantic;
        let response = handle_search(State(SearchState { store: Some(store) }), Json(query))
            .await
            .expect("search ok")
            .0;
        assert!(response.hits.iter().all(|h| !h.matched_via.semantic));
    }

    #[tokio::test]
    async fn semantic_index_without_provider_is_honest() {
        let store = test_store().await;
        let user = format!("user-{}", Uuid::new_v4());
        let account = AccountId::new();
        seed_message(
            &store,
            &user,
            account,
            "m1",
            "thread-semantic",
            "Investor update",
            "We discussed runway and hiring.",
            "founder@example.com",
            now_unix(),
        )
        .await;

        let indexed = handle_index(
            State(SearchState { store: Some(store) }),
            Json(SearchIndexRequest {
                user_id: user,
                account_id: Some(account.to_string()),
                limit: 10,
                allow_local_embeddings: false,
            }),
        )
        .await
        .expect("index")
        .0;
        assert_eq!(indexed.indexed, 0);
        assert!(!indexed.semantic_available);
        assert_eq!(indexed.provider, "none");
    }

    #[tokio::test]
    async fn semantic_index_produces_semantic_hits() {
        let store = test_store().await;
        let user = format!("user-{}", Uuid::new_v4());
        let account = AccountId::new();
        seed_message(
            &store,
            &user,
            account,
            "m1",
            "thread-semantic",
            "Investor update",
            "We discussed runway hiring and the seed round.",
            "founder@example.com",
            now_unix(),
        )
        .await;

        let indexed = handle_index(
            State(SearchState {
                store: Some(store.clone()),
            }),
            Json(SearchIndexRequest {
                user_id: user.clone(),
                account_id: Some(account.to_string()),
                limit: 10,
                allow_local_embeddings: true,
            }),
        )
        .await
        .expect("index")
        .0;
        assert_eq!(indexed.indexed, 1);
        assert!(indexed.semantic_available);

        let mut query = GatewaySearchQuery::new(user, "runway seed");
        query.mode = SearchMode::Semantic;
        let response = handle_search(State(SearchState { store: Some(store) }), Json(query))
            .await
            .expect("search ok")
            .0;
        assert_eq!(response.hits.len(), 1);
        assert!(response.hits[0].matched_via.semantic);
    }

    #[tokio::test]
    async fn empty_search_query_is_rejected() {
        let err = handle_search(
            State(SearchState { store: None }),
            Json(GatewaySearchQuery::new("user-empty", "  ")),
        )
        .await
        .expect_err("empty query");
        assert!(matches!(err, SearchError::EmptyQuery));
    }
}
