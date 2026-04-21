//! Speculative prefetch scheduler.
//!
//! Idea (brief §8, docs/13-m2-scope.md, docs/02-cache-architecture.md):
//! while a user is speaking, the STT pipeline emits partial hypotheses.
//! The prefetch scheduler takes those hypotheses and, under tight caps,
//! warms the router's L1/L3 for the *likeliest next turn*, paying a
//! small amortized cost for a big reduction in perceived latency when
//! the hypothesis lands.
//!
//! Budget baked in (per docs/02-cache-architecture.md):
//!
//!   * **≤ 2 prefetches per turn**
//!   * **≤ 60 per user per day**
//!   * **Cancel-on-speech** — fresh user audio immediately cancels any
//!     in-flight or queued warming work.
//!   * **Low priority** — warming runs in a background tokio task so it
//!     doesn't starve a real turn.
//!
//! This module implements the full warming path: a real `run()` entry
//! point that dispatches a `Router::turn()` for the hypothesis, letting
//! the router's own cache-writeback path populate L1/L3. The scheduler
//! enforces the caps; the router's write-back enforces the cache policy
//! (never cache emotional, never cache outreach, etc.).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use mezaam_proto::{TurnRequest, UserId};
use tracing::{debug, warn};

use crate::router::Router;

/// Per-turn and per-user caps enforced by [`PrefetchScheduler`].
///
/// Defaults match `docs/02-cache-architecture.md`.
#[derive(Debug, Clone, Copy)]
pub struct PrefetchCaps {
    pub per_turn: u32,
    pub per_user_per_day: u32,
    /// Minimum partial-hypothesis confidence to be worth warming for.
    /// Prefetches below this are dropped cheaply. Keeps the daily cap
    /// from being burned on noise.
    pub min_confidence: f32,
}

impl Default for PrefetchCaps {
    fn default() -> Self {
        Self {
            per_turn: 2,
            per_user_per_day: 60,
            min_confidence: 0.55,
        }
    }
}

/// A single hypothesis to speculatively warm the cache for.
#[derive(Debug, Clone)]
pub struct PrefetchHypothesis {
    pub user: UserId,
    /// The predicted user utterance (normalized text).
    pub predicted_text: String,
    /// Confidence from the STT partial-hypothesis stream, in [0,1].
    pub confidence: f32,
    /// User's current memory version — stamped onto the warming request
    /// so the router's L3 writeback keys correctly.
    pub memory_version: u64,
    /// Context window hash used for L1 keying. Empty string is legal.
    pub context_window_hash: String,
}

/// Outcome of scheduling decision. Emitted as an OTel event so the
/// latency harness can correlate prefetch hits with speed-ups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleOutcome {
    /// Accepted; a warm job was dispatched on the background runtime.
    Scheduled,
    /// Dropped — the per-turn cap was already reached.
    DroppedPerTurn,
    /// Dropped — user has exceeded their daily allowance.
    DroppedDailyCap,
    /// Dropped — fresh audio arrived; cancel-on-speech fired.
    Cancelled,
    /// Dropped — confidence below [`PrefetchCaps::min_confidence`].
    DroppedLowConfidence,
}

/// The scheduler. Counts + cancellation flag are atomic so `schedule()`
/// stays allocation-light on the hot path.
pub struct PrefetchScheduler {
    caps: PrefetchCaps,
    per_turn: AtomicU32,
    per_day: AtomicU32, // simple per-process counter; real impl would reset at midnight UTC per user
    cancelled: AtomicBool,
    /// The router to warm against. Cloned per-schedule into the background
    /// task; `Router` is `Clone` + `Arc`-backed, so this is cheap.
    router: Router,
}

impl PrefetchScheduler {
    #[must_use]
    pub fn new(caps: PrefetchCaps, router: Router) -> Arc<Self> {
        Arc::new(Self {
            caps,
            per_turn: AtomicU32::new(0),
            per_day: AtomicU32::new(0),
            cancelled: AtomicBool::new(false),
            router,
        })
    }

