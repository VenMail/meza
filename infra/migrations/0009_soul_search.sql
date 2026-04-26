-- Migration 0009: soul profile table + full-text / trigram / vector search index
-- Requires: pg_trgm (0001), pgvector (0001), uuid-ossp (0001)
-- Applied after: 0008_mailmap

-- ── Soul profile ─────────────────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS soul_profile (
    id              uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         uuid        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id      uuid        NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    -- Full SoulProfile serialised as JSONB (matches core/mailmap/src/soul.rs).
    profile         jsonb       NOT NULL DEFAULT '{}',
    version         integer     NOT NULL DEFAULT 1,
    -- Monotonically increasing per (user_id, account_id); used by clients to
    -- detect staleness without fetching the full payload.
    refreshed_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, account_id)
);

CREATE INDEX IF NOT EXISTS soul_profile_user_idx ON soul_profile(user_id);
CREATE INDEX IF NOT EXISTS soul_profile_account_idx ON soul_profile(account_id);

-- ── Search index ──────────────────────────────────────────────────────────────
-- One row per thread, per account. Updated on every new-mail event via the
-- Venmail worker (upsert on thread_id + account_id).

CREATE TABLE IF NOT EXISTS search_index (
    id                  uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id             uuid        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id          uuid        NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    thread_id           text        NOT NULL,
    -- Redacted subject summary (≤ 80 chars, same as PendingThread.subject_summary).
    subject_summary     text        NOT NULL DEFAULT '',
    from_domain         text        NOT NULL DEFAULT '',
    counterparty_label  text,
    -- Full-text search: GIN index on tsvector pre-computed at ingest time.
    -- Re-computed on subject_summary changes via a trigger below.
    subject_fts         tsvector    GENERATED ALWAYS AS (
                            to_tsvector('english', subject_summary)
                        ) STORED,
    -- Semantic embedding (BGE-small-en-v1.5, 384 dims).
    -- Set to NULL until the embedder worker processes this row.
    summary_embedding   vector(384),
    -- Unix seconds of the most recent message in this thread.
    latest_at_unix      bigint      NOT NULL DEFAULT 0,
    UNIQUE (account_id, thread_id)
);

-- Full-text: GIN on tsvector column.
CREATE INDEX IF NOT EXISTS search_idx_fts
    ON search_index USING gin(subject_fts);

-- Trigram: GIN on raw text for similarity() / LIKE queries (pg_trgm).
CREATE INDEX IF NOT EXISTS search_idx_trgm
    ON search_index USING gin(subject_summary gin_trgm_ops);

-- Semantic: HNSW index on embedding column (pgvector).
-- ef_construction=128, m=16 — good balance of build cost vs recall.
CREATE INDEX IF NOT EXISTS search_idx_hnsw
    ON search_index USING hnsw(summary_embedding vector_cosine_ops)
    WITH (m = 16, ef_construction = 128);

-- Ownership filter (always filtered per user first).
CREATE INDEX IF NOT EXISTS search_idx_user ON search_index(user_id);
CREATE INDEX IF NOT EXISTS search_idx_account ON search_index(account_id);

-- ── Row-level security ────────────────────────────────────────────────────────

ALTER TABLE soul_profile ENABLE ROW LEVEL SECURITY;
ALTER TABLE search_index ENABLE ROW LEVEL SECURITY;

CREATE POLICY soul_profile_owner ON soul_profile
    USING (user_id = current_setting('mezaam.user_id')::uuid);

CREATE POLICY search_index_owner ON search_index
    USING (user_id = current_setting('mezaam.user_id')::uuid);

GRANT SELECT, INSERT, UPDATE, DELETE
    ON soul_profile, search_index TO mezaam_app;
