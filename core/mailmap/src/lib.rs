//! `mezaam-mailmap` — compact per-account Mail Memory Map.
//!
//! The MMM is the AI's working memory of an inbox. It is a structured,
//! compressed snapshot of inbox state — pending replies, follow-ups, contact
//! health, career signals — rendered to ≤ 2 000 tokens so an LLM can reason
//! over the *entire* account in one shot.
//!
//! ## Lifecycle
//!
//! ```text
//! Venmail worker                  new-mail webhook
//!      │                               │
//!      ▼                               ▼
//!  builder::build()  ←──  BuildInput (threads + contacts + signals)
//!      │
//!      ▼
//!  MailMemoryMap  ──serialized as JSONB──▶  postgres: mail_memory_map
//!      │
//!      ▼
//!  renderer::render()  ──▶  ~2 000 token string
//!      │
//!      ▼
//!  proactive::engine  ──▶  ProactiveSuggestion[]
//! ```
//!
//! ## Privacy
//!
//! All text fields in the MMM have already passed PII redaction. The MMM
//! never stores raw email bodies, full email addresses, or legal names.

pub mod builder;
pub mod renderer;
pub mod soul;
pub mod soul_builder;
pub mod types;

pub use builder::{build, BuildInput, CareerSignalInput, ContactInput, ThreadInput};
pub use renderer::render;
pub use soul::{
    CommunicationStyle, CommunicationTheme, ContactDirection, IdentitySummary, RelationshipSummary,
    RelationshipType, ResponseSpeed, SoulProfile,
};
pub use soul_builder::{
    infer as infer_soul, ContactSignal, SoulBuilderError, SoulLlm, ThreadSignal,
};
pub use types::{
    AccountId, ContactState, FollowUpNeeded, InboxCareerSignal, InboxHealth, MailMemoryMap,
    PendingThread, Urgency,
};
