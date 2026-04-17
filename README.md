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
- [`docs/adr/`](docs/adr/) — Architecture Decision Records

## Layout

```
app/        Flutter client (iOS + Android v1)
core/       Rust realtime/API core (Axum + ffi)
workers/    Go batch workers (ingest, scheduling)
infra/      Deployment (Fly.io / Terraform)
tools/      Dev scripts, codegen
docs/       Canonical docs + ADRs
```

## Status

**M0 — Foundations COMPLETE.** Cargo workspace, CI, docs, ADRs, and Flutter UI scaffold. M1 UI slice (`v0.1.0-m1-flutter`) delivered as part of foundations.

**Next: M1 — Voice Core & Cache Spine (5 weeks).** STT/TTS streaming, avatar with barge-in, cache L0–L4 online.

See [`docs/12-milestones.md`](docs/12-milestones.md) for full M0–M7 roadmap aligned with original plan.

## License

Proprietary. All rights reserved.
