-- 0010_mail_backend.sql
--
-- Full mail-backend storage for the offline-first mobile experience.
-- Adds:
--   1. imap_account      — per-user IMAP connection (credentials ciphered)
--   2. message_envelope  — one row per message, cached on client via delta sync
--   3. attachment_meta   — metadata only; blobs live on device (20MB LRU cache)
--   4. sync_cursor       — per-account incremental-sync state
--   5. outbound_queue    — client-side writes that haven't reached the server
--
-- Invariants:
--   * No raw message body is stored server-side. `body_redacted` matches the
--     PII-redacted text the Venmail/IMAP worker produced on-device.
--   * IMAP passwords and OAuth refresh tokens are stored ONLY as ciphertext
--     using libsodium sealed-box keyed by the deployment KMS. The plaintext
--     never hits Postgres. See `docs/runbooks/mail-backend-credentials.md`.
--   * `message_envelope.(user_id, account_id, message_uid)` is unique so the
--     client can upsert deterministically during sync without duplicates.

-- ── 1. IMAP account registry ──────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS imap_account (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id             UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- Mirrors email_account so IMAP accounts participate in the proactive loop.
    email_account_id    UUID REFERENCES email_account(id) ON DELETE CASCADE,
    -- Primary email address for display + as username template.
    email               TEXT NOT NULL,
    -- Free-form label ('work', 'personal', 'alumni').
    label               TEXT NOT NULL DEFAULT 'inbox',
    -- Resolved IMAP connection parameters.
    imap_host           TEXT NOT NULL,
    imap_port           INTEGER NOT NULL CHECK (imap_port BETWEEN 1 AND 65535),
    imap_security       TEXT NOT NULL CHECK (imap_security IN ('tls', 'starttls', 'plain')),
    -- SMTP for outgoing mail; same schema.
    smtp_host           TEXT NOT NULL,
    smtp_port           INTEGER NOT NULL CHECK (smtp_port BETWEEN 1 AND 65535),
    smtp_security       TEXT NOT NULL CHECK (smtp_security IN ('tls', 'starttls', 'plain')),
    -- 'oauth2' | 'password_cleartext' | 'password_encrypted' | 'ntlm'.
    auth_method         TEXT NOT NULL,
    -- IMAP + SMTP share one username template in practice.
    username            TEXT NOT NULL,
    -- Ciphertext of the IMAP/SMTP password (libsodium sealed box).
    -- NULL when auth_method = 'oauth2'.
    password_ciphered   BYTEA,
    -- OAuth2 refresh token ciphertext; only set when auth_method = 'oauth2'.
    oauth_refresh_ciphered BYTEA,
    -- 'google' | 'microsoft' | 'yahoo' | …; NULL for password auth.
    oauth_issuer        TEXT,
    -- Monotonically increasing per account; bumped on every credential rotation.
    credential_version  INTEGER NOT NULL DEFAULT 1,
    -- Liveness state.
    last_connected_at   TIMESTAMPTZ,
    last_error          TEXT,
    connected           BOOLEAN NOT NULL DEFAULT false,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, email)
);

CREATE INDEX IF NOT EXISTS imap_account_user
    ON imap_account (user_id) WHERE connected = true;

-- ── 2. Message envelope cache ─────────────────────────────────────────────
-- One row per message. The client pulls deltas since its last `server_uid`
-- and upserts locally. Bodies live in `thread_summary.subject_summary` /
-- the mailmap layer; this table tracks the *structural* index.

CREATE TABLE IF NOT EXISTS message_envelope (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id             UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    account_id          UUID NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    -- Thread key shared with thread_summary.thread_id.
    thread_id           TEXT NOT NULL,
    -- IMAP UID or Venmail message id — opaque to server.
    message_uid         TEXT NOT NULL,
    -- RFC 5322 Message-ID header value for cross-account dedup.
    rfc5322_message_id  TEXT,
    -- 'inbox' | 'sent' | 'archive' | 'trash' — folder context.
    folder              TEXT NOT NULL DEFAULT 'inbox',
    subject             TEXT NOT NULL DEFAULT '',
    -- Redacted body preview for search / offline read (≤ 500 chars).
    body_preview        TEXT NOT NULL DEFAULT '',
    from_address        TEXT NOT NULL DEFAULT '',
    from_domain         TEXT NOT NULL DEFAULT '',
    to_addresses        JSONB NOT NULL DEFAULT '[]'::jsonb,
    cc_addresses        JSONB NOT NULL DEFAULT '[]'::jsonb,
    is_outbound         BOOLEAN NOT NULL DEFAULT false,
    unread              BOOLEAN NOT NULL DEFAULT true,
    has_attachments     BOOLEAN NOT NULL DEFAULT false,
    sent_at_unix        BIGINT NOT NULL DEFAULT 0,
    received_at_unix    BIGINT NOT NULL DEFAULT 0,
    -- Monotonic per-account sequence used for delta sync. Bumped on insert
    -- or update.
    server_seq          BIGINT NOT NULL DEFAULT 0,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, account_id, message_uid)
);

