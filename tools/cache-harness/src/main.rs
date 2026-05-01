//! Mezaam cache-hit-rate harness.
//!
//! Replays a steady-state synthetic trace through the router and asserts
//! the aggregate cache hit rate against `tools/budgets.toml`
//! (`[cache_hit_rate_min]`). Tracked in `.github/workflows/budgets.yml`
//! as an M2 deliverable; before M2 it was a no-op notice in CI.
//!
//! Hermetic: uses [`MockProvider`] so CI is reproducible. Real hit rates
//! come out of OTel in staging once L2/L3 have real backends.

use std::sync::Arc;

use anyhow::{bail, Context, Result};
use clap::Parser;
use mezaam_cache::{InMemoryExactCache, NoopL2, NoopL3, RuleBasedClassifier, StaticTemplates};
use mezaam_proto::{TurnRequest, UserId};
use mezaam_router::{MockProvider, Router};
use serde::Deserialize;

#[derive(Parser, Debug)]
struct Args {
    /// Path to `tools/budgets.toml`.
    #[arg(long)]
    budgets: String,

    /// Which milestone's gate to check. Default is the steady-state floor
    /// from `[cache_hit_rate_min]`. Accepts `week_2`, `week_4`, `week_8`,
    /// or `steady` (default).
    #[arg(long, default_value = "steady")]
    gate: String,

    /// Turns in the synthetic trace. Larger trace = more stable estimate.
    #[arg(long, default_value_t = 1000)]
    turns: usize,
}

#[derive(Debug, Deserialize)]
struct Budgets {
    cache_hit_rate_min: HitRateGates,
}

#[derive(Debug, Deserialize)]
struct HitRateGates {
    week_2: f64,
    week_4: f64,
    week_8: f64,
    steady: f64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let raw = std::fs::read_to_string(&args.budgets)
        .with_context(|| format!("reading {}", args.budgets))?;
    let b: Budgets = toml::from_str(&raw).context("parsing budgets.toml")?;

    let gate = match args.gate.as_str() {
        "week_2" => b.cache_hit_rate_min.week_2,
        "week_4" => b.cache_hit_rate_min.week_4,
        "week_8" => b.cache_hit_rate_min.week_8,
        "steady" => b.cache_hit_rate_min.steady,
        other => bail!("unknown gate '{other}' — expected week_2/week_4/week_8/steady"),
    };

    let router = build_router();
    let trace = synth_trace(args.turns);

    let mut hits: u64 = 0;
    let mut total: u64 = 0;
    for req in &trace {
        let resp = router.turn(req).await?;
        total += 1;
        if resp.layer_hit.is_cache_hit() {
            hits += 1;
        }
    }

    let rate = hits as f64 / total as f64;
    let status = if rate >= gate { "PASS" } else { "FAIL" };
    println!(
        "{status} turns={} hits={} hit_rate={:.1}%  gate={}={:.1}%",
        total,
        hits,
        rate * 100.0,
        args.gate,
        gate * 100.0,
    );

    if rate < gate {
        bail!(
            "cache hit rate {:.3} below gate '{}' = {:.3}",
            rate,
            args.gate,
            gate
        );
    }
    Ok(())
}

fn build_router() -> Router {
    Router::builder()
        .intent(Arc::new(RuleBasedClassifier))
        .l1(Arc::new(InMemoryExactCache::new()))
        .l2(Arc::new(NoopL2))
        .l3(Arc::new(NoopL3))
        .l4(Arc::new(StaticTemplates))
        .fast(Arc::new(MockProvider::new("mock-fast")))
        .build()
}

/// Synthetic steady-state trace. Representative mix: greeting/meta/command
/// intents repeat (→ L4/L0), a small set of memory-ish phrases repeat
/// through L1 after the first warm-up, and a few novel utterances keep
/// the miss path exercised.
///
/// Intent-weighted proportions (approximate):
/// * wake/command/meta — 30% → L0/L4, always cached
/// * small-talk —         20% → L4, cached
/// * repeated user text —  30% → L1 after first pass
/// * novel utterances —    20% → L5 fast (miss)
///
/// Target: ≥50% hit rate (steady gate in budgets.toml).
fn synth_trace(n: usize) -> Vec<TurnRequest> {
    // Repeated (→ should L1-hit after warm-up). These intents must be
    // classified as *cacheable* by the rule-based L0 — neither emotional
    // nor outreach, per `docs/02-cache-architecture.md`.
    let repeated: &[&str] = &[
        "i finished the book",
        "just saw a sunset",
        "bought groceries",
        "went for a walk",
        "the weather is nice",
    ];
    // Templated / zero-cost.
    let templated: &[&str] = &[
        "hey meza",
        "hi",
        "hello",
        "good morning",
        "how are you",
        "what can you do",
        "Meza, forget the last 5 minutes",
        "forget that",
        "pause",
    ];
    // Novel each turn (→ L5 miss). We generate a unique suffix per iter.
    let novel_prefix = "a truly new thing";

    let user = UserId::new();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let bucket = i % 10;
        let text = match bucket {
            // 30% templated
            0 | 1 | 2 => templated[i % templated.len()].to_string(),
            // 20% small-talk-ish — falls through to Unknown, miss-then-hit
            3 | 4 => repeated[i % repeated.len()].to_string(),
            // 30% repeated bodies
            5 | 6 | 7 => repeated[i % repeated.len()].to_string(),
            // 20% novel — always a miss
            _ => format!("{novel_prefix} {i}"),
        };
        out.push(TurnRequest {
            user_id: user,
            text,
            context_window_hash: String::new(),
            memory_version: 0,
        });
    }
    out
}
