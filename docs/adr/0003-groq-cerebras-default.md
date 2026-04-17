# 0003 — Groq/Cerebras as default cloud LLM

- **Status:** Accepted
- **Date:** 2026-04-17

## Context

Mezaam's voice-first "snappy" feel requires sub-700ms first-audio for cache-miss turns. The product is free in v1 and must maintain $/DAU < $0.03. We need a cloud LLM provider that is:

- Fast (sub-200ms TTFT for the fast path).
- Cheap at scale.
- Supports a modern open-weight model (Llama-3.3 70B or Qwen class).
- Has redundancy / failover options.

## Decision

- **Primary:** Groq (Llama-3.3 70B) on the fast path (L5).
- **Secondary / failover:** Cerebras (same model family) behind the same router.
- **Deep path (L6):** reserved for future larger model; for v1, use the same provider with longer context and higher max-tokens.
- All provider calls go through `core/router/` — no LLM SDKs may be imported elsewhere (CI-enforced).

## Consequences

### Positive
- Best-in-class TTFT today; directly serves the "snappy" pillar.
- Cheap per-token; supports the free-tier cost target.
- Open-weight model means we can self-host later without rewriting prompts.

### Negative / trade-offs
- Fewer multimodal features than Gemini/OpenAI (we handle vision on-device or via a separate model at ingest time).
- Provider ecosystem is younger — outages possible; mitigated by Cerebras failover.

### Neutral
- Revisit quarterly as pricing and models shift.

## Alternatives considered

- **Gemini Flash / Flash-Lite.** Strong contender; defer to a later eval if Groq/Cerebras unit costs drift.
- **OpenRouter tiered routing.** Deferred; adds ops complexity without clear v1 benefit.
- **Self-hosted on GPU.** Premature for v1; revisit at scale.
- **OpenAI Realtime.** Rejected as default due to cost and lock-in; may be revisited for L6 emotive long-form.

## Links

- Related docs: [`../02-cache-architecture.md`](../02-cache-architecture.md), [`../06-cost-budgets.md`](../06-cost-budgets.md)
