//! `mezaam-growth` — autonomous career-growth engine.
//!
//! ## Architecture
//!
//! ```text
//!  Venmail worker                Email signals
//!       │                             │
//!       ▼                             ▼
//!  extractor::extract_batch    social::detect
//!       │                             │
//!       └──────────┬──────────────────┘
//!                  ▼
//!            persona::classify
//!                  │
//!                  ▼
//!            engine::recommend  ←── GrowthLlm (router L5/L6)
//!                  │
//!                  ▼
//!         GrowthRecommendation  →  /v1/growth/recommend
//! ```
//!
//! ## Caching policy
//!
//! Career events and social presence are persisted in Postgres
//! (`career_event`, `social_presence`, `persona_profile` tables — see
//! `infra/migrations/0007_growth_persona.sql`). The recommendation itself
//! is generated fresh on each request but cached at the gateway for 24 h
//! per user (not at L2 — recommendations are never cross-user).
//!
//! ## Privacy
//!
//! * The extractor only receives already-redacted thread bodies.
//! * The persona lookup uses the user's chosen public display name, not a
//!   legal name, and runs only under an explicit opt-in consent grant.
//! * Social detection never contacts social platforms; it reads only
//!   notification emails already present in the inbox.

pub mod engine;
pub mod extractor;
pub mod persona;
pub mod social;
pub mod types;

pub use engine::{recommend, EngineError, GrowthLlm};
pub use extractor::{extract_batch, ExtractorError, LlmExtractor, RedactedThread};
pub use persona::{
    classify as classify_persona, upgrade_with_social_signals, PersonaError, WikipediaClient,
};
pub use social::{detect as detect_social, EmailSignal};
pub use types::{
    CareerEvent, CareerEventId, CareerEventKind, GrowthAction, GrowthDimension,
    GrowthRecommendation, PersonaProfile, PersonaTier, SocialPlatform, SocialPlatformKind,
    SocialPresence,
};