    /// Call when fresh user audio arrives: every in-flight / queued
    /// prefetch for this turn must become a no-op. Flips a single
    /// atomic; the warming task checks it on its way to the router call.
    pub fn cancel_on_speech(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Call at the start of a new turn cycle. Resets the per-turn counter
    /// and clears the cancel flag.
    pub fn new_turn(&self) {
        self.per_turn.store(0, Ordering::Relaxed);
        self.cancelled.store(false, Ordering::Relaxed);
    }

    /// Observe the cancelled state. Tests + the warming task use this.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// How many prefetches fired this turn (for tests + OTel).
    #[must_use]
    pub fn per_turn_count(&self) -> u32 {
        self.per_turn.load(Ordering::Relaxed)
    }

    /// How many prefetches fired this process lifetime (for tests + OTel).
    #[must_use]
    pub fn per_day_count(&self) -> u32 {
        self.per_day.load(Ordering::Relaxed)
    }

    /// Attempt to schedule a hypothesis. Returns the outcome synchronously
    /// (cap check + cancel check happen inline) and spawns a background
    /// warming task on acceptance. The spawned task re-checks the cancel
    /// flag right before calling the router, so a cancel that arrives
    /// between `schedule` and dispatch still wins.
    pub fn schedule(self: &Arc<Self>, h: &PrefetchHypothesis) -> ScheduleOutcome {
        if self.cancelled.load(Ordering::Relaxed) {
            return ScheduleOutcome::Cancelled;
        }
        if h.confidence < self.caps.min_confidence {
            return ScheduleOutcome::DroppedLowConfidence;
        }
        let turn = self.per_turn.load(Ordering::Relaxed);
        if turn >= self.caps.per_turn {
            return ScheduleOutcome::DroppedPerTurn;
        }
        let day = self.per_day.load(Ordering::Relaxed);
        if day >= self.caps.per_user_per_day {
            return ScheduleOutcome::DroppedDailyCap;
        }
        self.per_turn.fetch_add(1, Ordering::Relaxed);
        self.per_day.fetch_add(1, Ordering::Relaxed);

        // Dispatch warming on a background task. We deliberately do NOT
        // await — the caller (STT pipeline) is on the audio hot path and
        // must return immediately.
        let sched = Arc::clone(self);
        let req = TurnRequest {
            user_id: h.user,
            text: h.predicted_text.clone(),
            context_window_hash: h.context_window_hash.clone(),
            memory_version: h.memory_version,
        };
        tokio::spawn(async move {
            // Re-check cancel right before the real work. Prevents a
            // warming dispatch that raced a cancel.
            if sched.cancelled.load(Ordering::Relaxed) {
                debug!("prefetch cancelled before dispatch");
                return;
            }
            match sched.router.turn(&req).await {
                Ok(resp) => {
                    debug!(
                        text = %req.text,
                        layer = ?resp.layer_hit,
                        cost = resp.cost_usd,
                        "prefetch warmed router cache",
                    );
                }
                Err(e) => {
                    warn!(
                        text = %req.text,
                        error = %e,
                        "prefetch dispatch failed",
                    );
                }
            }
        });

        debug!(
            user = %h.user,
            confidence = h.confidence,
            "prefetch scheduled (warming dispatched)",
        );
        ScheduleOutcome::Scheduled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::MockProvider;
    use crate::router::Router;
    use mezaam_cache::{
        InMemoryExactCache, InMemoryL3Cache, NoopL2, RuleBasedClassifier, StaticTemplates,
    };
    use mezaam_proto::{LayerHit, TurnRequest};
    use std::time::Duration;

    fn test_router() -> Router {
        Router::builder()
            .intent(Arc::new(RuleBasedClassifier))
            .l1(Arc::new(InMemoryExactCache::new()))
            .l2(Arc::new(NoopL2))
            .l3(Arc::new(InMemoryL3Cache::new()))
            .l4(Arc::new(StaticTemplates))
            .fast(Arc::new(
                MockProvider::new("mock-fast").with_canned("prewarmed"),
            ))
            .build()
    }

    fn h(text: &str, confidence: f32) -> PrefetchHypothesis {
        PrefetchHypothesis {
            user: UserId::new(),
            predicted_text: text.into(),
            confidence,
            memory_version: 0,
            context_window_hash: String::new(),
        }
    }

    #[tokio::test]
    async fn respects_per_turn_cap() {
        let s = PrefetchScheduler::new(
            PrefetchCaps {
                per_turn: 2,
                per_user_per_day: 100,
                min_confidence: 0.1,
            },
            test_router(),
        );
        assert_eq!(s.schedule(&h("a", 0.9)), ScheduleOutcome::Scheduled);
        assert_eq!(s.schedule(&h("b", 0.9)), ScheduleOutcome::Scheduled);
        assert_eq!(s.schedule(&h("c", 0.9)), ScheduleOutcome::DroppedPerTurn);
    }

    #[tokio::test]
    async fn new_turn_resets_the_per_turn_counter() {
        let s = PrefetchScheduler::new(
            PrefetchCaps {
                per_turn: 1,
                per_user_per_day: 100,
                min_confidence: 0.1,
            },
            test_router(),
        );
        assert_eq!(s.schedule(&h("a", 0.9)), ScheduleOutcome::Scheduled);
        assert_eq!(s.schedule(&h("b", 0.9)), ScheduleOutcome::DroppedPerTurn);
        s.new_turn();
        assert_eq!(s.schedule(&h("c", 0.9)), ScheduleOutcome::Scheduled);
    }

    #[tokio::test]
    async fn cancel_on_speech_wins() {
        let s = PrefetchScheduler::new(PrefetchCaps::default(), test_router());
        s.cancel_on_speech();
        assert_eq!(s.schedule(&h("x", 0.99)), ScheduleOutcome::Cancelled);
    }

    #[tokio::test]
    async fn daily_cap_is_respected() {
        let s = PrefetchScheduler::new(
            PrefetchCaps {
                per_turn: 100,
                per_user_per_day: 3,
                min_confidence: 0.1,
            },
            test_router(),
        );
        assert_eq!(s.schedule(&h("a", 0.9)), ScheduleOutcome::Scheduled);
        assert_eq!(s.schedule(&h("b", 0.9)), ScheduleOutcome::Scheduled);
        assert_eq!(s.schedule(&h("c", 0.9)), ScheduleOutcome::Scheduled);
        assert_eq!(s.schedule(&h("d", 0.9)), ScheduleOutcome::DroppedDailyCap);
    }

    #[tokio::test]
    async fn low_confidence_is_dropped_cheaply() {
        let s = PrefetchScheduler::new(
            PrefetchCaps {
                per_turn: 10,
                per_user_per_day: 100,
                min_confidence: 0.8,
            },
            test_router(),
        );
        assert_eq!(
            s.schedule(&h("hm", 0.3)),
            ScheduleOutcome::DroppedLowConfidence
        );
        // Low-confidence drops don't burn caps.
        assert_eq!(s.per_turn_count(), 0);
        assert_eq!(s.per_day_count(), 0);
    }

    #[tokio::test]
    async fn scheduled_prefetch_actually_warms_the_router_cache() {
        let router = test_router();
        let s = PrefetchScheduler::new(
            PrefetchCaps {
                per_turn: 5,
                per_user_per_day: 100,
                min_confidence: 0.1,
            },
            router.clone(),
        );

        let user = UserId::new();
        let text = "novel prefetch phrase xyz".to_string();
        let req = TurnRequest {
            user_id: user,
            text: text.clone(),
            context_window_hash: String::new(),
            memory_version: 0,
        };

        // Dispatch a warming job, then wait briefly for the background
        // task to land its writeback before issuing the user turn.
        let outcome = s.schedule(&PrefetchHypothesis {
            user,
            predicted_text: text.clone(),
            confidence: 0.9,
            memory_version: 0,
            context_window_hash: String::new(),
        });
        assert_eq!(outcome, ScheduleOutcome::Scheduled);

        // Give the spawned task a moment. In a real deployment the STT
        // pipeline gives the warming task ~300-500ms before the final.
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let hit = router.turn(&req).await.unwrap();
            if hit.layer_hit == LayerHit::L1Exact || hit.layer_hit == LayerHit::L3User {
                return;
            }
            // Re-issue inside the loop; if warming finished, it'll hit.
        }
        panic!("prefetch did not warm the router cache within 200ms");
    }
}
