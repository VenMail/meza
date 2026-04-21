//! Cache ladder for Mezaam's realtime core.
//!
//! Six layers (see `docs/02-cache-architecture.md`):
//! * **L0** intent classifier — short-circuits wake/command before any LLM.
//! * **L1** exact-match KV — keyed on normalized text + context window hash.
//! * **L2** global semantic cache — strictly allowlisted non-personal utterances.
//! * **L3** user-scoped semantic cache — validated against `memory_version`.
//! * **L4** template cache — deterministic, slot-filled from the memory graph.
//! * **L5/L6** — not in this crate; see `mezaam-router`.
//!
//! This crate intentionally has no LLM dependencies. The L5/L6 paths live in
//! `core/router/` per the architectural fitness function.

pub mod intent; // L0
pub mod l1_exact; // L1
pub mod l2_global; // L2
pub mod l3_user; // L3
pub mod templates; // L4

pub use intent::{IntentClassifier, RuleBasedClassifier};
pub use l1_exact::{InMemoryExactCache, L1ExactCache};
pub use l2_global::{InMemoryL2Cache, L2Entry, L2GlobalCache, L2WriteError, NoopL2};
pub use l3_user::{InMemoryL3Cache, L3Entry, L3UserCache, NoopL3};
pub use templates::{L4Templates, StaticTemplates, TemplateMatch};

use mezaam_proto::{LayerHit, TurnResponse};

/// A cache lookup result that carries enough context for the router to
/// short-circuit a turn.
#[derive(Debug, Clone)]
pub struct CacheHit {
    pub response: TurnResponse,
    pub layer: LayerHit,
}
