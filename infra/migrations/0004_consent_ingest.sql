-- 0004_consent_ingest.sql
--
-- M3 — Ingest scaffolding. Owned by workers/ (Gmail, WA export, photos).
--
-- Design (docs/07-integrations.md, docs/05-privacy-security.md):
--   * Consent is per-person × per-channel × per-data-type. The grain is
--     finer than "user installed the app" on purpose.
--   * Every ingest batch carries a `consent_grant_id` it was authorized
--     under. If the user later revokes, downstream memories are tombstoned.
--   * Tokens (OAuth refresh tokens, WA export upload keys) are stored
--     encrypted with a per-user data-key, NEVER plaintext. This migration
--     defines the shape; the key-wrapping is application logic.
--   * NO message bodies here. Ingested content flows through the on-device
--     redaction pipeline and ends up in `memory.content_ciphertext`.

-- Consent grants.
--
-- `channel` is one of: 'gmail', 'wa_export', 'photo_library'. The column
-- is TEXT with a CHECK constraint rather than an enum because new channels
-- are added by migration, not by application deploy.
--
-- `data_types` is a JSONB array of short tags the client picked from a
-- fixed allowlist: ['subject_metadata', 'thread_summary', 'exif', 'scene_tags'].
-- The allowlist is enforced client-side and in the worker; the DB accepts
-- any JSONB array for forward compatibility.
CREATE TABLE IF NOT EXISTS consent_grant (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- Opaque person id the consent was granted about. May be NULL for
    -- user-wide consent (e.g. "import my photo library" with no specific
    -- contact). Workers treat NULL as "any person".
    person_id UUID,
    channel TEXT NOT NULL CHECK (channel IN ('gmail', 'wa_export', 'photo_library')),
    data_types JSONB NOT NULL DEFAULT '[]'::jsonb,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ,
    -- When the user ends a grant, downstream memories derived under it
    -- must be tombstoned. The worker sets `tombstone_started_at` as soon
    -- as it begins the purge, and `tombstone_completed_at` when done.
    tombstone_started_at TIMESTAMPTZ,
    tombstone_completed_at TIMESTAMPTZ,
    CONSTRAINT revoke_consistent CHECK (
        (revoked_at IS NULL AND tombstone_started_at IS NULL AND tombstone_completed_at IS NULL)
        OR revoked_at IS NOT NULL
    )
);

CREATE INDEX IF NOT EXISTS consent_grant_user_active_idx
    ON consent_grant (user_id)
    WHERE revoked_at IS NULL;

CREATE INDEX IF NOT EXISTS consent_grant_user_channel_person_idx
    ON consent_grant (user_id, channel, person_id);

-- Encrypted channel credentials. Row per (user, channel).
--
-- `token_ciphertext` wraps the OAuth refresh token (Gmail) or the WA
-- export upload key. The wrapping is done by the application using a
-- per-user data key held in KMS (M6); until then the column stores
-- ciphertext from the dev-only fallback wrapper. NEVER plaintext.
CREATE TABLE IF NOT EXISTS channel_credential (
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    channel TEXT NOT NULL CHECK (channel IN ('gmail', 'wa_export', 'photo_library')),
    token_ciphertext BYTEA NOT NULL,
    token_nonce BYTEA NOT NULL,
    -- Opaque provider-issued identifier (e.g. Gmail account email hash),
    -- stored as a ciphertext blob too — the server never sees the plaintext.
    account_hint_ciphertext BYTEA,
    account_hint_nonce BYTEA,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, channel),
    CONSTRAINT cred_nonce_size CHECK (octet_length(token_nonce) = 24)
);

-- Ingest batch state — one row per job a worker runs for a user.
--
-- Batches are the unit of progress and of compliance. Status values:
--   pending | running | succeeded | failed | cancelled | revoked
-- A batch that started under a grant which is later revoked transitions
-- to `revoked` and stops work; its outputs are then tombstoned.
CREATE TABLE IF NOT EXISTS ingest_batch (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    consent_grant_id UUID NOT NULL REFERENCES consent_grant(id) ON DELETE CASCADE,
    channel TEXT NOT NULL CHECK (channel IN ('gmail', 'wa_export', 'photo_library')),
    status TEXT NOT NULL CHECK (status IN (
        'pending', 'running', 'succeeded', 'failed', 'cancelled', 'revoked'
    )),
    -- Total items the worker expects to process; NULL if unknown (e.g.
    -- a Gmail label query with no upfront count).
    total_items BIGINT,
    -- Items the worker has successfully processed so far. Bumped by the
    -- worker; surfaced to the UI as a privacy-preserving progress bar.
    processed_items BIGINT NOT NULL DEFAULT 0,
    -- Opaque cursor the worker owns. Format is worker-specific JSON.
    cursor JSONB NOT NULL DEFAULT '{}'::jsonb,
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    error TEXT,
    CONSTRAINT batch_counts_nonneg CHECK (
        processed_items >= 0
        AND (total_items IS NULL OR total_items >= 0)
    )
);

CREATE INDEX IF NOT EXISTS ingest_batch_user_status_idx
    ON ingest_batch (user_id, status);

CREATE INDEX IF NOT EXISTS ingest_batch_grant_idx
    ON ingest_batch (consent_grant_id);

COMMENT ON TABLE consent_grant IS
    'Per-person × per-channel × per-data-type consent. Revocation starts '
    'a tombstone pass over all derived memories.';
COMMENT ON TABLE channel_credential IS
    'OAuth tokens / upload keys, always ciphertext. Server never sees plaintext.';
COMMENT ON TABLE ingest_batch IS
    'Unit of work + compliance for M3 ingest workers. Cancellable on revoke.';
