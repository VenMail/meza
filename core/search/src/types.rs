//! Search query and result types.
//!
//! The search crate is intentionally transport-free. It owns the query model,
//! result model, scoring weights, and the raw SQL strings. The gateway crate
//! owns the DB pool and binds parameters.

use serde::{Deserialize, Serialize};

use mezaam_mailmap::AccountId;
use mezaam_proto::UserId;

/// How the search engine should look for matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    /// Only full-text (tsvector GIN). Best precision, intolerant of typos.
    FullText,
    /// Only trigram similarity (pg_trgm). Tolerates typos and partial matches.
    Fuzzy,
    /// Only vector cosine similarity (pgvector). Meaning-aware, language-flexible.
    Semantic,
    /// All three backends, fused by weighted score. Best overall recall.
    /// Default mode for the `/v1/search` endpoint.
    #[default]
    Hybrid,
}

/// Inbound search request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchQuery {
    pub user_id: UserId,
    /// Scope to one account. If None, search across all accounts for the user.
    pub account_id: Option<AccountId>,
    /// Free-form query text (already validated by gateway — max 200 chars).
    pub text: String,
    pub mode: SearchMode,
    /// Max hits to return (clamped to 20 by the gateway).
    pub limit: u32,
}

impl SearchQuery {
    pub fn new(user_id: UserId, text: impl Into<String>) -> Self {
        Self {
            user_id,
            account_id: None,
            text: text.into(),
            mode: SearchMode::Hybrid,
            limit: 10,
        }
    }
}

/// Which backends contributed to this hit's score.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MatchedVia {
    pub full_text: bool,
    pub fuzzy: bool,
    pub semantic: bool,
}

impl MatchedVia {
    pub fn label(&self) -> &'static str {
        match (self.full_text, self.fuzzy, self.semantic) {
            (true, true, true) => "hybrid",
            (true, false, false) => "fts",
            (false, true, false) => "fuzzy",
            (false, false, true) => "semantic",
            (true, true, false) => "fts+fuzzy",
            (true, false, true) => "fts+semantic",
            (false, true, true) => "fuzzy+semantic",
            _ => "unknown",
        }
    }
}

/// One search result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub thread_id: String,
    pub subject_summary: String,
    pub from_domain: String,
    pub counterparty_label: Option<String>,
    /// Days since latest message in thread.
    pub days_ago: u32,
    /// Fused relevance score in [0.0, 1.0].
    pub score: f32,
    pub matched_via: MatchedVia,
    /// Human-readable reason the hit matched. Must be backed by indexed mail
    /// metadata, never model inference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Short source citation suitable for client display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citation: Option<String>,
    /// Useful result labels such as unread, inbox, attachment, or bulk.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

/// Container for the full search response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub hits: Vec<SearchHit>,
    /// Duration in milliseconds (set by gateway after query executes).
    pub elapsed_ms: u64,
    pub mode_used: SearchMode,
}
