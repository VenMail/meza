-- 0008_mailmap.sql
--
-- Mail Memory Map + proactive suggestion layer.
--
-- Design:
--   * `mail_memory_map` stores one JSONB row per (user, account). It is
--     upserted by the Venmail worker on every new-mail event and by the
--     /v1/mailmap/refresh endpoint. The JSONB matches the `MailMemoryMap`
--     Rust type serialised by serde.
--
--   * `proactive_suggestion` is a work queue of AI-generated suggestions.
--     Rows are inserted by /v1/proactive/tick, updated by /act and /dismiss,
--     and soft-expired after 24 hours. The mobile app polls this table.
--
--   * `email_account` maps user → Venmail account (one user may have
--     multiple accounts — work + personal). The proactive worker iterates
--     this table to know which (user_id, account_id) pairs to tick.
--
-- Privacy: no raw email bodies are stored here. The `mail_memory_map.map`
-- JSONB contains only redacted summaries as produced by the Venmail worker.

-- ── 1. Email account registry ─────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS email_account (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- Venmail account id (opaque string from the agent API).
    venmail_account_id TEXT NOT NULL,
    -- Human label the user chose (e.g. "work", "personal").
    label           TEXT NOT NULL DEFAULT 'inbox',
    -- Whether to include this account in the proactive loop.
    proactive_enabled BOOLEAN NOT NULL DEFAULT true,
    connected_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    disconnected_at TIMESTAMPTZ,
    UNIQUE (user_id, venmail_account_id)
);

CREATE INDEX IF NOT EXISTS email_account_active
    ON email_account (user_id)
    WHERE disconnected_at IS NULL AND proactive_enabled = true;

-- ── 2. Mail Memory Map ────────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS mail_memory_map (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    account_id      UUID NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    -- Full MailMemoryMap serialised as JSONB. The server never queries
    -- into this blob; it reads the whole object and deserialises in Rust.
    map             JSONB NOT NULL DEFAULT '{}'::jsonb,
    -- Compact rendered string (the ≤2000-token form sent to the LLM).
    -- Stored so the proactive worker can call tick without re-rendering.
    rendered        TEXT NOT NULL DEFAULT '',
    refreshed_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, account_id)
);

CREATE INDEX IF NOT EXISTS mail_memory_map_user
    ON mail_memory_map (user_id, refreshed_at DESC);

-- ── 3. Proactive suggestions ──────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS proactive_suggestion (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    account_id      UUID NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    -- kind + payload serialised as JSONB (matches SuggestionKind wire type).
    kind            JSONB NOT NULL,
    rationale       TEXT NOT NULL DEFAULT '',
    confidence      REAL NOT NULL CHECK (confidence BETWEEN 0.0 AND 1.0),
    -- One of: pending, drafting, acted, dismissed, expired.
    status          TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'drafting', 'acted', 'dismissed', 'expired')),
    generated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Suggestions older than 24h are soft-expired by the scheduler worker.
    expires_at      TIMESTAMPTZ NOT NULL DEFAULT now() + INTERVAL '24 hours',
    acted_at        TIMESTAMPTZ,
    dismissed_at    TIMESTAMPTZ
);

-- Index for the mobile app's polling query: latest pending suggestions for user.
CREATE INDEX IF NOT EXISTS proactive_suggestion_user_pending
    ON proactive_suggestion (user_id, generated_at DESC)
    WHERE status = 'pending';

-- ── 4. Thread summary cache ───────────────────────────────────────────────
-- Compact per-thread summaries that feed into the MMM. Upserted by the
-- Venmail worker after each new-mail event. Keyed on thread_id so the
-- worker can skip re-summarising unchanged threads.

CREATE TABLE IF NOT EXISTS thread_summary (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    account_id      UUID NOT NULL REFERENCES email_account(id) ON DELETE CASCADE,
    -- Venmail thread id (opaque).
    thread_id       TEXT NOT NULL,
    subject_summary TEXT NOT NULL DEFAULT '',
    from_domain     TEXT NOT NULL DEFAULT '',
    counterparty_label TEXT,
    -- Unix seconds. Drives urgency + follow-up detection.
    last_inbound_unix  BIGINT NOT NULL DEFAULT 0,
    last_outbound_unix BIGINT NOT NULL DEFAULT 0,
    last_user_reply_unix BIGINT,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, account_id, thread_id)
);

CREATE INDEX IF NOT EXISTS thread_summary_account
    ON thread_summary (user_id, account_id, last_inbound_unix DESC);

-- ── 5. Contact state cache ────────────────────────────────────────────────
-- Per-contact relationship signals that feed into the MMM's warm/cold lists.
-- The scheduler worker updates these from interaction history.

CREATE TABLE IF NOT EXISTS contact_state (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- Opaque contact id from the people graph.
    contact_id      TEXT NOT NULL,
    label           TEXT NOT NULL DEFAULT '',
    days_since_last_contact INTEGER NOT NULL DEFAULT 0,
    cadence_days    INTEGER,
    last_topic      TEXT,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (user_id, contact_id)
);

-- ── 6. Row-level security ─────────────────────────────────────────────────

ALTER TABLE email_account          ENABLE ROW LEVEL SECURITY;
ALTER TABLE mail_memory_map        ENABLE ROW LEVEL SECURITY;
ALTER TABLE proactive_suggestion   ENABLE ROW LEVEL SECURITY;
ALTER TABLE thread_summary         ENABLE ROW LEVEL SECURITY;
ALTER TABLE contact_state          ENABLE ROW LEVEL SECURITY;

CREATE POLICY email_account_user_isolation ON email_account
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY mail_memory_map_user_isolation ON mail_memory_map
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY proactive_suggestion_user_isolation ON proactive_suggestion
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY thread_summary_user_isolation ON thread_summary
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY contact_state_user_isolation ON contact_state
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

-- ── 7. Scheduler maintenance extension ────────────────────────────────────
-- The existing scheduler worker (workers/scheduler/) runs at midnight.
-- Extend its job to also expire stale proactive suggestions.

COMMENT ON TABLE proactive_suggestion IS
    'Hourly AI suggestions. Expired by scheduler worker at midnight via:
     UPDATE proactive_suggestion SET status = ''expired''
     WHERE status = ''pending'' AND expires_at < now();';
