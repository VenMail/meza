# Mezaam

> Voice-first AI companion that remembers the people you love and keeps you close to them.

Mezaam is a mobile-first app (Flutter) that quietly collects, organizes, and deepens the memories and relationships that matter to you. It feels like a friend sitting next to you — ambient, warm, snappy — and it helps you stay in touch with your people via WhatsApp with intentional, personal outreach.

## Read this first

Every contributor (human or agent) **must** read these before making non-trivial changes:

1. [`docs/00-vision.md`](docs/00-vision.md) — the "why", pillars, target feeling
2. [`docs/10-non-goals.md`](docs/10-non-goals.md) — what Mezaam is **not**
3. [`docs/06-cost-budgets.md`](docs/06-cost-budgets.md) — hard latency + $/DAU budgets (CI-enforced)
4. [`docs/02-cache-architecture.md`](docs/02-cache-architecture.md) — the MOAT

## Full doc index

- [`docs/00-vision.md`](docs/00-vision.md) — vision & pillars
- [`docs/01-architecture.md`](docs/01-architecture.md) — stack & services
- [`docs/02-cache-architecture.md`](docs/02-cache-architecture.md) — L0–L6 cache (MOAT)
- [`docs/03-voice-ux.md`](docs/03-voice-ux.md) — voice-first UX principles
- [`docs/04-psychology.md`](docs/04-psychology.md) — behavioral design & anti-patterns
- [`docs/05-privacy-security.md`](docs/05-privacy-security.md) — E2EE, memory-quiz recovery
- [`docs/06-cost-budgets.md`](docs/06-cost-budgets.md) — enforced budgets
- [`docs/07-integrations.md`](docs/07-integrations.md) — WhatsApp, Gmail, WA export
- [`docs/08-data-model.md`](docs/08-data-model.md) — entities & schemas
- [`docs/09-testing-strategy.md`](docs/09-testing-strategy.md) — tests & fitness functions
- [`docs/10-non-goals.md`](docs/10-non-goals.md) — explicit non-goals
- [`docs/11-ui-ux-brief.md`](docs/11-ui-ux-brief.md) — UI/UX design brief (2028-feel)
- [`docs/12-milestones.md`](docs/12-milestones.md) — M1–M6 roadmap and deliverables
- [`docs/13-m2-scope.md`](docs/13-m2-scope.md) — M2 memory-spine deep scope (contracts + invariants)
- [`docs/adr/0012-zipformer-sherpa-stt.md`](docs/adr/0012-zipformer-sherpa-stt.md) — On-device STT: Zipformer-Small + memory-sourced hotwords
- [`docs/adr/0013-closeness-cadence-emergent-scheduler.md`](docs/adr/0013-closeness-cadence-emergent-scheduler.md) — M4 closeness scoring + emergent nudges
- [`docs/adr/`](docs/adr/) — Architecture Decision Records

## Layout

```
app/        Flutter client (iOS + Android v1)
core/       Rust realtime/API core (Axum + ffi)
  ├─ proto/      shared types (turn + consent wire types)
  ├─ cache/      L0–L4 cache ladder
  ├─ router/     L5/L6 dispatch + prefetch scheduler
  ├─ memory/     M2 memory spine (store, graph, redaction invariant)
  ├─ companion/  memory-retrieval + router orchestration
  ├─ stt/        S-1/S0/S1/S3 STT layer ladder (ADR 0012)
  ├─ relationships/ M4 closeness + cadence + emergent scheduler (ADR 0013)
  ├─ outreach/   M4 consent-gated drafts + WhatsApp Cloud adapter
  └─ gateway/    HTTP surface (/v1/turn, /v1/memory/*, /v1/relationships/*, /v1/outreach/*)
workers/    Go batch workers (ingest, scheduling)
  ├─ common/     consent + ingest shared types
  ├─ gmail/      M3 Gmail (restricted OAuth, label-filtered)
  ├─ waimport/   M3 WhatsApp chat-export parser
  ├─ photo/      M3 photo-library coordinator
  ├─ embedder/   rolling embedder-upgrade coordinator
  └─ scheduler/  M4 midnight day-roll + suppression pruning
infra/      Deployment (Fly.io / Terraform) + SQL migrations
tools/      Dev scripts, codegen, harnesses (latency/cost/cache)
docs/       Canonical docs + ADRs
```

