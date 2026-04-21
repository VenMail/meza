# 13 — M2 Scope: Memory Spine

> Deep scope for milestone **M2 — Memory Spine**. Complements the
> roadmap entry in [`12-milestones.md`](12-milestones.md) with the
> contracts, crate layout, invariants, and fitness functions the M2 PRs
> will be measured against.
> Binding, like any doc in this directory. Changes require an ADR.

**Goal:** the router has something worth caching. At the end of M2, Meza can
capture a memory, redact it on-device, embed it, store it, retrieve it
against a natural-language query, and use the retrieved snippets to shape
the next turn's reply — all without violating the E2EE promise in
[`05-privacy-security.md`](05-privacy-security.md) or the cost envelope in
[`06-cost-budgets.md`](06-cost-budgets.md).

M2 is **text-only** end-to-end. Voice I/O is M1's concern; integrations are
M3's; outreach is M4's. This milestone is the missing middle.

---

## 0. Non-goals for M2

These belong to other milestones — do **not** expand scope:

- Real STT/TTS wiring, barge-in, WebRTC audio — M1 finishes these.
- Gmail ingest, WA chat import, photo ingest — M3.
- WhatsApp Cloud API outbound, person graph, closeness scoring — M4.
- Memory-quiz recovery UX — M6.
- On-device LLM inference — post-v1 (ADR 0005).

If a proposed change would reach into any of these, stop and open an ADR.

---

## 1. What ships in M2

### 1.1 `core/memory/` — Rust crate

Canonical server-side memory service. Owns pgvector + Apache AGE (see
[ADR 0008](adr/0008-pgvector-age.md)). Exposes three traits the rest of the
system can rely on:

```rust
#[async_trait]
pub trait MemoryStore {
    async fn capture(&self, user: UserId, note: MemoryNote) -> Result<MemoryId>;
    async fn retrieve(&self, user: UserId, q: &RetrievalQuery) -> Result<Vec<MemorySnippet>>;
    async fn forget(&self, user: UserId, scope: ForgetScope) -> Result<ForgetReceipt>;
}

#[async_trait]
pub trait Embedder {
    async fn embed(&self, texts: &[&str]) -> Result<Vec<Embedding>>;
}

#[async_trait]
pub trait PeopleGraph {
    async fn link(&self, user: UserId, edge: PersonEdge) -> Result<()>;
    async fn neighbors(&self, user: UserId, person: PersonId, hops: u8)
        -> Result<Vec<PersonId>>;
}
```

- `MemoryNote` is **already-redacted plaintext** by the time it reaches the
  service; redaction happens on-device (§1.3).
- Server stores **ciphertext + embedding + minimal metadata**. Never
  plaintext. Embeddings are computed over redacted plaintext on-device and
  travel with the ciphertext.
- `forget()` is synchronous and returns a receipt the UI can surface:
  number of memory rows, cache rows, and embeddings purged. Principle:
  "'forget' is first-class."

### 1.2 `core/companion/` — Rust crate

Owns retrieval-augmented prompt assembly. Calls `MemoryStore::retrieve`
before ever invoking a router turn, and passes the retrieved snippets plus
the user's raw text to the router.

- Retrieval budget: top-k ≤ 6 snippets, total ≤ 1,200 tokens after
  trimming. Aggressive context trimming per v2 plan §5.
- Tool use (v1): read-only memory tools + `draft_outreach` stub (wired in
  M4). Deep model can call these; fast model cannot.
- Companion is **not** a web service — it is a library the gateway mounts.

### 1.3 On-device redaction pipeline (Flutter + Rust FFI)

All redaction happens **before** anything leaves the device. See
[ADR 0010](adr/0010-ondevice-pii-redaction.md).

- Pipeline: raw text → `presidio-lite` pattern pass → small BERT NER (bundled
  quantized) → redacted text + span map.
- Span map is kept on-device so the user can see what was redacted and
  approve exceptions (sparingly). Never uploaded.
- Implemented in Rust so iOS and Android share the implementation;
  exposed to Flutter via `flutter_rust_bridge`.
- Budget: p95 < 40ms for a 500-char turn on mid-tier Android (Pixel 6a
  class).

### 1.4 Local CRDT cache (Flutter)

Automerge-RS via FFI. See [ADR 0011](adr/0011-automerge-crdt.md).

- Stores the user's memory index locally so the companion works offline
  for previously-seen people/memories.
