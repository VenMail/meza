-- 0002_memory_spine.sql
--
-- The memory spine tables (docs/08-data-model.md, docs/13-m2-scope.md §1.6).
--
-- Invariants baked into the schema itself:
--   * Every memory row carries ciphertext, never plaintext. The ONLY place
--     plaintext exists server-side is in short-TTL session enclaves for
--     decryption on behalf of the user — never a column.
--   * Every memory carries an embedding_model_version so rolling embedder
--     upgrades can dual-write across a window (ADR 0009, risks in §3 of
--     docs/13-m2-scope.md).
--   * A memory_version counter exists per user, bumped on capture and on
--     forget. This drives L3 cache invalidation (docs/02-cache-architecture.md).
--   * Forget receipts are written to memory_tombstone so replays / reruns
--     from backup cannot resurrect deleted content silently.

-- Users — opaque surrogate keys. No PII columns; the email/phone used for
-- OTP lives in a separate `user_auth` table not in this migration (auth
-- rework is M6).
CREATE TABLE IF NOT EXISTS "user" (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Monotonic counter bumped on every capture and forget. Clients read
    -- this to key L3 lookups; a bump invalidates the user's L3 rows.
    memory_version BIGINT NOT NULL DEFAULT 0
);

-- Core memory row. `content_ciphertext` is opaque XChaCha20-Poly1305
-- output wrapped with the user's master key held in Secure Enclave /
-- Android Keystore. `embedding` is bge-small-en-v1.5 over the REDACTED
-- plaintext (ADR 0010).
CREATE TABLE IF NOT EXISTS memory (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,

    -- Ciphertext + nonce. 24-byte XChaCha20-Poly1305 nonce.
    content_ciphertext BYTEA NOT NULL,
    content_nonce BYTEA NOT NULL,
    CONSTRAINT memory_ciphertext_nonempty CHECK (octet_length(content_ciphertext) >= 17),
    CONSTRAINT memory_nonce_size CHECK (octet_length(content_nonce) = 24),

    -- Embedding of the redacted plaintext. L2-normalized.
    embedding VECTOR(384) NOT NULL,
    embedding_model_version TEXT NOT NULL,

    -- Non-PII labels (e.g. "trip", "birthday"). Client allowlist-gated.
    labels JSONB NOT NULL DEFAULT '[]'::jsonb,

    -- Edits happen via a new row; the old row's superseded_by points here.
    superseded_by UUID REFERENCES memory(id) ON DELETE SET NULL,

    -- Auditing timestamps.
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),

    -- Memory version this row was CAPTURED AT. Used to compare against
    -- the user's current counter on L3 lookups.
    memory_version BIGINT NOT NULL
);

CREATE INDEX IF NOT EXISTS memory_user_created_idx
    ON memory (user_id, created_at DESC);

CREATE INDEX IF NOT EXISTS memory_labels_gin_idx
    ON memory USING GIN (labels);

-- HNSW index for nearest-neighbor retrieval. Cosine distance because our
-- embeddings are L2-normalized (bge-small-en-v1.5 — ADR 0009).
CREATE INDEX IF NOT EXISTS memory_embedding_hnsw_idx
    ON memory USING hnsw (embedding vector_cosine_ops)
    WITH (m = 16, ef_construction = 64);

-- Moments group a small set of related memories under a shared theme
-- (e.g. "our trip to Lagos"). theme_embedding is the centroid of the
-- member memories' embeddings. Used by surfacing / resurfacing logic
-- in M5; schema lands here so M3 ingest can populate it directly.
CREATE TABLE IF NOT EXISTS moment (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    member_memory_ids UUID[] NOT NULL,
    theme_embedding VECTOR(384),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS moment_user_idx ON moment (user_id);

-- Tombstone — a log of forget operations. Survives memory row deletion so
-- that a restored-from-backup row can be detected and re-purged, and so
-- the cost harness can reason about post-forget cache holds. Carries NO
-- information about what the forgotten memory was.
CREATE TABLE IF NOT EXISTS memory_tombstone (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- The original memory.id, retained so re-imports of backups can
    -- detect a match and purge without ever decrypting anything.
    memory_id UUID NOT NULL,
    -- Coarse reason tag, not free text. One of: 'user', 'scope', 'compliance'.
    reason TEXT NOT NULL CHECK (reason IN ('user', 'scope', 'compliance')),
    at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS memory_tombstone_user_at_idx
    ON memory_tombstone (user_id, at DESC);
CREATE INDEX IF NOT EXISTS memory_tombstone_memory_idx
    ON memory_tombstone (memory_id);

-- Function: bump the user's memory_version. Called by the application on
-- every capture and by the forget path. Kept as a SQL function (not a
-- trigger) so the application can also emit a Redis pub/sub message in
-- the same transaction — triggers are awkward to coordinate with
-- application-level invalidation.
CREATE OR REPLACE FUNCTION bump_memory_version(p_user UUID)
RETURNS BIGINT
LANGUAGE plpgsql
AS $$
DECLARE
    v BIGINT;
BEGIN
    UPDATE "user"
    SET memory_version = memory_version + 1
    WHERE id = p_user
    RETURNING memory_version INTO v;
    RETURN v;
END;
$$;

COMMENT ON COLUMN memory.content_ciphertext IS
    'Opaque XChaCha20-Poly1305 ciphertext. Never plaintext. See ADR 0010.';
COMMENT ON COLUMN memory.embedding IS
    'bge-small-en-v1.5 embedding over ON-DEVICE REDACTED plaintext. L2-normalized.';
