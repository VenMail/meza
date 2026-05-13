//! Briefings — personality profiling + multi-pass intelligence pipeline.
//!
//! Production path: `pipeline::run` — full 7-pass pipeline with MIME body
//! extraction, PDF/DOCX/PPTX attachment reading, link fetching, relationship
//! mapping, recursive summarisation, and caveman-style card generation.
//!
//! Fallback path: `generate_flashcards` — single LLM call for pre-supplied
//! emails (testing, Venmail-sourced).

pub mod attachment_extract;
pub mod body_extract;
pub mod flashcards;
pub mod ics;
pub mod link_fetch;
pub mod passes;
pub mod personality;
pub mod pipeline;
pub mod redact;
pub mod types;

pub use flashcards::{
    ask_about_card, generate_flashcards, ActionPlan, ActionRisk, BriefingCard, BriefingCategory,
    BriefingSet, Confidence, FeedbackState, ProviderOpPlan, RecommendedAction,
    RecommendedActionKind, UndoPlan,
};
pub use personality::{build_personality, PersonalityDoc};
pub use types::{EmailEnvelope, EmailLite};

/// Errors returned by briefing functions.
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