- Merges on reconnect without server arbitration. User is the authority.
- Size cap: 200 MB default; soft-evict oldest low-score memories when the
  cap is reached (never the embeddings — only the content ciphertext,
  re-hydrated from server on demand).

### 1.5 Speculative prefetch

Land the prefetch path defined in
[`02-cache-architecture.md`](02-cache-architecture.md):

- During user pauses (400–900ms), the router asks memory for top-k neighbors
  and **prefetches at low priority**.
- Caps from the spec: **2/turn, 60/user/day**, cancel on user speech.
- Implemented as a `PrefetchScheduler` in `core/router/`; metrics exposed
  as `prefetch.hit_rate` and `prefetch.waste_tokens`.

### 1.6 Data model additions

Extends [`08-data-model.md`](08-data-model.md):

- `memory(id, user_id, ciphertext, embedding vector(384), labels jsonb, created_at, memory_version)`
- `moment(id, user_id, member_memory_ids uuid[], theme_embedding vector(384))`
- `person(id, user_id, display_handle text, closeness_score real, cadence_days int)`
- `relationship(src_person, dst_person, kind, strength)` — Apache AGE edges
- `memory_tombstone(id, user_id, at, reason)` — for forget receipts

Migrations live in `infra/migrations/` (created by M2 PR).

---

## 2. Fitness functions M2 must pass

Before M2 merges:

| Function | Target | Enforcement |
|---|---|---|
| Memory round-trip (capture → retrieve) | p95 < 60ms in dev | `tools/perf/memory.rs` bench |
| Retrieval recall@6 on seed set | ≥ 0.85 | `tools/evals/retrieval.py` |
| Redaction p95 | < 40ms / 500 chars | `app/test/redaction_bench_test.dart` |
| Prefetch hit rate | ≥ 20% once L3 is warm | OTel dashboard; alert below 15% |
| Forget synchronous purge | ≤ 300ms for a 1,000-memory user | bench |
| Plaintext at rest on server | 0 bytes | static check in CI (greps for `plaintext_memory`) |

---

## 3. Risks specific to M2

- **Redaction false negatives.** A name that slips through the NER ends
  up in ciphertext-wrapped form on the server (still private) and in the
  embedding (searchable in plain space by whoever holds the shard).
  Mitigation: two-pass redaction (regex + NER), on-device user-approved
  allowlist, and `embed_over_redacted_only = true` invariant in
  `MemoryStore::capture`.
- **CRDT conflict storms.** If two devices capture conflicting edits to
  the same memory, Automerge merges without arbitration but the resulting
  text may be nonsense. Mitigation: memories are append-only at the text
  level; edits happen via new `memory` rows that reference the old one
  via `superseded_by`.
- **Embedding drift.** Upgrading the embedder invalidates all stored
  vectors. Mitigation: `memory.embedding_model_version` column; dual-write
  across a rolling window when upgrading.
- **Prefetch cost blowout.** Mitigation: caps baked into the scheduler,
  not into calling code.

---

## 4. What this unlocks

- **M3** can drop Gmail / WA export embeddings into the same pipeline
  without inventing a second memory surface.
- **M4** outreach drafts can retrieve from the real memory store instead
  of the mock.
- The L3 user-scoped cache finally has a `memory_version` to validate
  against — M1's L3 is a no-op stub precisely because M2 provides this.

---

## 5. Related ADRs

- [0008 — pgvector + Apache AGE](adr/0008-pgvector-age.md)
- [0009 — bge-small-en-v1.5 embedder](adr/0009-embedder-bge-small.md)
- [0010 — On-device PII redaction (Presidio + small BERT NER)](adr/0010-ondevice-pii-redaction.md)
- [0011 — Automerge-RS for local CRDT cache](adr/0011-automerge-crdt.md)

## 6. Open questions

- **Embedder distilled variant.** `bge-small-en-v1.5` is the default; we may
  swap to a multilingual variant for non-English speakers in M5 once we
  have real usage data.
- **AGE vs a dedicated graph store.** Keeping relationships in Postgres
  via AGE avoids a second datastore; if query latency degrades past 50ms
  p95 at 10k edges/user, revisit with a new ADR.
- **Forget receipt granularity.** Should the UI show "12 memories, 34
  embeddings, 5 cache rows" or just "gone."? Brief voice (§14) pushes
  toward the latter; debate deferred to M5 field tests.
