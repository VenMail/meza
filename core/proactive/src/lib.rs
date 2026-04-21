//! `mezaam-proactive` — hourly "think for the user" engine.
//!
//! Consumes a [`MailMemoryMap`] rendered by `mezaam-mailmap`, sends it to an
//! LLM with a structured reasoning prompt, and produces typed
//! [`ProactiveSuggestion`]s that the mobile app can act on with a single tap.
//!
//! ## Call sites
//!
//! * `POST /v1/proactive/tick` — called once per user/account per hour by the
//!   `workers/proactive` Go worker. The gateway calls `engine::tick()` and
//!   upserts suggestions to Postgres.
//! * `GET /v1/proactive/suggestions` — polled by the Flutter app to display
//!   the suggestion card.
//! * `POST /v1/proactive/suggestions/{id}/act` — user tapped the CTA; the
//!   gateway creates a draft and marks the suggestion as `Drafting`.
//! * `POST /v1/proactive/suggestions/{id}/dismiss` — user dismissed.

pub mod engine;
pub mod types;

pub use engine::{tick, EngineError, ProactiveLlm};
pub use types::{
    ProactiveSuggestion, SuggestionId, SuggestionKind, SuggestionStatus,
};
