# 02 — Cache Architecture (the MOAT)

> **The single most important engineering doc in this repo.**  
> Target: 50–65% of user turns served with zero or near-zero LLM tokens.

## Layer ladder

```
Voice turn (text after STT)
   │
   ▼
[L0 Intent classifier]   BERT-tiny fine-tuned on ~5k intents, <10ms p95
   │   ├─ wake/command  → direct handler (no LLM)
   │   └─ conversational → continue
   ▼
[L1 Exact-match KV]      Redis; key = hash(user_id + normalized_text + context_window_hash)
   │   └─ HIT → stream cached TTS
   ▼
[L2 Semantic cache — global]    bge-small embeds + pgvector; threshold ≥0.93
   │   Only for allowlisted generic non-personal utterances (see below)
   │   └─ HIT → stream + light personalization via template
   ▼
[L3 Semantic cache — user-scoped]   bge-small embeds, per-user namespace; threshold ≥0.90
   │   Validates against memory_version; stale → invalidate
   │   └─ HIT → serve
   ▼
[L4 Template cache — nudge/outreach]   Deterministic templates, slot-filled from memory graph
   │   └─ HIT → slot-fill, no LLM
   ▼
[L5 Fast LLM path]       Groq/Cerebras small model (Llama-3.3 70B or Qwen)
   │   Response written back to L1, L2/L3 async, after quality check
   ▼
[L6 Deep LLM path]       Larger model; only when router escalates
   │   Triggers: high emotional stakes, long-context synthesis, novel situations
```

## Latency budgets (speech-to-speech)

| Path | p95 target |
|---|---|
| Cache hit (L1–L4) | **< 350ms** |
| Fast LLM (L5) | **< 700ms** first audio |
| Deep LLM (L6) | **< 1.4s** first audio |
| Speculative-prefetch hit | feels instant (< 200ms) |

These are enforced in CI — see [`06-cost-budgets.md`](06-cost-budgets.md).

## BERT models (server-side, CPU, batched)

- **Embedder:** `bge-small-en-v1.5` or `e5-small-v2` (384-dim).
- **Intent classifier:** distilled BERT-tiny, 7 classes: `wake`, `command`, `smalltalk`, `memory_query`, `emotional`, `outreach`, `meta`.
- **PII/redaction (on-device):** Presidio + small BERT NER for local languages; runs before anything leaves device.
- Target: <15ms p95 per BERT call, batched.

## Speculative prefetch

- During the user's natural pause after their turn (typically 400–900ms before they speak again), predict likely next turns from top-k nearest neighbors in L3 and prefetch LLM responses at low priority.
- Hit rate on prefetch expected ~20–35% of otherwise-uncached turns.
- **Caps:** max 2 prefetches per turn, max 60 prefetches per user per day, cancelled immediately if the user speaks.

## Invalidation

- Every cache entry stores `{memory_version, tags[], ttl}`.
- User memory writes emit tag-based invalidation events to Redis pub/sub; affected L1/L3 rows purged.
- L3 entries validated against `memory_version` at read time — stale → treat as miss.
- `Meza, forget X` voice command purges matching cache rows synchronously before acking.

## L2 allowlist — what can be cached cross-user

**Only** entries that are:

- Generic, non-personal (no names, no memories, no locations, no dates).
- Deterministic across users (small-talk, meta, jokes, "what can you do").
- Passed through a PII classifier at write time (reject if any person-token).
- Subject to audit sampling.

Examples allowed: "hi", "good morning", "what can you do", "tell me a joke", "how are you".  
Examples **not** allowed: anything containing a person reference, date, location, or emotion directed at a specific entity.

## When NOT to cache (ever)

- Any turn tagged `emotional` by L0.
- Any turn whose draft response references a specific `person.id` not yet memory-version-stamped.
- First 10 turns of a new user (calibration).
- Turns where the user invoked `forget` in the last 5 minutes.
- Outreach drafts (always fresh — L4 templates are slot-fills, not cached responses).

## Cache write policy

- L5 responses are written to L1 always, to L3 if deemed reusable by a quality heuristic (length, confidence, non-emotional, no hallucination flags).
- Never write to L2 from a live turn; L2 is populated offline from an allowlisted corpus.

## Metrics

Emit per-turn OTel span attributes: `layer_hit`, `cache_age_ms`, `memory_version_match`, `prefetched`. Dashboards track layer-hit distribution and hit-rate drift.
