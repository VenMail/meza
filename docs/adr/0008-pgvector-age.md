# 0008 — Postgres 16 + pgvector + Apache AGE for the memory spine

- **Status:** Accepted
- **Date:** 2026-04-17
- **Deciders:** core

## Context

M2 ships the memory spine ([`../13-m2-scope.md`](../13-m2-scope.md)). Memories are both:

1. **Semantic** — embedding-nearest-neighbor retrieval against the user's past.
2. **Relational** — people and their closeness to each other (friend-of-friend, cadence, family ties).

We want a single boring storage tier that serves both, stays cheap on a free-tier product, and does not force us to maintain two parallel consistency stories.

Postgres 16 is already committed ([`../01-architecture.md`](../01-architecture.md)). `pgvector` gives HNSW/IVFFlat indexed nearest-neighbor search; Apache AGE adds openCypher-compatible graph queries over the same database. Both are Postgres extensions — no second datastore, no new ops surface.

## Decision

Postgres 16 is the single primary store for the memory spine. Extensions:

- **`pgvector`** (0.7+) for 384-dim embeddings from bge-small-en-v1.5 (see [ADR 0009](0009-embedder-bge-small.md)). HNSW indexes on `memory.embedding` and `moment.theme_embedding`.
- **Apache AGE** (1.5+) for the people graph. `person` and `relationship` live as AGE vertices/edges inside a graph named `mezaam_people`.
- **`pg_trgm`** for fuzzy display-name lookup (person search without sending the query to an LLM).

Embeddings are always computed on-device over **already-redacted** text ([ADR 0010](0010-ondevice-pii-redaction.md)) and shipped alongside the ciphertext. The server never sees plaintext.

## Consequences

### Positive
- One datastore, one backup story, one migration tool.
- AGE openCypher over the same transaction as the row that owns the ciphertext — no cross-store consistency bugs.
- Both extensions are permissively licensed and widely deployed.

### Negative / trade-offs
- AGE's query planner is young compared to native graph stores (Neo4j); at >10k edges/user we may need to materialize neighbor tables.
- HNSW index builds are memory-hungry; sharding by `user_id` becomes necessary past ~1M memories total.
- `pgvector` does not support server-side quantization yet; we pay for full 4-byte floats per dim.

### Neutral
- We will run Postgres on Fly.io managed instances in v1, moving to Hetzner in M7+ per the infra plan. No DB-level change required for that move.

## Alternatives considered

- **Neo4j for graph, Pinecone / Qdrant for vectors.** Rejected: two stores, two security audits, two backup strategies, higher $/DAU for a free product.
- **LanceDB or DuckDB-VSS client-side only.** Rejected for server-side retrieval: the server needs to index embeddings to keep the prefetch path fast; client-only means no prefetch for the user's first device session.
- **Weaviate.** Rejected: GPL-compatible but ops surface of its own, and we gain nothing over `pgvector` given we already commit to Postgres.
- **Defer graph until M4.** Rejected: we need the relationship edges during M2 retrieval ranking ("closeness-weighted top-k"), not just during outreach.

## Links

- Spec: [`../13-m2-scope.md`](../13-m2-scope.md)
- Architecture: [`../01-architecture.md`](../01-architecture.md)
- Related: [ADR 0004](0004-bert-semantic-cache.md), [ADR 0009](0009-embedder-bge-small.md)
