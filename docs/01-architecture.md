# 01 — Architecture

## Stack (decided — see ADRs 0001–0007)

| Layer | Choice | ADR |
|---|---|---|
| Client | Flutter (iOS + Android v1) | [0001](adr/0001-flutter.md) |
| Realtime core | Rust (Axum + Tokio) | [0002](adr/0002-rust-core-go-workers.md) |
| Batch workers | Go | [0002](adr/0002-rust-core-go-workers.md) |
| Cloud LLM default | Groq / Cerebras (Llama-3.3 70B or Qwen) | [0003](adr/0003-groq-cerebras-default.md) |
| Cache & routing | BERT small encoders + Redis + pgvector | [0004](adr/0004-bert-semantic-cache.md) |
| On-device LLM | Post-v1, optional download | [0005](adr/0005-cloud-default-ondevice-later.md) |
| Auth recovery | Phone OTP + memory quiz + Shamir | [0006](adr/0006-memory-quiz-recovery.md) |
| Voice identity | Two curated TTS voices, user-chosen | [0007](adr/0007-two-voice-identities.md) |
| Primary DB | Postgres 16 + pgvector + pg_trgm + Apache AGE | — |
| Cache/session store | Redis | — |
| Object storage | S3-compatible | — |
| Transport | WebRTC (voice) + WebSocket (state) | — |

## Service diagram

```
┌──────────────────────────── Flutter app ────────────────────────────┐
│  UI (Impeller, Rive avatar)                                         │
│  Voice orchestrator (Dart): VAD, barge-in, tier router              │
│  Rust core (via flutter_rust_bridge):                               │
│    - local SQLite + sqlite-vss cache                                │
│    - E2EE (XChaCha20-Poly1305, age)                                 │
│    - CRDT sync engine                                               │
│  Native channels: notifications, contacts, share-sheet              │
└────────────────────────┬────────────────────────────────────────────┘
                         │ WebRTC (audio) + WSS (state)
                         ▼
┌──────────────────── Rust Axum API Gateway ──────────────────────────┐
│  Auth (phone OTP, passkey) │ Signalling │ Rate limit │ OTel         │
└───────┬───────────────┬───────────────┬───────────────┬─────────────┘
        │               │               │               │
        ▼               ▼               ▼               ▼
  ┌──────────┐    ┌──────────┐    ┌──────────┐    ┌──────────┐
  │ Router / │    │  Memory  │    │Companion │    │ Outreach │
  │  Cache   │    │  Service │    │ Service  │    │ Service  │
  │(L0–L6)   │    │(pgvector │    │ (RAG +   │    │(WA Cloud │
  │          │    │ + AGE)   │    │ tool use)│    │   API)   │
  └────┬─────┘    └────┬─────┘    └────┬─────┘    └────┬─────┘
       │               │               │               │
       └───────────────┴───┬───────────┴───────────────┘
                           ▼
                  ┌────────────────┐
                  │ Postgres 16    │
                  │ Redis          │
                  │ S3             │
                  └────────────────┘

┌────────────────────── Go workers (Nomad/K8s) ───────────────────────┐
│  Gmail ingest │ WA export importer │ Photo EXIF/scene │ Scheduler   │
│  Embedding batch │ Cost aggregator │ Memory summarizer             │
└─────────────────────────────────────────────────────────────────────┘
```

## Request lifecycle — voice turn

1. Client VAD detects speech end → streams PCM over WebRTC to gateway.
2. Gateway forwards to STT (Deepgram or Groq Whisper). First token back in ~150ms.
3. Text goes to **Router / Cache** (`core/router/`):
   - L0 intent classification (BERT, <10ms)
   - L1 exact-match (Redis)
   - L2 global semantic (allowlist, pgvector)
   - L3 user-scoped semantic (pgvector, memory-version checked)
   - L4 template cache (deterministic)
   - L5 fast LLM (Groq/Cerebras) if all miss
   - L6 deep LLM only if router escalates
4. Response streams to TTS (ElevenLabs Turbo or Cartesia Sonic) → WebRTC audio to client.
5. Turn written to memory store asynchronously; cache warmed; prefetch kicked off for likely next turns.

See [`02-cache-architecture.md`](02-cache-architecture.md) for the full cache spec.

## Module ownership

| Module | Owner | Notes |
|---|---|---|
| `app/` | Flutter | No direct LLM calls; only talks to gateway |
| `core/gateway/` | Rust | Auth, rate-limit, signalling |
| `core/router/` | Rust | **Only place** LLM SDKs are imported |
| `core/cache/` | Rust | L0–L4 implementation |
| `core/memory/` | Rust | pgvector + AGE adapters |
| `core/companion/` | Rust | Prompt orchestration, tool use |
| `workers/*` | Go | Ingest, scheduling, batch embeddings |
| `infra/` | — | Fly.io + Terraform |

## Observability

OpenTelemetry traces on every turn with tags: `layer_hit` (L0–L6), `ttfb_ms`, `tokens_in`, `tokens_out`, `provider`, `cost_usd_est`. Cost dashboard aggregates `cost_usd_est` per DAU per day — alert on drift from [`06-cost-budgets.md`](06-cost-budgets.md).
