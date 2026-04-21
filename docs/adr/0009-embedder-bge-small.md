# 0009 — `bge-small-en-v1.5` as the default memory embedder

- **Status:** Accepted
- **Date:** 2026-04-17
- **Deciders:** core

## Context

The memory spine ([`../13-m2-scope.md`](../13-m2-scope.md)) needs an embedder that runs:

- On-device (iOS + Android) for the capture-side embed that accompanies the ciphertext.
- On-server (CPU-only) for the retrieval-side embed and L2/L3 cache lookups ([ADR 0004](0004-bert-semantic-cache.md)).

The same model must run both places so that client- and server-embedded vectors are comparable without a re-encode hop. Size and inference time matter: mid-tier Android (Pixel 6a class) is the floor.

Candidates considered:

| Model | Dim | Size (FP16) | CPU p50 / 128 tok | MTEB avg |
|---|---|---|---|---|
| `bge-small-en-v1.5` | 384 | ~34 MB | ~14 ms | 62.2 |
| `e5-small-v2` | 384 | ~34 MB | ~15 ms | 61.5 |
| `all-MiniLM-L6-v2` | 384 | ~23 MB | ~10 ms | 56.5 |
| `bge-base-en-v1.5` | 768 | ~110 MB | ~38 ms | 63.6 |
| `nomic-embed-text-v1.5` | 768 | ~140 MB | ~50 ms | 62.4 |

## Decision

Default embedder is **`bge-small-en-v1.5`** (BAAI/bge-small-en-v1.5, MIT license). Same weights on client and server. Quantized INT8 on client (ONNX Runtime Mobile), FP32 on server (ORT CPU).

Vectors are 384-dim, L2-normalized at emit time; cosine ≡ dot product in the DB, letting us use pgvector's dot-product operator for minor speed savings.

All stored memory rows include `embedding_model_version = "bge-small-en-v1.5-int8"` so a future upgrade can be detected and dual-written during the rolling migration window.

## Consequences

### Positive
- Best MTEB quality in the "small + CPU-fast" bracket.
- 384 dims = half the storage and HNSW build time of 768-dim alternatives.
- MIT-licensed, no attribution burden.
- Same model on both ends means no semantic drift between capture and retrieval.

### Negative / trade-offs
- English-only. Non-English users in M5+ will pay a recall penalty until we cut over to a multilingual variant.
- INT8 quantization loses ~1% MTEB vs FP32 — acceptable for conversational retrieval but tracked as a known cliff for long-form memory search in M5.

### Neutral
- ONNX Runtime Mobile adds ~8 MB to the client bundle. Under the 50 MB dependency threshold; no separate ADR required per [`../adr/README.md`](README.md).

## Alternatives considered

- **`all-MiniLM-L6-v2`.** Smaller and faster but ~6 points lower on MTEB — meaningful degradation on the "did this paraphrase match" case. Rejected.
- **`bge-base-en-v1.5`.** Slightly higher quality but 3× the size and 3× the client inference cost. Rejected for the floor device.
- **Proprietary API embeddings (OpenAI `text-embedding-3-small`).** Rejected: every capture would need to leave the device for embedding, breaking the on-device redaction invariant ([ADR 0010](0010-ondevice-pii-redaction.md)) and adding a $/DAU line item.
- **Training our own distilled embedder.** Rejected for v1: MTEB margin doesn't justify the eval pipeline we'd need to maintain.

## Links

- Spec: [`../13-m2-scope.md`](../13-m2-scope.md)
- Cache: [`../02-cache-architecture.md`](../02-cache-architecture.md)
- Related: [ADR 0004](0004-bert-semantic-cache.md), [ADR 0008](0008-pgvector-age.md), [ADR 0010](0010-ondevice-pii-redaction.md)
