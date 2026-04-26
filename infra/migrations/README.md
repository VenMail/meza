# infra/migrations

SQL migrations for Mezaam's Postgres 16 primary store.

## Philosophy

- **Forward-only.** We never write `DOWN` migrations. Every change is a new
  numbered file. Rollback is "new migration that undoes the change," not
  `migrate:down`.
- **One datastore.** `pgvector` for embeddings and Apache AGE for the
  people graph live side-by-side in the same database ([ADR 0008](../../docs/adr/0008-pgvector-age.md)).
- **Server sees ciphertext only.** Every `content_ciphertext` column is
  opaque bytes. Embeddings are computed on-device over redacted plaintext
  ([ADR 0010](../../docs/adr/0010-ondevice-pii-redaction.md)); the server
  only sorts by them.
- **No plaintext columns, ever.** CI greps the migration tree for the
  forbidden identifier `plaintext_memory`.

## Running locally

```bash
# Requires Postgres 16 with pgvector 0.7+ and age 1.5+ extensions.
psql "$DATABASE_URL" -f infra/migrations/0001_init_extensions.sql
psql "$DATABASE_URL" -f infra/migrations/0002_memory_spine.sql
psql "$DATABASE_URL" -f infra/migrations/0003_people_graph.sql
psql "$DATABASE_URL" -f infra/migrations/0004_consent_ingest.sql
psql "$DATABASE_URL" -f infra/migrations/0005_relationships_outreach.sql
```

A `tools/dev-db-up.sh` helper lands alongside the first real provider
integration; until then, these files are the spec.

## Extension prerequisites

| Extension  | Min version | Purpose                                    |
|------------|-------------|--------------------------------------------|
| `pgvector` | 0.7         | 384-dim HNSW index for bge-small           |
| `age`      | 1.5         | Apache AGE graph for the people graph      |
| `pg_trgm`  | 1.6         | Fuzzy display-name lookup (trigram index)  |
| `pgcrypto` | built-in    | `gen_random_uuid()` for surrogate keys     |

## Index sizing notes

- HNSW index on `memory.embedding` uses `m=16, ef_construction=64` (pgvector
  defaults). We revisit at >1M rows per user — see ADR 0008 §Consequences.
- The trigram index on `person.display_handle_ciphertext` is not useful
  (ciphertext is random), so name-fuzzy search happens on-device. The
  column lives on the server only for completeness.
