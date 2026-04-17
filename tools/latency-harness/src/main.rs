//! Mezaam latency harness.
//!
//! Replays a fixed synthetic trace of turns through the router and asserts
//! per-path p95 latency against `tools/budgets.toml`. Used in CI
//! (`.github/workflows/budgets.yml`) and runnable locally via
//! `cargo run -p latency-harness --release`.
//!
//! The harness does NOT talk to a real LLM provider — it uses
//! `mezaam_router::MockProvider` so results are reproducible and CI is
//! hermetic. Real-world latency is measured separately in staging.
//!
//! Budgets: see `docs/06-cost-budgets.md`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use clap::Parser;
use mezaam_cache::{InMemoryExactCache, NoopL2, NoopL3, RuleBasedClassifier, StaticTemplates};
use mezaam_proto::{LayerHit, TurnRequest, UserId};
use mezaam_router::{MockProvider, Router};
use serde::Deserialize;

#[derive(Parser, Debug)]
struct Args {
    /// Path to `tools/budgets.toml`.
    #[arg(long)]
    budgets: String,
}

#[derive(Debug, Deserialize)]
struct Budgets {
    latency_p95_ms: LatencyBudgets,
}

#[derive(Debug, Deserialize)]
struct LatencyBudgets {
    cache_hit: u64,
    fast_llm: u64,
    #[serde(default)]
    deep_llm: u64,
    #[serde(default)]
    tts_duck: u64,
    #[serde(default)]
    bert_call: u64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let raw = std::fs::read_to_string(&args.budgets)
        .with_context(|| format!("reading {}", args.budgets))?;
    let budgets: Budgets = toml::from_str(&raw).context("parsing budgets.toml")?;

    let router = build_router();

    // Synthetic trace: 200 turns over a mix of intents that exercises every
    // cache layer and the fast-LLM path.
    let trace = synth_trace(200);
    let mut per_path_samples: std::collections::HashMap<&'static str, Vec<Duration>> =
        std::collections::HashMap::new();

    for req in &trace {
        let t0 = Instant::now();
        let resp = router.turn(req).await?;
        let elapsed = t0.elapsed();
        let bucket = match resp.layer_hit {
            LayerHit::L0Direct
            | LayerHit::L1Exact
            | LayerHit::L2Global
            | LayerHit::L3User
            | LayerHit::L4Template => "cache_hit",
            LayerHit::L5Fast => "fast_llm",
            LayerHit::L6Deep => "deep_llm",
        };
        per_path_samples.entry(bucket).or_default().push(elapsed);
    }

    let mut failed = 0;
    for (bucket, samples) in &per_path_samples {
        let p95 = p95(samples);
        let budget_ms = match *bucket {
            "cache_hit" => budgets.latency_p95_ms.cache_hit,
            "fast_llm" => budgets.latency_p95_ms.fast_llm,
            "deep_llm" => budgets.latency_p95_ms.deep_llm,
            _ => continue,
        };
        let p95_ms = p95.as_millis() as u64;
        let status = if p95_ms <= budget_ms { "PASS" } else { "FAIL" };
        println!(
            "{status:<4} {bucket:<10} n={:<4} p95={p95_ms:>4}ms  budget={budget_ms}ms",
            samples.len()
        );
        if p95_ms > budget_ms {
            failed += 1;
        }
    }

    // BERT and TTS budgets are informational here — the harness doesn't
    // run those components. They'll be enforced as their implementations land.
    let _ = budgets.latency_p95_ms.bert_call;
    let _ = budgets.latency_p95_ms.tts_duck;

    if failed > 0 {
        bail!("{failed} latency budget(s) exceeded");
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

fn synth_trace(n: usize) -> Vec<TurnRequest> {
    // A small vocabulary that spans every routable intent. The mix is
    // representative of the steady-state target (50–65% cache hit rate).
    let phrases: &[&str] = &[
        "hey meza",
        "hi",
        "hello",
        "good morning",
        "how are you",
        "what can you do",
        "Meza, forget the last 5 minutes",
        "forget that",
        "pause",
        "remember when we went to Lisbon",
        "tell Kemi I miss her",
        "I miss my grandmother",
        "a novel conversational utterance zzz",
    ];
    let user = UserId::new();
    (0..n)
        .map(|i| TurnRequest {
            user_id: user,
            text: phrases[i % phrases.len()].to_string(),
            context_window_hash: String::new(),
            memory_version: 0,
        })
        .collect()
}

fn p95(samples: &[Duration]) -> Duration {
    if samples.is_empty() {
        return Duration::ZERO;
    }
    let mut v = samples.to_vec();
    v.sort_unstable();
    let idx = ((v.len() as f64) * 0.95).ceil() as usize - 1;
    v[idx.min(v.len() - 1)]
}
