//! The L0→L6 router.
//!
//! See `docs/02-cache-architecture.md` for the full spec. In short:
//!
//! 1. **L0** — classify intent. Wake/command short-circuit directly.
//! 2. **L1** — exact-match cache.
//! 3. **L2** — global semantic cache (only if intent is L2-eligible AND
//!    cacheable).
//! 4. **L3** — user-scoped semantic cache (memory_version-validated).
//! 5. **L4** — template cache.
//! 6. **L5** — fast LLM (Groq/Cerebras) if cache miss and not a deep turn.
//! 7. **L6** — deep LLM, escalated from L5 only when the router decides.
//!
//! The router explicitly refuses to cache turns whose intent is
//! [`Intent::Emotional`] or [`Intent::Outreach`] — see the never-cache list
//! in `docs/02-cache-architecture.md`.

use std::sync::Arc;

use mezaam_cache::{
    l1_exact::l1_key, IntentClassifier, L1ExactCache, L2GlobalCache, L3UserCache, L4Templates,
};
use mezaam_proto::{Intent, LayerHit, TokenCounts, TurnRequest, TurnResponse};
use tracing::{debug, instrument};

use crate::provider::{ChatMessage, LlmProvider, ProviderError, Role};

/// Runtime configuration for the router.
#[derive(Debug, Clone, Copy)]
pub struct RouterConfig {
    /// Estimated USD cost per input token on the fast path (mirrors
    /// `tools/provider-pricing.toml`). Used to stamp [`TurnResponse::cost_usd`]
    /// so the cost harness can aggregate without out-of-band data.
    pub fast_input_usd_per_tok: f64,
    pub fast_output_usd_per_tok: f64,
    pub deep_input_usd_per_tok: f64,
    pub deep_output_usd_per_tok: f64,
}

impl Default for RouterConfig {
    fn default() -> Self {
        // Pulled from `tools/provider-pricing.toml` — Groq Llama-3.3 70B.
        // Divided by 1_000_000 because the TOML expresses $/M-tokens.
        Self {
            fast_input_usd_per_tok: 0.59 / 1_000_000.0,
            fast_output_usd_per_tok: 0.79 / 1_000_000.0,
            // Deep path reserved; wire real model when L6 lands.
            deep_input_usd_per_tok: 2.50 / 1_000_000.0,
            deep_output_usd_per_tok: 10.00 / 1_000_000.0,
        }
    }
}

/// The cache-first router. Clone-cheap; backed by `Arc`s.
#[derive(Clone)]
pub struct Router {
    intent: Arc<dyn IntentClassifier>,
    l1: Arc<dyn L1ExactCache>,
    l2: Arc<dyn L2GlobalCache>,
    l3: Arc<dyn L3UserCache>,
    l4: Arc<dyn L4Templates>,
    fast: Arc<dyn LlmProvider>,
    /// Optional deep provider. If `None`, L6 escalations fall back to fast.
    /// Wired by [`RouterBuilder::deep`]; used when the L6 path lands.
    #[allow(dead_code)]
    deep: Option<Arc<dyn LlmProvider>>,
    config: RouterConfig,
}

#[derive(Debug, thiserror::Error)]
pub enum RouterError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

impl Router {
    #[must_use]
    pub fn builder() -> RouterBuilder {
        RouterBuilder::default()
    }