## Status

**M0 — Foundations COMPLETE.** Cargo workspace, CI, docs, ADRs, and Flutter UI scaffold. M1 UI slice (`v0.1.0-m1-flutter`) delivered as part of foundations.

**M1 — Voice Core & Cache Spine (server-side complete).** Real (not noop) L2 global cache with allowlist + PII filter, real L3 user-scoped cache with `memory_version` validation + TTL, real speculative prefetch with a working warming path that writes back through L1/L3. Router dispatch (L0 intent → L1 exact → L2 global → L3 user → L4 templates → L5 fast → L6 deep) wired end-to-end. Audio pipeline + BERT-tiny intent classifier + real STT/TTS providers land behind the existing traits as the device work completes.

**M2 — Memory Spine (server-side complete).** `core/memory/` with real in-memory `MemoryStore` + `InMemoryPeopleGraph` + redaction invariant guard, `core/companion/` retrieval-augmented orchestrator that stamps `memory_version` onto every response, HTTP surface (`/v1/memory/*`), and infra migrations (`0002_memory_spine.sql`, `0003_people_graph.sql`). Flutter-side redaction pipeline + Automerge CRDT cache remain open.

**M2-adjacent: STT architecture pinned.** [ADR 0012](docs/adr/0012-zipformer-sherpa-stt.md) commits v1 to Zipformer-Small via `sherpa-onnx` with five layers (audio fingerprint → intent → decoder + hotwords from memory graph → optional personal adapter → spectral-subtraction barge-in). `core/stt/` ships the traits + pure-Rust S-1/S3 reference impls; decoder itself bundles in the Flutter client.

**M3 — Ingest (server-side complete).** Go workers under `workers/`: `gmail/` with real metadata extraction + swappable `MessageSource` transport, `waimport/` parser, `photo/` coordinator, `embedder/` migration planner — all with fail-closed consent checks. Shared types in `workers/common/`, CI-enforced forbidden-dep list (`whatsmeow`, `mtproto`, `baileys`, …), consent/ingest Postgres schema (`0004_consent_ingest.sql`).

**M4 — Relationships & Outreach (server + mobile UI complete).** [ADR 0013](docs/adr/0013-closeness-cadence-emergent-scheduler.md) pins the algorithms. `core/relationships/` ships the closeness scorer (R/D/P/C weighted blend), median-gap cadence learner, and the emergent (never cron) scheduler with per-session/day caps + 24h suppression. `core/outreach/` is the single crate allowed to reach outbound messaging. `workers/scheduler/` runs the midnight day-roll + suppression prune. Flutter ships nudge banner + draft composer + first-contact handshake + outreach history + voice-note recorder.

**M5 — Immersive Loop Polish (server + mobile UI + runbooks complete).** Resurfacing engine (`core/companion/resurfacing.rs`) + daily-check-in planner (`core/companion/checkin.rs`) + `/v1/checkin/plan` + `/v1/resurface`. Flutter: memory timeline (Fraunces SOFT axis), resurface card, daily-check-in surface, 60-sec onboarding wow flow. Field-test protocol + interview-prompt library in [`docs/runbooks/`](docs/runbooks/).

**M6 — Memory-Quiz Recovery + Closed Beta (server + mobile UI + runbooks complete).** `core/recovery/` crate with quiz generator (MCQ + free-text, decoys from person graph, 90-day fact suppression), per-device rate limiter (3/24h), pure-Rust GF(2⁸) Shamir secret sharing, 2-of-3 social recovery, GDPR export + hard-delete. Gateway routes `/v1/recovery/*` + `/v1/compliance/*`. Flutter recovery setup + quiz screen + settings + forget-all + failure banner + app shell with pull-up memories/outreach/settings sheets. On-device AES-256-GCM E2EE wrapper + Presidio-shaped PII redaction regex pass. Sentry wiring gated on a compile-time DSN. [`docs/runbooks/incident-response.md`](docs/runbooks/incident-response.md) defines the P0-P3 ladder + 72h breach notification.

See [`docs/12-milestones.md`](docs/12-milestones.md) for the full M0–M7 roadmap with shipped/outstanding status per item.

## License

Proprietary. All rights reserved.