CREATE INDEX IF NOT EXISTS message_envelope_thread
    ON message_envelope (user_id, account_id, thread_id, sent_at_unix DESC);

-- Delta-sync index: client asks for everything above its last-seen server_seq.
CREATE INDEX IF NOT EXISTS message_envelope_sync
    ON message_envelope (user_id, account_id, server_seq);

-- ── 3. Attachment metadata ────────────────────────────────────────────────
-- Blobs live on the client (20 MB LRU cache); this table only tracks
-- pointers so the app can display the list + kick off a download when tapped.

CREATE TABLE IF NOT EXISTS attachment_meta (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id             UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    message_id          UUID NOT NULL REFERENCES message_envelope(id) ON DELETE CASCADE,
    -- Opaque filename as the server reported it (redacted if it contained PII).
    filename            TEXT NOT NULL DEFAULT 'attachment',
    content_type        TEXT NOT NULL DEFAULT 'application/octet-stream',
    size_bytes          BIGINT NOT NULL CHECK (size_bytes >= 0),
    -- SHA-256 of the attachment; doubles as the cache key on the client.
    sha256              TEXT NOT NULL,
    -- Ciphertext blob when the user has opted into server-side backup.
    -- NULL when storage is device-only.
    blob_ciphered       BYTEA,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS attachment_meta_message
    ON attachment_meta (message_id);

-- ── 4. Incremental sync cursor ────────────────────────────────────────────
-- One row per (user, account). The client checkpoints `last_server_seq` and
-- `last_pulled_at` after every successful sync so the next delta pull is
-- O(Δ) instead of O(N).

CREATE TABLE IF NOT EXISTS sync_cursor (
    user_id             UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    account_id          UUID NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    last_server_seq     BIGINT NOT NULL DEFAULT 0,
    last_pulled_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- How many consecutive failed syncs; triggers back-off on client.
    failure_streak      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, account_id)
);

-- ── 5. Outbound queue ─────────────────────────────────────────────────────
-- Client-originated writes (mark-read, archive, send-draft) that must be
-- replayed to the upstream server. The sync worker drains this table and
-- clears entries on success.

CREATE TABLE IF NOT EXISTS outbound_queue (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id             UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    account_id          UUID NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    -- 'mark_read' | 'mark_unread' | 'archive' | 'trash' | 'send_draft' | 'star'.
    op                  TEXT NOT NULL,
    payload             JSONB NOT NULL DEFAULT '{}'::jsonb,
    -- Idempotency key supplied by the client (uuid); dedupes retries.
    client_idempotency  TEXT NOT NULL,
    attempts            INTEGER NOT NULL DEFAULT 0,
    last_error          TEXT,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, client_idempotency)
);

CREATE INDEX IF NOT EXISTS outbound_queue_pending
    ON outbound_queue (user_id, account_id, created_at ASC);

-- ── 6. Row-level security ─────────────────────────────────────────────────

ALTER TABLE imap_account       ENABLE ROW LEVEL SECURITY;
ALTER TABLE message_envelope   ENABLE ROW LEVEL SECURITY;
ALTER TABLE attachment_meta    ENABLE ROW LEVEL SECURITY;
ALTER TABLE sync_cursor        ENABLE ROW LEVEL SECURITY;
ALTER TABLE outbound_queue     ENABLE ROW LEVEL SECURITY;

CREATE POLICY imap_account_owner ON imap_account
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY message_envelope_owner ON message_envelope
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY attachment_meta_owner ON attachment_meta
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY sync_cursor_owner ON sync_cursor
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY outbound_queue_owner ON outbound_queue
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

GRANT SELECT, INSERT, UPDATE, DELETE ON
    imap_account,
    message_envelope,
    attachment_meta,
    sync_cursor,
    outbound_queue
TO mezaam_app;

-- ── 7. Trigger: keep updated_at fresh on imap_account + message_envelope ──

CREATE OR REPLACE FUNCTION touch_updated_at() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS imap_account_touch ON imap_account;
CREATE TRIGGER imap_account_touch BEFORE UPDATE ON imap_account
    FOR EACH ROW EXECUTE FUNCTION touch_updated_at();

DROP TRIGGER IF EXISTS message_envelope_touch ON message_envelope;
CREATE TRIGGER message_envelope_touch BEFORE UPDATE ON message_envelope
    FOR EACH ROW EXECUTE FUNCTION touch_updated_at();
