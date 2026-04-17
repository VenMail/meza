# 06 — Cost & Latency Budgets (CI-enforced)

> These numbers are **hard gates**. CI fails if a PR regresses them. Changing a number here requires an ADR.

## $/DAU target

| Metric | Target | Gate |
|---|---|---|
| Marginal $/DAU (infra + providers) | **< $0.03/day** at 15 turns/day | PR fails if synthetic-trace cost test exceeds. |
| Monthly cost ceiling per DAU | **< $1.00** | Alert, not gate. |

## Latency (p95, speech-to-speech, first audio)

| Path | Target |
|---|---|
| Cache hit (L1–L4) | **< 350ms** |
| Fast LLM (L5, Groq/Cerebras) | **< 700ms** |
| Deep LLM (L6) | **< 1.4s** |
| TTS barge-in duck | **< 80ms** |
| BERT intent/embed per call | **< 15ms** |

## Cache hit-rate floor

| Window | Target |
|---|---|
| First 2 weeks (cold) | ≥ 20% |
| Week 4 | ≥ 35% |
| Week 8 | **≥ 50%** (gate) |
| Steady-state | 50–65% |

Measured on a fixed 1,000-turn replay trace in CI + live OTel aggregation.

## STT/TTS per-user quotas (free tier)

| Asset | Daily quota | On exceed |
|---|---|---|
| Premium TTS (ElevenLabs / Cartesia) minutes | 20 min | Fall back to platform-native TTS |
| Premium STT (Deepgram Nova / Groq Whisper) minutes | 45 min | Fall back to platform-native STT |
| Cloud LLM fast-path turns (L5) | 200 turns | Fall back to L4 templates + canned replies |
| Cloud LLM deep-path turns (L6) | 15 turns | Fall back to L5 |
| Speculative prefetches | 60/day | Skip prefetch |

## Memory/storage budgets

| Asset | Target |
|---|---|
| pgvector row per embedding | 384 dims × 4 bytes + metadata ≈ 1.7 KB |
| Memories per user (year 1) | < 50k |
| Redis cache per user | < 2 MB |

## How CI enforces

- `.github/workflows/budgets.yml` runs on every PR:
  - `tools/latency-harness` replays a fixed trace, asserts p95 per path.
  - `tools/cost-harness` simulates a synthetic user-day, asserts $/DAU with mocked provider pricing.
  - `tools/cache-harness` replays 1,000-turn trace, asserts hit rate ≥ threshold for the current milestone.
- Thresholds stored in `tools/budgets.toml` — changing this file requires a 2-reviewer approval and a linked ADR.

## Cost dashboard

- Grafana dashboard from day 1 showing `cost_usd_est` per provider, per layer, per user cohort.
- Alert on 24h rolling $/DAU > $0.05 → Slack + pager.
- Alert on layer-hit-rate drop > 10% week-over-week.

## Provider pricing table (reference, updated quarterly)

Stored in `tools/provider-pricing.toml` and consumed by cost harness. Current reference (April 2026):

| Provider | Asset | Unit | $/unit (ref) |
|---|---|---|---|
| Groq | Llama-3.3 70B | 1M input tokens | ~$0.59 |
| Groq | Llama-3.3 70B | 1M output tokens | ~$0.79 |
| Cerebras | Llama-3.3 70B | 1M input tokens | ~$0.85 |
| Deepgram | Nova-3 STT | minute | ~$0.0043 |
| ElevenLabs | Turbo v2 TTS | 1M chars | ~$30 |
| Cartesia | Sonic TTS | 1M chars | ~$15 |

Numbers are illustrative; see `tools/provider-pricing.toml` for the live values used by CI.
