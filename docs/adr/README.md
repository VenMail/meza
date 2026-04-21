# Architecture Decision Records (ADRs)

Every architectural decision in Mezaam is recorded here. ADRs are immutable once merged; to supersede one, write a new ADR that references the prior by number.

## When an ADR is required

- Adding or removing a third-party provider (LLM, STT, TTS, DB, vendor).
- Adding a dependency larger than 50 MB.
- Changing anything in `core/router/`, `core/cache/`, `workers/outreach/`.
- Changing a number in [`../06-cost-budgets.md`](../06-cost-budgets.md).
- Deviating from any non-goal in [`../10-non-goals.md`](../10-non-goals.md).
- Introducing a new architectural pattern or cross-cutting concern.

## Process

1. Copy `_template.md` to `NNNN-short-title.md` (next unused number).
2. Fill all sections. Be honest about alternatives considered.
3. Link to the ADR from the code change in your PR description.
4. CI (`.github/workflows/docs.yml`) will fail if a qualifying code change lacks an ADR.

## Status values

- **Proposed** — under discussion, not yet merged.
- **Accepted** — merged, in force.
- **Superseded by NNNN** — replaced; see referenced ADR.
- **Deprecated** — no longer applies but retained for history.

## Index

- [0001 — Flutter as the client framework](0001-flutter.md)
- [0002 — Rust core + Go workers split](0002-rust-core-go-workers.md)
- [0003 — Groq/Cerebras as default cloud LLM](0003-groq-cerebras-default.md)
- [0004 — BERT-powered multi-layer semantic cache](0004-bert-semantic-cache.md)
- [0005 — Cloud-default LLM; on-device post-v1](0005-cloud-default-ondevice-later.md)
- [0006 — Memory-quiz recovery (no seed phrase)](0006-memory-quiz-recovery.md)
- [0007 — Two curated voice identities](0007-two-voice-identities.md)
- [0008 — Postgres 16 + pgvector + Apache AGE for the memory spine](0008-pgvector-age.md)
- [0009 — `bge-small-en-v1.5` as the default memory embedder](0009-embedder-bge-small.md)
- [0010 — On-device PII redaction: Presidio patterns + distilled BERT NER](0010-ondevice-pii-redaction.md)
- [0011 — Automerge-RS for the local CRDT memory cache](0011-automerge-crdt.md)
