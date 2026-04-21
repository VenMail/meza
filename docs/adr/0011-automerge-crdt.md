# 0011 — Automerge-RS for the local CRDT memory cache

- **Status:** Accepted
- **Date:** 2026-04-17
- **Deciders:** core

## Context

M2 ([`../13-m2-scope.md`](../13-m2-scope.md)) ships a local-first memory cache so the companion works offline for previously-seen people and memories, and so a user with two devices can capture on either without a round-trip to the server arbitrating order.

The shape of writes is:

- **Memories** — append-only at the text level (edits produce new rows referencing the old via `superseded_by`).
- **Person metadata** — display handle, closeness override, forget markers — small maps that benefit from last-write-wins semantics per key.
- **Cache indices** — per-user "what embeddings do I have locally" — set semantics.

## Decision

Use **Automerge-RS** (`automerge` crate, 0.5+) for the on-device memory cache. Flutter reaches it via `flutter_rust_bridge`. Document layout:

- One Automerge document per user.
- Top-level keys: `memories` (map keyed by `memory_id`), `people` (map keyed by `person_id`), `local_index` (set of `memory_id`).
- Memory values are opaque ciphertext + embedding bytes; Automerge never sees plaintext.

Sync model: the client periodically pushes the Automerge change log to the server, which forwards to the user's other devices. The server does **not** arbitrate — it is a relay. Conflict resolution happens via Automerge's merge.

## Consequences

### Positive
- Deterministic, automatic merges for the ~95% of cases where devices are just adding new memories.
- Works fully offline — the companion has read access to everything ever captured on this device even without network.
- Rust-native implementation shares with `core/memory/` for ergonomic FFI.

### Negative / trade-offs
- Automerge documents grow monotonically until compacted. We will need a compaction job (per-user, per-week) that preserves the log depth needed for pending sync.
- CRDT on text fields can produce garbled merges if both devices edit the same line. Mitigated by the append-only-at-text-level invariant in §1.4 of [`../13-m2-scope.md`](../13-m2-scope.md).
- Bundle adds ~2 MB for the Rust library + Dart bindings. Trivial under the 50 MB threshold.

### Neutral
- License: MIT. No attribution burden.

## Alternatives considered

- **Yjs (yrs Rust port).** Comparable CRDT story; rejected because Automerge's document model is a better fit for our map-of-maps shape, while Yjs shines for shared rich text (which we don't have).
- **No CRDT, last-writer-wins with vector clocks.** Rejected: multi-device users would see lost captures in the offline case.
- **SQLite with custom sync.** Rejected: we would be re-implementing Automerge poorly.
- **Defer local-first to post-v1.** Rejected: offline companion is a pillar-adjacent promise ("Meza is *here*"), not a v2 nicety.

## Links

- Spec: [`../13-m2-scope.md`](../13-m2-scope.md)
- Architecture: [`../01-architecture.md`](../01-architecture.md)
- Related: [ADR 0008](0008-pgvector-age.md), [ADR 0010](0010-ondevice-pii-redaction.md)
