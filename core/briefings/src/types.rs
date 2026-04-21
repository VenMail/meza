//! Compact email representation passed into briefing functions.
//!
//! Intentionally small — we never pass full bodies to the LLM for
//! briefings; subject + short snippet + envelope is enough for the
//! newscaster-style summary and keeps prompts under the 128k-token
//! fast-path ceiling even with 40+ emails.

use serde::{Deserialize, Serialize};

/// A single inbox message reduced to the signals the LLM needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailLite {
    /// Provider message id (Gmail id, IMAP UID, etc). Opaque to the LLM.
    pub id: String,
    /// Thread id for dive-in intent.
    #[serde(default)]
    pub thread_id: String,
    /// Display name from the From header ("Alice Chen").
    pub from_display: String,
    /// Full RFC 822 address ("alice@corp.com").
    #[serde(default)]
    pub from_address: String,
    /// Subject line verbatim.
    pub subject: String,
    /// First ~300 chars of the body. Empty if metadata-only.
    #[serde(default)]
    pub snippet: String,
    /// Unix seconds. 0 if unknown.
    #[serde(default)]
    pub date_unix: i64,
    /// True if triage classified this as Newsletter / Promo / Noise.
    /// Used by personality to filter out noise.
    #[serde(default)]
    pub is_news_or_bulk: bool,
}

impl EmailLite {
    /// Truncate snippet to `n` chars so the LLM prompt stays small.
    pub fn truncate_snippet(&mut self, n: usize) {
        if self.snippet.len() > n {
            // Char-safe truncate.
            let mut end = n;
            while end > 0 && !self.snippet.is_char_boundary(end) {
                end -= 1;
            }
            self.snippet.truncate(end);
        }
    }
}