    /// Process a single turn through the ladder.
    ///
    /// Returns the first successful layer's response. Writes successful L5
    /// responses back to L1 and L3 only when the intent is cacheable.
    #[instrument(skip(self, req), fields(user = %req.user_id, text_len = req.text.len()))]
    pub async fn turn(&self, req: &TurnRequest) -> Result<TurnResponse, RouterError> {
        let intent = self.intent.classify(&req.text);
        debug!(?intent, "L0 classified");

        // L0 — wake short-circuits through templates so the router still
        // surfaces a concrete response and costs $0.
        if intent == Intent::Wake {
            if let Some(m) = self.l4.lookup(intent, &req.text) {
                let mut r = m.response;
                r.layer_hit = LayerHit::L0Direct;
                return Ok(r);
            }
        }

        // Commands are handled deterministically via L4; we still tag them
        // L4Template so budget aggregators see the zero-cost hit.
        if intent == Intent::Command {
            if let Some(m) = self.l4.lookup(intent, &req.text) {
                return Ok(m.response);
            }
        }

        // L1 — exact match, but never for non-cacheable intents.
        if intent.cacheable() {
            let key = l1_key(req);
            if let Some(r) = self.l1.get(&key).await {
                return Ok(as_cache_hit(r, LayerHit::L1Exact));
            }

            // L2 — global, allowlist-gated. Only if this intent is L2-eligible.
            if intent.l2_eligible() {
                if let Some(r) = self.l2.lookup(&req.text).await {
                    return Ok(as_cache_hit(r, LayerHit::L2Global));
                }
            }

            // L3 — user-scoped. memory_version is validated inside the impl.
            if let Some(r) = self
                .l3
                .lookup(req.user_id, &req.text, req.memory_version)
                .await
            {
                return Ok(as_cache_hit(r, LayerHit::L3User));
            }
        }

        // L4 — template (meta and other deterministic cases).
        if let Some(m) = self.l4.lookup(intent, &req.text) {
            return Ok(m.response);
        }

        // L5 — fast LLM. Never short-circuited by the ladder; this is the
        // default miss path.
        let messages = compose_prompt(&req.text);
        let resp = self.fast.complete(&messages).await?;
        let cost = self.config.fast_input_usd_per_tok * f64::from(resp.tokens.input)
            + self.config.fast_output_usd_per_tok * f64::from(resp.tokens.output);
        let turn = TurnResponse {
            text: resp.text,
            layer_hit: LayerHit::L5Fast,
            cost_usd: cost,
            tokens: Some(TokenCounts {
                input: resp.tokens.input,
                output: resp.tokens.output,
            }),
            provider: Some(resp.provider),
            // Router doesn't know the memory version — the Companion
            // stamps it after memory retrieval. Leaving None here keeps
            // the router memory-agnostic.
            memory_version: None,
        };

        // Write back on cacheable intents.
        //
        //   * L1: always — exact-text repeat is the most valuable hit.
        //   * L3: user-scoped; memory_version tagged from the request so
        //     subsequent forget/capture bumps invalidate automatically.
        //   * L2: NEVER from a live turn (docs/02-cache-architecture.md).
        //     The curator's offline pipeline is the only L2 write path.
        if intent.cacheable() {
            let key = l1_key(req);
            self.l1.put(key, turn.clone()).await;
            self.l3
                .put(req.user_id, &req.text, turn.clone(), req.memory_version)
                .await;
        }

        Ok(turn)
    }
}

/// Normalize a cached response for return to the caller.
///
/// Cache hits must report zero cost, no tokens, and no provider — the
/// original values in the cache entry are artifacts of the write-back path.
/// This keeps the cost harness honest and makes OTel attribution clean.
fn as_cache_hit(mut r: TurnResponse, layer: LayerHit) -> TurnResponse {
    r.layer_hit = layer;
    r.cost_usd = 0.0;
    r.tokens = None;
    r.provider = None;
    r
}

fn compose_prompt(user_text: &str) -> Vec<ChatMessage> {
    vec![
        ChatMessage {
            role: Role::System,
            content: "You are Meza, a warm, concise, voice-first companion. \
                      You never cite metrics, streaks, or guilt the user. \
                      You respect silence; you keep replies short unless asked."
                .into(),
        },
        ChatMessage {
            role: Role::User,
            content: user_text.to_string(),
        },
    ]
}

/// Builder for [`Router`]. Explicit so tests can swap any layer.
#[derive(Default)]
pub struct RouterBuilder {
    intent: Option<Arc<dyn IntentClassifier>>,
    l1: Option<Arc<dyn L1ExactCache>>,
    l2: Option<Arc<dyn L2GlobalCache>>,
    l3: Option<Arc<dyn L3UserCache>>,
    l4: Option<Arc<dyn L4Templates>>,
    fast: Option<Arc<dyn LlmProvider>>,
    deep: Option<Arc<dyn LlmProvider>>,
    config: Option<RouterConfig>,
}

impl RouterBuilder {
    #[must_use]
    pub fn intent(mut self, v: Arc<dyn IntentClassifier>) -> Self {
        self.intent = Some(v);
        self
    }
    #[must_use]
    pub fn l1(mut self, v: Arc<dyn L1ExactCache>) -> Self {
        self.l1 = Some(v);
        self
    }
    #[must_use]
    pub fn l2(mut self, v: Arc<dyn L2GlobalCache>) -> Self {
        self.l2 = Some(v);
        self
    }
    #[must_use]
    pub fn l3(mut self, v: Arc<dyn L3UserCache>) -> Self {
        self.l3 = Some(v);
        self
    }
    #[must_use]
    pub fn l4(mut self, v: Arc<dyn L4Templates>) -> Self {
        self.l4 = Some(v);
        self
    }
    #[must_use]
    pub fn fast(mut self, v: Arc<dyn LlmProvider>) -> Self {
        self.fast = Some(v);
        self
    }
    #[must_use]
    pub fn deep(mut self, v: Arc<dyn LlmProvider>) -> Self {
        self.deep = Some(v);
        self
    }
    #[must_use]
    pub fn config(mut self, v: RouterConfig) -> Self {
        self.config = Some(v);
        self
    }

