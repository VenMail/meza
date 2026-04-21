//! Shared types for Mezaam's realtime core.
//!
//! These types flow between gateway, router, cache, memory, companion, and
//! (later) outreach. Serde-serializable so they can also travel over the
//! WSS/WebRTC wire or into OpenTelemetry span attributes.

pub mod consent;

pub use consent::{
    Channel, ConsentGrant, ConsentGrantId, DataType, IngestBatch, IngestBatchId, IngestStatus,
    PersonRef,
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A user identifier. Opaque on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserId(pub Uuid);

impl UserId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for UserId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for UserId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Classifier output for an incoming turn. Drives routing decisions.
///
/// See `docs/02-cache-architecture.md` (L0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    /// Wake word / attention grabber. No LLM needed.
    Wake,
    /// Direct command ("set a reminder", "forget that"). Handled deterministically.
    Command,
    /// Generic chit-chat. Eligible for L2 global cache.
    Smalltalk,
    /// Asks about the user's people/memories. User-scoped cache only.
    MemoryQuery,
    /// Emotional stakes detected. Never cached; may escalate to L6.
    Emotional,
    /// Outreach intent ("tell Kemi I miss her"). Goes through L4 templates + outreach gate.
    Outreach,
    /// Meta ("what can you do"). Eligible for L2.
    Meta,
    /// Asks about professional trajectory, career history, or career advice.
    /// Routed through the growth engine; user-scoped cache only (career data
    /// is never shared across users at L2).
    CareerQuery,
    /// Asks for a growth recommendation or daily action plan. Always L5/L6
    /// (requires fresh synthesis of career timeline + social + persona);
    /// never cached.
    GrowthQuery,
    /// Fallback.
    Unknown,
}

impl Intent {
    /// Whether a turn of this intent is eligible for cross-user L2 cache.
    #[must_use]
    pub const fn l2_eligible(self) -> bool {
        matches!(self, Self::Smalltalk | Self::Meta)
    }

    /// Whether a turn of this intent is cacheable at all.
    ///
    /// Emotional turns are never cached — see `docs/02-cache-architecture.md`.
    /// GrowthQuery is never cached because recommendations must be fresh.
    #[must_use]
    pub const fn cacheable(self) -> bool {
        !matches!(self, Self::Emotional | Self::Outreach | Self::GrowthQuery)
    }
}

/// Request to produce a response for a single conversational turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnRequest {
    pub user_id: UserId,
    /// Normalized user text (post-STT, post-normalization).
    pub text: String,
    /// Hash of the recent conversation context used for keying L1/L3.
    /// Empty string means "no prior context".
    pub context_window_hash: String,
    /// Monotonic per-user memory version for L3 validation.
    pub memory_version: u64,
}

/// Where in the cache ladder the response was produced.
///
/// Emitted as an OTel span attribute and surfaced in test assertions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerHit {
    /// Short-circuited by the intent classifier (wake/command).
    L0Direct,
    /// Exact-match KV hit.
    L1Exact,
    /// Global semantic cache.
    L2Global,
    /// User-scoped semantic cache.
    L3User,
    /// Template/slot-fill cache.
    L4Template,
    /// Fast LLM path.
    L5Fast,
    /// Deep LLM path.
    L6Deep,
}

impl LayerHit {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L0Direct => "L0",
            Self::L1Exact => "L1",
            Self::L2Global => "L2",
            Self::L3User => "L3",
            Self::L4Template => "L4",
            Self::L5Fast => "L5",
            Self::L6Deep => "L6",
        }
    }

    /// Whether this layer is a cache hit (vs an LLM call).
    #[must_use]
    pub const fn is_cache_hit(self) -> bool {
        matches!(
            self,
            Self::L0Direct | Self::L1Exact | Self::L2Global | Self::L3User | Self::L4Template
        )
    }
}

/// Outcome of a single turn through the router.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnResponse {
    pub text: String,
    pub layer_hit: LayerHit,
    /// Estimated USD cost for this turn (provider + cache + infra, rough).
    /// Zero for cache hits.
    pub cost_usd: f64,
    /// Tokens in / out when an LLM path was used (None for cache hits).
    pub tokens: Option<TokenCounts>,
    /// Which provider served this turn (None for cache hits).
    pub provider: Option<String>,
    /// The user's current memory version at the moment this response
    /// was produced. Clients re-use this as the `memory_version` on
    /// subsequent [`TurnRequest`]s; the L3 cache rejects reads whose
    /// version is below the user's current value, making this the
    /// invalidation side-channel described in
    /// [`docs/02-cache-architecture.md`](../../docs/02-cache-architecture.md).
    ///
    /// `None` means "unknown" — for example, a turn that short-circuited
    /// before touching memory (L0 wake, L4 template) may not have a
    /// fresh version stamp. Callers treat `None` as "keep whatever you
    /// had before".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_version: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TokenCounts {
    pub input: u32,
    pub output: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_hit_is_cache_hit() {
        assert!(LayerHit::L1Exact.is_cache_hit());
        assert!(LayerHit::L4Template.is_cache_hit());
        assert!(!LayerHit::L5Fast.is_cache_hit());
        assert!(!LayerHit::L6Deep.is_cache_hit());
    }

    #[test]
    fn intent_cacheability() {
        assert!(Intent::Smalltalk.l2_eligible());
        assert!(!Intent::MemoryQuery.l2_eligible());
        assert!(!Intent::Emotional.cacheable());
        assert!(!Intent::Outreach.cacheable());
    }
}
