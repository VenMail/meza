//! Mezaam companion — the orchestrator that composes memory retrieval
//! with the cache-first router for a single user turn.
//!
//! **Scope:** M2 ships a thin composition layer and an
//! [`InMemoryCompanion`] reference impl backed by the in-memory store and
//! a real [`Router`]. This is the layer the gateway calls per turn.
//!
//! **M5 extensions:** [`checkin`] adaptive-check-in planner and
//! [`resurfacing`] memory picker. Both pure, both psychology-brief-compliant.
//!
//! **Architectural invariant:** this crate depends on [`mezaam_memory`] and
//! [`mezaam_router`] but adds no LLM SDK of its own. The router is still
//! the only crate allowed to talk to provider endpoints.
//!
//! **E2EE note:** retrieved [`MemorySnippet`]s are opaque ciphertext on
//! the server. The companion does NOT stitch them into the LLM prompt —
//! that would require decryption, which only the client can do. Instead
//! the companion returns snippets alongside the router response; the
//! client stitches locally if it needs to re-issue an augmented turn.
//! See `docs/13-m2-scope.md` §4.

pub mod checkin;
pub mod resurfacing;

pub use checkin::{plan as plan_checkin, CheckinOpener, CheckinPlan, CheckinSignals};
pub use resurfacing::{
    pick as pick_resurface, ResurfaceCandidate, ResurfaceMood, ResurfacePick, ResurfacingCaps,
    ResurfacingError, ResurfacingState,
};

use std::sync::Arc;

use mezaam_memory::{MemorySnippet, MemoryStore, RetrievalQuery};
use mezaam_proto::{TurnRequest, TurnResponse};
use mezaam_router::{Router, router::RouterError};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Per-turn retrieval budget. See `docs/13-m2-scope.md` — top-k ≤ 6 and
/// the client caps combined retrieved text at ≤1200 tokens before any
/// augmented request.
pub const RETRIEVAL_TOP_K: usize = 6;

/// A user turn plus the retrieval query that accompanies it.
///
/// The `retrieval` is optional — for wake/command/meta turns there is
/// nothing to retrieve and the companion skips the memory call entirely.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanionRequest {
    pub turn: TurnRequest,
    pub retrieval: Option<RetrievalQuery>,
}

/// Combined response: the router outcome and any retrieved snippets.
///
/// Snippets are returned even on cache hits so the client can update its
/// local index / decrypt for display. The gateway passes this back to
/// the client as-is; nothing here requires server-side decryption.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanionResponse {
    pub turn: TurnResponse,
    pub snippets: Vec<MemorySnippet>,
}

