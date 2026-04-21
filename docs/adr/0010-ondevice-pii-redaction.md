# 0010 — On-device PII redaction: Presidio patterns + distilled BERT NER

- **Status:** Accepted
- **Date:** 2026-04-17
- **Deciders:** core

## Context

[`../05-privacy-security.md`](../05-privacy-security.md) and the memory thesis commit us to: *embeddings are computed on-device over redacted text only — plaintext never leaves the device except as user-encrypted ciphertext*. M2 is the milestone that actually has to enforce this.

The pipeline needs to:

1. Run on iOS and Android in < 40ms p95 for a 500-character turn (mid-tier Android floor).
2. Catch names of the user's own people (high-value for misuse) with recall > 0.95.
3. Catch phone numbers, emails, street addresses, government IDs with recall ≈ 1.0.
4. Stay maintainable by a team that does not want to own a custom NER retraining loop.

## Decision

Two-pass on-device redaction, implemented in Rust and exposed via `flutter_rust_bridge`:

1. **Pattern pass** — a Rust port of Microsoft Presidio's "recognizers":
   phone numbers, emails, URLs, credit-card / IBAN, IPs, most government
   ID formats (MRZ, SSN, NIN, BVN, etc.). Regex + checksum where
   applicable.
2. **NER pass** — a quantized distilled BERT (`distilbert-base-cased-ner`
   ONNX INT8, ~45 MB) running on ONNX Runtime Mobile. Identifies PERSON,
   LOCATION, ORG spans not caught by patterns.

Both passes produce `RedactionSpan`s that the caller merges and applies.
The span map stays on-device so the user can review what was redacted and
approve exceptions (sparingly — the approval itself is stored locally
and never uploaded).

`MemoryStore::capture` on the server rejects any note whose embedding was
computed over non-redacted text; the client marks embeddings with a
`redacted = true` bit signed by the client key.

## Consequences

### Positive
- No PII leaves the device. Embeddings are over redacted text; ciphertext is opaque.
- Presidio patterns are battle-tested and updated independently of the NER model.
- Two-pass design means a model-layer false negative is often caught by a pattern, and vice versa.

### Negative / trade-offs
- Bundle size grows by ~45 MB (quantized NER). Under the 50 MB dependency threshold but on the edge — if a future model bump pushes us past 50 MB we must open a new ADR.
- Distilled NER loses ~3 F1 points vs base BERT on edge-case names. Mitigated by the user review affordance.
- Pattern false positives ("24-char reference code" looking like a credit card) will desensitize users; mitigation is to keep the user-visible redaction review opt-in, not forced.

### Neutral
- The NER model is cached in the app bundle, not downloaded, so privacy-mode users see no network traffic at capture time.

## Alternatives considered

- **Server-side redaction.** Rejected: defeats the on-device invariant and makes Meza another "we promise" app instead of a "we prove" app ([brief §10](../11-ui-ux-brief.md)).
- **LLM-based redaction.** Rejected: latency, cost, and the exact cloud round-trip we are trying to avoid.
- **Regex-only.** Rejected: misses names not in a pattern catalog, which is the highest-value PII in a companion product.
- **Train a custom NER.** Rejected for v1: maintenance cost too high for the marginal recall gain over distilbert-base-cased-ner.

## Links

- Spec: [`../13-m2-scope.md`](../13-m2-scope.md)
- Privacy: [`../05-privacy-security.md`](../05-privacy-security.md)
- Related: [ADR 0009](0009-embedder-bge-small.md), [ADR 0011](0011-automerge-crdt.md)
