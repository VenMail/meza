# 08 — Data Model

## Core entities

| Entity | Purpose | Notes |
|---|---|---|
| `user` | Owner of an account | Voice profile id, preferences, consent flags |
| `person` | Someone in the user's circle | Not necessarily a Mezaam user |
| `relationship` | Edge `user ↔ person` | Type, closeness score, cadence target |
| `memory` | Atomic unit: text/audio/image/moment | Append-only; redactions are tombstones |
| `moment` | Curated cluster of memories | A trip, a phase of life |
| `thread` | Mezaam conversation (user ↔ Meza) | Not a chat with a human |
| `nudge` | Scheduled or emergent prompt to the user | Emotion-framed, never metric-framed |
| `outreach` | Drafted / sent message to a `person` via a channel | With consent tag |
| `consent` | Per-person × per-channel × per-data-type | Revocable |
| `cache_entry` | L1/L2/L3 row | `memory_version`, `tags[]`, `ttl` |
| `intent_label` | Training data for BERT classifier | Anonymized, opt-in |

## Schema sketch (Postgres)

Exact DDL lives in `core/memory/migrations/` once M2 starts. This is the shape:

```sql
user (
  id uuid pk,
  phone_e164 text unique,
  voice_identity text check (voice_identity in ('A','B')),
  created_at timestamptz,
  deleted_at timestamptz
);

person (
  id uuid pk,
  owner_user_id uuid fk -> user.id,
  display_name_cipher bytea,       -- E2EE
  phone_e164_hash bytea,           -- hash for dedupe
  created_at timestamptz
);

relationship (
  user_id uuid, person_id uuid,
  kind text,                       -- 'family','friend','partner','colleague',...
  closeness real,                  -- 0..1
  cadence_days int,                -- target contact interval
  primary key (user_id, person_id)
);

memory (
  id uuid pk,
  owner_user_id uuid fk,
  person_ids uuid[],               -- graph edge convenience
  kind text,                       -- 'text','audio','image','moment'
  content_cipher bytea,            -- E2EE
  redacted_text_embedding vector(384),  -- pgvector, on redacted text only
  source text,                     -- 'chat','email','photo','user_said','import_wa'
  memory_version bigint,           -- monotonic per user
  created_at timestamptz,
  tombstoned_at timestamptz
);

cache_entry (
  id uuid pk,
  user_id uuid null,               -- null = L2 global
  layer text,                      -- 'L1','L2','L3','L4'
  key_hash bytea,
  embedding vector(384) null,
  response_cipher bytea,
  memory_version bigint null,
  tags text[],
  ttl_at timestamptz
);

-- Relationship graph via Apache AGE, queryable as a property graph.
```

## CRDT local cache

- On-device SQLite + `sqlite-vss`.
- Mergeable entries via Automerge (Rust) for offline-safe writes.
- Conflict resolution: last-writer-wins on scalar fields; set-union on tags; tombstone-wins on delete.

## Append-only memories

- Memories are never updated in place. Corrections create a new memory that references the original via `supersedes`.
- Redactions set `tombstoned_at`; content ciphertext is zeroed and keys purged after a grace period.

## Person identity & dedupe

- `person` is deduped per user via phone-hash + fuzzy name match.
- Cross-user linking (when the contact joins Mezaam) happens via phone-hash bridge with both users' consent — never automatic.

## Privacy invariants

- Server **never** sees plaintext `memory.content_cipher`, `person.display_name_cipher`, or `outreach.draft_cipher`.
- Embeddings are computed on-device over **redacted** text only.
- `memory_version` must be checked on every L3 cache read; mismatch = hard miss.
