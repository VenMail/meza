//! Briefings — personality profiling + 3-card newscaster flash briefings.
//!
//! The flow:
//!
//!   1. **Personality** — given ≥20 emails, filter out obvious news /
//!      newsletters / promo / noise via `mezaam_triage::classify`, keep
//!      the most-recent ~20 "important" threads plus the most-recent 40
//!      raw emails, send to an `LlmProvider` to produce a short
//!      markdown "personality.md" about the user.
//!
//!   2. **Flashcards** — given the personality markdown + the 20 most
//!      recent emails, ask the LLM to produce exactly three spoken
//!      briefings (news, relationships, career). Newscaster tone: meat
//!      first, no intros, no hedging.
//!
//!   3. **Ask-about-card** — the user can hold the mic on any card and
//!      ask a follow-up. We pass the card + the question + personality
//!      to the LLM and return a short spoken answer.
//!
//! The crate is pure: it owns prompts and JSON parsing, but not HTTP.
//! The gateway fetches email from Venmail/Gmail, adapts into
//! [`EmailLite`], and calls these entry points.

pub mod personality;
pub mod flashcards;
pub mod types;

pub use flashcards::{ask_about_card, generate_flashcards, BriefingCategory, BriefingCard, BriefingSet};
pub use personality::{build_personality, PersonalityDoc};
pub use types::EmailLite;

/// Errors returned by briefing functions. Never leaks raw LLM payloads.
#[derive(Debug, thiserror::Error)]
pub enum BriefingsError {
    #[error("LLM provider error: {0}")]
    Provider(String),
    #[error("LLM returned unparseable output: {0}")]
    Parse(String),
    #[error("not enough email signal (got {got}, need at least {need})")]
    InsufficientSignal { got: usize, need: usize },
}

impl From<mezaam_router::ProviderError> for BriefingsError {
    fn from(e: mezaam_router::ProviderError) -> Self {
        BriefingsError::Provider(e.to_string())
    }
}
