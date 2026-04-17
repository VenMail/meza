# 0004 — BERT-powered multi-layer semantic cache

- **Status:** Accepted
- **Date:** 2026-04-17

## Context

A free product serving voice turns at scale cannot afford an LLM call per turn. We need a cache that is:

- Personal (respects per-user memory state).
- Semantic (matches near-duplicate phrasings).
- Cheap (CPU-only, no GPU on the hot path).
- Safe (never serves a stale personal answer).

BERT-class small encoders (bge-small, e5-small) run in <15ms on CPU and produce 384-dim embeddings well-suited for high-recall nearest-neighbor matching.

## Decision

Implement a six-layer cache ladder in `core/cache/` and `core/router/`:

- **L0** — BERT-tiny intent classifier.
- **L1** — Exact-match KV in Redis.
- **L2** — Global semantic cache, strictly allowlisted non-personal utterances.
- **L3** — User-scoped semantic cache, validated against `memory_version`.
- **L4** — Deterministic template cache for nudges/outreach.
- **L5** — Cloud LLM fast path (Groq/Cerebras).
- **L6** — Cloud LLM deep path (router-escalated).

Plus **speculative prefetch** during user pauses, with per-turn and per-day caps.

Targets: cache hit rate ≥50% by week 8; $/DAU < $0.03. See [`../06-cost-budgets.md`](../06-cost-budgets.md).

## Consequences

### Positive
- Largest single cost lever for a free product.
- Keeps latency envelope feasible — cache hits serve under 350ms p95.
- BERT models are CPU-cheap and easily batched.

### Negative / trade-offs
- L2 cross-user cache is a privacy-sensitive surface; mitigated by strict allowlist and PII classifier at write time.
- Cache invalidation is complex: `memory_version` + tag-based pub/sub + TTL.
- Speculative prefetch adds infra complexity; mitigated by caps.

### Neutral
- We'll need a small training pipeline for the intent classifier (continuous fine-tune from anonymized correct-class turns).

## Alternatives considered

- **Exact-match only.** Rejected: hit rate too low (<15%) for free-tier viability.
- **Semantic cache without intent layer.** Rejected: no way to short-circuit wake/commands cheaply.
- **Defer to v2.** Rejected: the cache is the MOAT; shipping without it bakes in the wrong cost shape.

## Links

- Spec: [`../02-cache-architecture.md`](../02-cache-architecture.md)
- Budgets: [`../06-cost-budgets.md`](../06-cost-budgets.md)
