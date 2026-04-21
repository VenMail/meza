//! Mezaam router — the cache-first turn dispatcher.
//!
//! **Architectural invariant:** this crate is the only place in the
//! workspace permitted to import LLM SDKs or call provider endpoints. The
//! CI fitness function in `.github/workflows/budgets.yml` enforces this.
//!
//! The router walks the L0–L6 ladder defined in `docs/02-cache-architecture.md`
//! and returns the response produced by the first successful layer. It is
//! allocation-light on the hot path and every layer carries explicit
//! never-cache guards for emotional and outreach turns.

pub mod prefetch;
pub mod provider;
pub mod router;

pub use prefetch::{PrefetchCaps, PrefetchHypothesis, PrefetchScheduler, ScheduleOutcome};
pub use provider::{
    ChatMessage, GroqProvider, LlmProvider, MockProvider, ProviderError, ProviderResponse, Role,
};
pub use router::{Router, RouterConfig};
