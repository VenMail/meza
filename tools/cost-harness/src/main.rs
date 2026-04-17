//! Mezaam cost harness.
//!
//! Simulates a synthetic user-day of turns through the router and asserts
//! projected marginal $/DAU against `tools/budgets.toml`, with provider
//! unit costs sourced from `tools/provider-pricing.toml`.
//!
//! Hermetic: uses `MockProvider` with representative token counts; no
//! network calls. See `docs/06-cost-budgets.md`.

use std::sync::Arc;

use anyhow::{bail, Context, Result};
use clap::Parser;
use mezaam_cache::{InMemoryExactCache, NoopL2, NoopL3, RuleBasedClassifier, StaticTemplates};
use mezaam_proto::{TurnRequest, UserId};
use mezaam_router::{MockProvider, Router, RouterConfig};
use serde::Deserialize;

#[derive(Parser, Debug)]
struct Args {
    #[arg(long)]
    budgets: String,
    #[arg(long)]
    pricing: String,
    /// How many turns per DAU to simulate. Default 15 matches
    /// `docs/06-cost-budgets.md`.
    #[arg(long, default_value_t = 15)]
    turns_per_day: usize,
}

#[derive(Debug, Deserialize)]
struct Budgets {
    cost: Cost,
}

#[derive(Debug, Deserialize)]
struct Cost {
    usd_per_dau_max: f64,
}

#[derive(Debug, Deserialize)]
struct Pricing {
    llm: Llm,
}

#[derive(Debug, Deserialize)]
struct Llm {
    groq: GroqSection,
}

#[derive(Debug, Deserialize)]
struct GroqSection {
    llama_3_3_70b: LlmModel,
}

#[derive(Debug, Deserialize)]
struct LlmModel {
    input_usd_per_mtok: f64,
    output_usd_per_mtok: f64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let b: Budgets = toml::from_str(
        &std::fs::read_to_string(&args.budgets).context("reading budgets.toml")?,
    )
    .context("parsing budgets.toml")?;
    let p: Pricing = toml::from_str(
        &std::fs::read_to_string(&args.pricing).context("reading provider-pricing.toml")?,
    )
    .context("parsing provider-pricing.toml")?;

    let router = Router::builder()
        .intent(Arc::new(RuleBasedClassifier))
        .l1(Arc::new(InMemoryExactCache::new()))
        .l2(Arc::new(NoopL2))
        .l3(Arc::new(NoopL3))
        .l4(Arc::new(StaticTemplates))
        .fast(Arc::new(MockProvider::new("groq-mock")))
        .config(RouterConfig {
            fast_input_usd_per_tok: p.llm.groq.llama_3_3_70b.input_usd_per_mtok / 1_000_000.0,
            fast_output_usd_per_tok: p.llm.groq.llama_3_3_70b.output_usd_per_mtok / 1_000_000.0,
            ..RouterConfig::default()
        })
        .build();

    let turns = synth_day(args.turns_per_day);
    let mut total = 0.0_f64;
    let mut cache_hits = 0;
    for req in &turns {
        let resp = router.turn(req).await?;
        total += resp.cost_usd;
        if resp.layer_hit.is_cache_hit() {
            cache_hits += 1;
        }
    }

    let hit_rate = cache_hits as f64 / turns.len() as f64;
    let budget = b.cost.usd_per_dau_max;
    let status = if total <= budget { "PASS" } else { "FAIL" };
    println!(
        "{status} turns={} cache_hit_rate={:.1}%  cost={:.6} USD/DAU  budget={:.3} USD/DAU",
        turns.len(),
        hit_rate * 100.0,
        total,
        budget
    );

    if total > budget {
        bail!("cost budget exceeded: {total:.6} > {budget:.3}");
    }
    Ok(())
}

fn synth_day(turns_per_day: usize) -> Vec<TurnRequest> {
    // Representative mix. When real usage data exists, regenerate from logs.
    let phrases: &[&str] = &[
        "hey meza",
        "hi",
        "good morning",
        "how are you",
        "what can you do",
        "Meza, forget the last 5 minutes",
        "tell Kemi I miss her",
        "remember when we went to Lisbon",
        "I miss my grandmother",
        "a novel conversational utterance zzz",
        "thank you",
    ];
    let user = UserId::new();
    (0..turns_per_day)
        .map(|i| TurnRequest {
            user_id: user,
            text: phrases[i % phrases.len()].to_string(),
            context_window_hash: String::new(),
            memory_version: 0,
        })
        .collect()
}