#[derive(Debug, thiserror::Error)]
pub enum CompanionError {
    #[error(transparent)]
    Router(#[from] RouterError),
    #[error(transparent)]
    Memory(#[from] mezaam_memory::MemoryError),
}

/// Composes memory retrieval with router dispatch. Clone-cheap.
#[derive(Clone)]
pub struct Companion {
    memory: Arc<dyn MemoryStore>,
    router: Router,
}

impl Companion {
    #[must_use]
    pub fn new(memory: Arc<dyn MemoryStore>, router: Router) -> Self {
        Self { memory, router }
    }

    /// Run a single turn. Retrieves first (best-effort; retrieval errors
    /// are surfaced but a real deployment may choose to degrade to an
    /// empty snippet list instead), then dispatches through the router,
    /// then stamps the user's current `memory_version` onto the response
    /// so the client can re-use it as the L3 invalidation side-channel
    /// on the next turn (docs/02-cache-architecture.md).
    #[instrument(skip(self, req), fields(user = %req.turn.user_id))]
    pub async fn turn(&self, req: &CompanionRequest) -> Result<CompanionResponse, CompanionError> {
        let snippets = if let Some(q) = &req.retrieval {
            // Clamp top-k to the retrieval budget. The store also clamps
            // to `RetrievalQuery::MAX_TOP_K` — this is the tighter budget.
            let q = RetrievalQuery {
                query_embedding: q.query_embedding.clone(),
                top_k: q.top_k.min(RETRIEVAL_TOP_K),
                labels: q.labels.clone(),
            };
            self.memory.retrieve(req.turn.user_id, &q).await?
        } else {
            vec![]
        };

        let mut turn = self.router.turn(&req.turn).await?;

        // Stamp current memory_version. Best-effort: if the store fails
        // here we still return the turn — the client keeps whatever
        // version it had, which is the conservative choice for the L3
        // cache (it will keep validating against the last known good
        // value and eventually re-sync on the next successful turn).
        if let Ok(v) = self.memory.memory_version(req.turn.user_id).await {
            turn.memory_version = Some(v);
        }

        Ok(CompanionResponse { turn, snippets })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_cache::{
        InMemoryExactCache, NoopL2, NoopL3, RuleBasedClassifier, StaticTemplates,
    };
    use mezaam_memory::{Embedding, InMemoryStore, MemoryNote};
    use mezaam_proto::{LayerHit, UserId};
    use mezaam_router::MockProvider;

    fn make_companion(canned: &'static str) -> (Companion, Arc<InMemoryStore>) {
        let memory = Arc::new(InMemoryStore::new());
        let router = Router::builder()
            .intent(Arc::new(RuleBasedClassifier))
            .l1(Arc::new(InMemoryExactCache::new()))
            .l2(Arc::new(NoopL2))
            .l3(Arc::new(NoopL3))
            .l4(Arc::new(StaticTemplates))
            .fast(Arc::new(MockProvider::new("mock-fast").with_canned(canned)))
            .build();
        (Companion::new(memory.clone(), router), memory)
    }

    fn unit_embedding(v: f32) -> Embedding {
        let vs = vec![v; 4];
        let norm = (vs.iter().map(|x| x * x).sum::<f32>()).sqrt();
        Embedding {
            values: vs.into_iter().map(|x| x / norm).collect(),
            model_version: "test".into(),
        }
    }

    #[tokio::test]
    async fn turn_without_retrieval_returns_empty_snippets() {
        let (c, _mem) = make_companion("hello");
        let user = UserId::new();
        let req = CompanionRequest {
            turn: TurnRequest {
                user_id: user,
                text: "what can you do".into(),
                context_window_hash: String::new(),
                memory_version: 0,
            },
            retrieval: None,
        };
        let resp = c.turn(&req).await.unwrap();
        assert_eq!(resp.turn.layer_hit, LayerHit::L4Template);
        assert!(resp.snippets.is_empty());
    }

    #[tokio::test]
    async fn turn_with_retrieval_returns_snippets_alongside_router_response() {
        let (c, mem) = make_companion("hello from L5");
        let user = UserId::new();

        // Seed a couple of memories.
        mem.capture(
            user,
            MemoryNote {
                content_ciphertext: vec![1, 2],
                content_nonce: [0; 24],
                embedding: unit_embedding(1.0),
                redacted: true,
                labels: vec!["trip".into()],
            },
        )
        .await
        .unwrap();
        mem.capture(
            user,
            MemoryNote {
                content_ciphertext: vec![3, 4],
                content_nonce: [0; 24],
                embedding: unit_embedding(1.0),
                redacted: true,
                labels: vec!["trip".into()],
            },
        )
        .await
        .unwrap();

        let req = CompanionRequest {
            turn: TurnRequest {
                user_id: user,
                text: "novel phrase to force L5".into(),
                context_window_hash: String::new(),
                memory_version: 0,
            },
            retrieval: Some(RetrievalQuery {
                query_embedding: unit_embedding(1.0),
                top_k: 6,
                labels: vec![],
            }),
        };
        let resp = c.turn(&req).await.unwrap();
        assert_eq!(resp.turn.layer_hit, LayerHit::L5Fast);
        assert_eq!(resp.snippets.len(), 2);
    }

    #[tokio::test]
    async fn retrieval_top_k_is_clamped_to_budget() {
        let (c, mem) = make_companion("x");
        let user = UserId::new();
        for _ in 0..10 {
            mem.capture(
                user,
                MemoryNote {
                    content_ciphertext: vec![0],
                    content_nonce: [0; 24],
                    embedding: unit_embedding(1.0),
                    redacted: true,
                    labels: vec![],
                },
            )
            .await
            .unwrap();
        }
        let req = CompanionRequest {
            turn: TurnRequest {
                user_id: user,
                text: "another novel phrase".into(),
                context_window_hash: String::new(),
                memory_version: 0,
            },
            retrieval: Some(RetrievalQuery {
                query_embedding: unit_embedding(1.0),
                // Ask for more than the budget; should be clamped.
                top_k: 12,
                labels: vec![],
            }),
        };
        let resp = c.turn(&req).await.unwrap();
        assert!(resp.snippets.len() <= RETRIEVAL_TOP_K);
    }
}
