//! `mezaam-search` — fast hybrid full-text + trigram + semantic search.
//!
//! ## Architecture
//!
//! This crate is transport-free. It owns:
//! - Query / result types ([`types`])
//! - Score fusion math ([`scorer`])
//! - Pre-built SQL for each backend ([`sql`])
//!
//! The gateway crate owns the DB pool, binds parameters, and calls the SQL
//! constants from [`sql`]. Results are mapped to [`SearchHit`] and scored
//! via [`scorer::fuse`].
//!
//! ## Search pipeline
//!
//! ```text
//! POST /v1/search  ──▶  SearchQuery
//!   │
//!   ├── mode = FullText  →  SQL_FULL_TEXT  (tsvector GIN,  ts_rank)
//!   ├── mode = Fuzzy     →  SQL_FUZZY      (pg_trgm,       similarity)
//!   ├── mode = Semantic  →  SQL_SEMANTIC   (pgvector HNSW, cosine distance)
//!   └── mode = Hybrid    →  SQL_HYBRID     (CTE, all three, fused score)
//!                                           ↓
//!                                    scorer::fuse(fts, trgm, vec)
//!                                           ↓
//!                                    Vec<SearchHit>  (sorted desc by score)
//! ```
//!
//! ## Index design (see migration 0009_soul_search.sql)
//!
//! | Index              | Type  | Column           | Purpose              |
//! |--------------------|-------|------------------|----------------------|
//! | `search_idx_fts`   | GIN   | subject_fts      | tsvector full-text   |
//! | `search_idx_trgm`  | GIN   | subject_summary  | pg_trgm similarity   |
//! | `search_idx_hnsw`  | HNSW  | summary_embedding| pgvector cosine      |
//!
//! ## Target latency
//!
//! < 100 ms p95 for queries over < 500 k indexed threads per user.
//! The HNSW index trades recall for sub-millisecond ANN lookups.

pub mod scorer;
pub mod sql;
pub mod types;

pub use scorer::fuse as fuse_scores;
pub use sql::sql_for_mode;
pub use types::{MatchedVia, SearchHit, SearchMode, SearchQuery, SearchResponse};
