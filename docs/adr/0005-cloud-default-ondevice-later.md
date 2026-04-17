# 0005 — Cloud-default LLM; on-device post-v1

- **Status:** Accepted
- **Date:** 2026-04-17

## Context

An earlier iteration of the plan leaned on an on-device small LLM as the default fast path and MOAT. Re-evaluating:

- App bundle size and first-launch UX suffer if we ship a 2–4B INT4 model.
- Quality gap vs a cloud 70B model is material for conversational turns.
- The cache ladder ([ADR 0004](0004-bert-semantic-cache.md)) is a better MOAT for the cost problem.
- Privacy is already covered by E2EE + on-device redaction.

## Decision

- **v1 default:** cloud LLM via Groq/Cerebras ([ADR 0003](0003-groq-cerebras-default.md)).
- **On-device LLM:** post-v1, shipped as an **opt-in optional download** (M7). Used for offline mode and a "privacy-max" setting.
- The router in `core/router/` is designed to accommodate an on-device tier as a pluggable backend, but ships disabled in v1.

## Consequences

### Positive
- Simpler v1 app, smaller bundle, faster first launch.
- Better conversational quality from day one.
- Cache ladder carries the cost load, as designed.

### Negative / trade-offs
- No offline support in v1.
- Users who want maximum privacy must wait for M7.

### Neutral
- We'll continue to evaluate small models (Gemma-3n, Phi-4-mini, Qwen-3) throughout v1 for the M7 rollout.

## Alternatives considered

- **On-device as default (original plan).** Rejected: bundle size, quality gap, UX.
- **Hybrid routing from day 1.** Rejected: adds complexity that the cache ladder already addresses more cheaply.

## Links

- [`0003-groq-cerebras-default.md`](0003-groq-cerebras-default.md)
- [`0004-bert-semantic-cache.md`](0004-bert-semantic-cache.md)
- [`../10-non-goals.md`](../10-non-goals.md)
