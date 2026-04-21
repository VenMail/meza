//! Pre-built SQL fragments for the three search backends.
//!
//! The gateway binds parameters and executes; this module owns the SQL so the
//! query logic stays testable in one place.
//!
//! ## Parameter binding conventions (sqlx positional `$N`)
//!
//! All queries share the same parameter list so callers can use a single bind
//! site regardless of mode:
//!
//! | Pos | Type       | Meaning                                   |
//! |-----|------------|-------------------------------------------|
//! | $1  | text       | Query text (plain, e.g. "Q2 proposal")    |
//! | $2  | uuid       | user_id filter                            |
//! | $3  | uuid / NULL| account_id filter (NULL = all accounts)   |
//! | $4  | vector     | Query embedding (NULL for non-semantic)   |
//! | $5  | int4       | LIMIT                                     |
//!
//! The gateway sets `$4` to NULL for FullText / Fuzzy queries and sets
//! `$1` to an empty string for Semantic-only queries.

/// Full-text search using tsvector GIN index.
///
/// `ts_rank` is pre-normalised to [0, 1] by Postgres (using the default 32-bit
/// weight option).
pub const SQL_FULL_TEXT: &str = "
SELECT
    si.thread_id,
    si.subject_summary,
    si.from_domain,
    si.counterparty_label,
    (extract(epoch from now())::bigint - si.latest_at_unix) / 86400 AS days_ago,
    ts_rank(si.subject_fts, plainto_tsquery('english', $1))          AS score,
    true  AS fts,
    false AS trgm,
    false AS semantic
FROM search_index si
WHERE si.user_id = $2
  AND ($3::uuid IS NULL OR si.account_id = $3)
  AND si.subject_fts @@ plainto_tsquery('english', $1)
ORDER BY score DESC
LIMIT $5
";

/// Trigram similarity search (tolerates typos and partial matches).
pub const SQL_FUZZY: &str = "
SELECT
    si.thread_id,
    si.subject_summary,
    si.from_domain,
    si.counterparty_label,
    (extract(epoch from now())::bigint - si.latest_at_unix) / 86400 AS days_ago,
    similarity(si.subject_summary, $1)                               AS score,
    false AS fts,
    true  AS trgm,
    false AS semantic
FROM search_index si
WHERE si.user_id = $2
  AND ($3::uuid IS NULL OR si.account_id = $3)
  AND similarity(si.subject_summary, $1) > 0.1
ORDER BY score DESC
LIMIT $5
";

/// Semantic (vector) search via pgvector cosine distance.
///
/// Returns cosine *distance* (not similarity) — the caller normalises via
/// `scorer::fuse(None, None, Some(distance))`.
pub const SQL_SEMANTIC: &str = "
SELECT
    si.thread_id,
    si.subject_summary,
    si.from_domain,
    si.counterparty_label,
    (extract(epoch from now())::bigint - si.latest_at_unix) / 86400 AS days_ago,
    (si.summary_embedding <=> $4::vector)                            AS score,
    false AS fts,
    false AS trgm,
    true  AS semantic
FROM search_index si
WHERE si.user_id = $2
  AND ($3::uuid IS NULL OR si.account_id = $3)
  AND si.summary_embedding IS NOT NULL
ORDER BY si.summary_embedding <=> $4::vector
LIMIT $5
";

/// Hybrid CTE: runs all three backends, merges on thread_id, re-ranks.
///
/// The fused score is computed in SQL using the same weights as `scorer::fuse`:
///   fts×0.5 + trgm×0.3 + vec_sim×0.2
/// where vec_sim = 1 - distance/2.
///
/// Threads that match only one backend still appear — the missing scores
/// contribute 0 to the sum (intentional: a strong single-backend match still
/// beats a weak multi-backend match).
pub const SQL_HYBRID: &str = "
WITH fts AS (
    SELECT
        thread_id,
        ts_rank(subject_fts, plainto_tsquery('english', $1)) AS fts_score
    FROM search_index
    WHERE user_id = $2
      AND ($3::uuid IS NULL OR account_id = $3)
      AND subject_fts @@ plainto_tsquery('english', $1)
),
trgm AS (
    SELECT
        thread_id,
        similarity(subject_summary, $1) AS trgm_score
    FROM search_index
    WHERE user_id = $2
      AND ($3::uuid IS NULL OR account_id = $3)
      AND similarity(subject_summary, $1) > 0.1
),
vec AS (
    SELECT
        thread_id,
        (summary_embedding <=> $4::vector) AS vec_dist
    FROM search_index
    WHERE user_id = $2
      AND ($3::uuid IS NULL OR account_id = $3)
      AND summary_embedding IS NOT NULL
    ORDER BY summary_embedding <=> $4::vector
    LIMIT 20
),
candidates AS (
    SELECT thread_id FROM fts
    UNION
    SELECT thread_id FROM trgm
    UNION
    SELECT thread_id FROM vec
)
SELECT
    si.thread_id,
    si.subject_summary,
    si.from_domain,
    si.counterparty_label,
    (extract(epoch from now())::bigint - si.latest_at_unix) / 86400 AS days_ago,
    -- Fused score: weights match scorer::fuse constants.
    (COALESCE(fts.fts_score,  0) * 0.5
   + COALESCE(trgm.trgm_score, 0) * 0.3
   + COALESCE((1.0 - vec.vec_dist / 2.0), 0) * 0.2)                AS score,
    (fts.thread_id  IS NOT NULL)                                     AS fts,
    (trgm.thread_id IS NOT NULL)                                     AS trgm,
    (vec.thread_id  IS NOT NULL)                                     AS semantic
FROM search_index si
JOIN candidates c ON c.thread_id = si.thread_id
LEFT JOIN fts  ON fts.thread_id  = si.thread_id
LEFT JOIN trgm ON trgm.thread_id = si.thread_id
LEFT JOIN vec  ON vec.thread_id  = si.thread_id
WHERE si.user_id = $2
  AND ($3::uuid IS NULL OR si.account_id = $3)
ORDER BY score DESC
LIMIT $5
";

/// Select the right SQL constant for the given search mode.
pub fn sql_for_mode(mode: crate::types::SearchMode) -> &'static str {
    match mode {
        crate::types::SearchMode::FullText => SQL_FULL_TEXT,
        crate::types::SearchMode::Fuzzy => SQL_FUZZY,
        crate::types::SearchMode::Semantic => SQL_SEMANTIC,
        crate::types::SearchMode::Hybrid => SQL_HYBRID,
    }
}