    /// # Panics
    /// Panics if any required layer is missing. Callers should always set
    /// every layer — the router is intentionally strict about its inputs.
    #[must_use]
    pub fn build(self) -> Router {
        Router {
            intent: self.intent.expect("intent classifier required"),
            l1: self.l1.expect("L1 cache required"),
            l2: self.l2.expect("L2 cache required"),
            l3: self.l3.expect("L3 cache required"),
            l4: self.l4.expect("L4 templates required"),
            fast: self.fast.expect("fast provider required"),
            deep: self.deep,
            config: self.config.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_cache::{InMemoryExactCache, NoopL2, NoopL3, RuleBasedClassifier, StaticTemplates};
    use mezaam_proto::UserId;

    use crate::provider::MockProvider;

    fn test_router(canned: &'static str) -> Router {
        Router::builder()
            .intent(Arc::new(RuleBasedClassifier))
            .l1(Arc::new(InMemoryExactCache::new()))
            .l2(Arc::new(NoopL2))
            .l3(Arc::new(NoopL3))
            .l4(Arc::new(StaticTemplates))
            .fast(Arc::new(MockProvider::new("mock-fast").with_canned(canned)))
            .build()
    }

    fn req(text: &str) -> TurnRequest {
        TurnRequest {
            user_id: UserId::new(),
            text: text.into(),
            context_window_hash: String::new(),
            memory_version: 0,
        }
    }

    #[tokio::test]
    async fn wake_word_hits_l0_zero_cost() {
        let r = test_router("irrelevant");
        let out = r.turn(&req("hey meza")).await.unwrap();
        assert_eq!(out.layer_hit, LayerHit::L0Direct);
        assert!(out.cost_usd.abs() < f64::EPSILON);
        assert!(out.tokens.is_none(), "cache hit must not carry tokens");
    }

    #[tokio::test]
    async fn forget_command_hits_l4_zero_cost() {
        let r = test_router("irrelevant");
        let out = r
            .turn(&req("Meza, forget the last 5 minutes"))
            .await
            .unwrap();
        assert_eq!(out.layer_hit, LayerHit::L4Template);
        assert!(out.cost_usd.abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn meta_hits_l4() {
        let r = test_router("irrelevant");
        let out = r.turn(&req("what can you do")).await.unwrap();
        assert_eq!(out.layer_hit, LayerHit::L4Template);
        assert!(out.cost_usd.abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn miss_falls_through_to_l5_fast() {
        let r = test_router("hello from L5");
        let out = r
            .turn(&req("novel conversational utterance abc123"))
            .await
            .unwrap();
        assert_eq!(out.layer_hit, LayerHit::L5Fast);
        assert!(out.cost_usd > 0.0);
        assert_eq!(out.provider.as_deref(), Some("mock-fast"));
    }

    #[tokio::test]
    async fn l5_response_is_written_back_to_l1_for_cacheable_intents() {
        let r = test_router("hello from L5");
        let user = UserId::new();
        let req1 = TurnRequest {
            user_id: user,
            text: "a brand new phrase".into(),
            context_window_hash: String::new(),
            memory_version: 0,
        };
        let first = r.turn(&req1).await.unwrap();
        assert_eq!(first.layer_hit, LayerHit::L5Fast);
        let second = r.turn(&req1).await.unwrap();
        assert_eq!(second.layer_hit, LayerHit::L1Exact);
        assert!(second.cost_usd.abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn emotional_turn_is_never_cached() {
        let r = test_router("hello from L5");
        let user = UserId::new();
        let req1 = TurnRequest {
            user_id: user,
            text: "I miss my grandmother so much today".into(),
            context_window_hash: String::new(),
            memory_version: 0,
        };
        let first = r.turn(&req1).await.unwrap();
        assert_eq!(first.layer_hit, LayerHit::L5Fast);
        // A second identical turn MUST still hit L5, not L1 — emotional
        // turns are in the never-cache list (docs/02-cache-architecture.md).
        let second = r.turn(&req1).await.unwrap();
        assert_eq!(
            second.layer_hit,
            LayerHit::L5Fast,
            "emotional intent must not be cached"
        );
    }

    #[tokio::test]
    async fn outreach_turn_is_never_cached() {
        let r = test_router("drafted note");
        let user = UserId::new();
        let req1 = TurnRequest {
            user_id: user,
            text: "tell Kemi I miss her".into(),
            context_window_hash: String::new(),
            memory_version: 0,
        };
        let first = r.turn(&req1).await.unwrap();
        assert_eq!(first.layer_hit, LayerHit::L5Fast);
        let second = r.turn(&req1).await.unwrap();
        assert_eq!(
            second.layer_hit,
            LayerHit::L5Fast,
            "outreach intent must not be cached"
        );
    }
}
