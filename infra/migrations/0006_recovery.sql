-- 0006_recovery.sql
--
-- M6 — Memory-quiz recovery + social recovery + GDPR compliance.
--
-- Design invariants (docs/adr/0006 + docs/05-privacy-security.md):
--
--   * The server NEVER holds a usable copy of the master key. The
--     `server_shard` row holds exactly one Shamir shard out of three;
--     device shard + social-recovery shard live off-server.
--   * Shard release requires OTP + device attestation + quiz pass, OR
--     2-of-3 social-recovery attestations. The application enforces
--     these; the schema just stores state.
--   * Rate limiting is per-device (not per-user) so one compromised
--     device doesn't burn the whole user's budget.
--   * Trustee records carry NO contact info. The channel tag
--     ('sms'/'whatsapp'/'email') is all the server sees; the actual
--     phone / address lives in the user's on-device address book.
--   * A hard-delete purge removes every row here except
--     `gdpr_deletion_ledger` — that row is the audit of the purge itself.

-- ---------------------------------------------------------------------
-- server_shard
-- ---------------------------------------------------------------------
-- Exactly one row per user. The shard is one of three Shamir shares of
-- the user's master key. Reconstruction requires THIS shard plus the
-- device shard (held on the user's primary device) OR the social-
-- recovery shard (reconstructed from 2-of-3 trustee attestations).
--
-- `shard_bytes` is the raw shard output from `core/recovery/src/shamir.rs`
-- (33 bytes: 1 byte x-coordinate + 32 bytes y-coordinate). It is NOT
-- a key. Holding this row by itself recovers nothing.
CREATE TABLE IF NOT EXISTS server_shard (
    user_id UUID PRIMARY KEY REFERENCES "user"(id) ON DELETE CASCADE,
    shard_bytes BYTEA NOT NULL CHECK (octet_length(shard_bytes) = 33),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Provenance: was this shard generated at enrollment time or
    -- re-wrapped after a successful recovery?
    provenance TEXT NOT NULL DEFAULT 'enrollment' CHECK (
        provenance IN ('enrollment', 'rewrap_after_recovery')
    )
);

COMMENT ON TABLE server_shard IS
    'One Shamir shard per user. The master key is NEVER reconstructable from this row alone.';

-- ---------------------------------------------------------------------
-- recovery_attempt
-- ---------------------------------------------------------------------
-- Every quiz attempt, pass or fail. Rate limit decisions key on
-- (user_id, device_id, recorded_at) within the 24h window.
CREATE TABLE IF NOT EXISTS recovery_attempt (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    device_id UUID NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('pass', 'fail')),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS recovery_attempt_user_device_at_idx
    ON recovery_attempt (user_id, device_id, recorded_at DESC);

-- ---------------------------------------------------------------------
-- recovery_lockout
-- ---------------------------------------------------------------------
-- Sparse — only rows for actively locked-out devices. Cleared on
-- successful quiz pass OR on explicit admin unlock.
CREATE TABLE IF NOT EXISTS recovery_lockout (
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    device_id UUID NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('window_cap', 'manual_lock')),
    until_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (user_id, device_id)
);

CREATE INDEX IF NOT EXISTS recovery_lockout_until_idx
    ON recovery_lockout (until_at);

-- ---------------------------------------------------------------------
-- recovery_trustee
-- ---------------------------------------------------------------------
-- Social recovery trustees. At least 3 for the 2-of-3 threshold.
-- CHANNEL is the class of out-of-band transport; the address lives
-- on the user's device.
CREATE TABLE IF NOT EXISTS recovery_trustee (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    channel TEXT NOT NULL CHECK (channel IN ('sms', 'whatsapp', 'email')),
    designated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS recovery_trustee_user_active_idx
    ON recovery_trustee (user_id)
    WHERE revoked_at IS NULL;

-- ---------------------------------------------------------------------
-- recovery_attestation
-- ---------------------------------------------------------------------
-- In-progress 2-of-3 attestation flow. Expires after 7 days.
CREATE TABLE IF NOT EXISTS recovery_attestation (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    opened_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    completed_at TIMESTAMPTZ,
    CONSTRAINT recovery_attestation_window CHECK (expires_at > opened_at)
);

CREATE TABLE IF NOT EXISTS recovery_attestation_vote (
    attestation_id UUID NOT NULL REFERENCES recovery_attestation(id) ON DELETE CASCADE,
    trustee_id UUID NOT NULL REFERENCES recovery_trustee(id) ON DELETE CASCADE,
    attested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (attestation_id, trustee_id)
);

CREATE INDEX IF NOT EXISTS recovery_attestation_user_idx
    ON recovery_attestation (user_id, opened_at DESC);

-- ---------------------------------------------------------------------
-- quiz_fact_usage
-- ---------------------------------------------------------------------
-- Tracks which memory facts have been used in recovery quizzes so we
-- can suppress them for 90 days. No plaintext of the fact itself —
-- just the memory id and the quiz that used it.
CREATE TABLE IF NOT EXISTS quiz_fact_usage (
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    memory_id UUID NOT NULL,
    used_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, memory_id, used_at)
);

CREATE INDEX IF NOT EXISTS quiz_fact_usage_recent_idx
    ON quiz_fact_usage (user_id, used_at DESC);

-- ---------------------------------------------------------------------
-- gdpr_deletion_ledger
-- ---------------------------------------------------------------------
-- Audit row per GDPR / CCPA hard-delete. Survives the user's own row
-- being dropped (note the absence of `ON DELETE CASCADE`). Retained
-- for compliance reporting and breach-notification record-keeping.
CREATE TABLE IF NOT EXISTS gdpr_deletion_ledger (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    -- Only the user's opaque id remains. No PII.
    deleted_user_id UUID NOT NULL,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    completed_at TIMESTAMPTZ,
    -- Counts from the ForgetReceipt returned by the memory store.
    memories_purged BIGINT NOT NULL DEFAULT 0,
    embeddings_purged BIGINT NOT NULL DEFAULT 0,
    cache_rows_purged BIGINT NOT NULL DEFAULT 0,
    -- Optional metadata about WHY the deletion ran:
    --   'user_initiated' — settings screen / /v1/compliance/delete
    --   'admin_incident' — manual recall after a security event
    --   'scheduled'      — eventual enforcement after account inactivity
    reason TEXT NOT NULL DEFAULT 'user_initiated' CHECK (
        reason IN ('user_initiated', 'admin_incident', 'scheduled')
    )
);

CREATE INDEX IF NOT EXISTS gdpr_deletion_ledger_completed_idx
    ON gdpr_deletion_ledger (completed_at DESC NULLS FIRST);

COMMENT ON TABLE gdpr_deletion_ledger IS
    'Audit log of hard-delete operations. Retained for compliance beyond user deletion.';
