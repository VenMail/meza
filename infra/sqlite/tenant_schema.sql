-- tenant_schema.sql
--
-- Per-user SQLite database. One file per tenant, resolved via the
-- `tenant` row in the master DB (`master_schema.sql`).
--
-- Holds everything scoped to a single user:
--   1. message_envelope        — mail metadata (body preview only)
--   2. message_fts             — FTS5 over subject + body_preview
--   3. attachment_meta         — attachment metadata only; blob URL
--                                points into MinIO/S3
--   4. briefed_item            — cross-run dedup + ack tracking
--                                for the briefings pipeline
--   5. skill_job               — work queue for skill executions
--   6. skill_schedule          — declarative periodic skills
--   7. opportunity_user_state  — saved/hidden/applied flags, mirror
--                                of a row in master.opportunity
--
-- Because the file belongs to one user, no row carries user_id.
-- Isolation is enforced by the gateway's tenant resolver: each
-- request opens ONLY that user's pool.
--
-- Timestamps are UNIX seconds (INTEGER). UUIDs are TEXT.

PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA synchronous  = NORMAL;

-- ── 1. Message envelope ──────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS message_envelope (
    id                  TEXT PRIMARY KEY,
    account_id          TEXT NOT NULL,
    thread_id           TEXT NOT NULL,
    message_uid         TEXT NOT NULL,
    rfc5322_message_id  TEXT,
    folder              TEXT NOT NULL DEFAULT 'inbox',
    subject             TEXT NOT NULL DEFAULT '',
    -- Redacted body preview (≤ 500 chars) for search + offline read.
    body_preview        TEXT NOT NULL DEFAULT '',
    from_address        TEXT NOT NULL DEFAULT '',
    from_domain         TEXT NOT NULL DEFAULT '',
    to_addresses        TEXT NOT NULL DEFAULT '[]',
    cc_addresses        TEXT NOT NULL DEFAULT '[]',
    is_outbound         INTEGER NOT NULL DEFAULT 0,
    unread              INTEGER NOT NULL DEFAULT 1,
    has_attachments     INTEGER NOT NULL DEFAULT 0,
    sent_at_unix        INTEGER NOT NULL DEFAULT 0,
    received_at_unix    INTEGER NOT NULL DEFAULT 0,
    server_seq          INTEGER NOT NULL DEFAULT 0,
    updated_at_unix     INTEGER NOT NULL DEFAULT 0,
    -- Threading (RFC 2822). `references_chain` is space-separated message-ids.
    in_reply_to         TEXT,
    references_chain    TEXT,
    -- Sender geography decoded from the Received: chain.
    -- `origin_ip` retained for audit only and pruned at 30 days; never sent
    -- to the LLM. `origin_relay` carries the relay name when geo lookup
    -- falls back to a known relay (e.g. "sendgrid").
    origin_ip           TEXT,
    origin_country      TEXT,
    origin_city         TEXT,
    origin_relay        TEXT,
    -- Bulk / newsletter classification + List-Unsubscribe target.
    is_bulk             INTEGER NOT NULL DEFAULT 0,
    list_id             TEXT,
    unsubscribe_url     TEXT,
    -- Authentication-Results parsed from the Received chain.
    -- 0 = unknown / not verified, 1 = pass, -1 = fail (signed three-state).
    auth_dkim           INTEGER NOT NULL DEFAULT 0,
    auth_spf            INTEGER NOT NULL DEFAULT 0,
    auth_dmarc          INTEGER NOT NULL DEFAULT 0,
    -- Auto-Submitted header presence (vacation, OOO, mail-loop suppressors).
    auto_submitted      INTEGER NOT NULL DEFAULT 0,
    UNIQUE (account_id, message_uid)
);

CREATE INDEX IF NOT EXISTS message_envelope_thread
    ON message_envelope (account_id, thread_id, sent_at_unix DESC);

CREATE INDEX IF NOT EXISTS message_envelope_sync
    ON message_envelope (account_id, server_seq);

CREATE INDEX IF NOT EXISTS message_envelope_folder_date
    ON message_envelope (folder, received_at_unix DESC);

-- ── 2. FTS5 keyword search over mail ─────────────────────────────────────

CREATE VIRTUAL TABLE IF NOT EXISTS message_fts USING fts5 (
    subject,
    body_preview,
    from_address,
    content='message_envelope',
    content_rowid='rowid',
    tokenize='porter unicode61'
);

CREATE TRIGGER IF NOT EXISTS message_envelope_ai AFTER INSERT ON message_envelope BEGIN
    INSERT INTO message_fts (rowid, subject, body_preview, from_address)
    VALUES (new.rowid, new.subject, new.body_preview, new.from_address);
END;

CREATE TRIGGER IF NOT EXISTS message_envelope_ad AFTER DELETE ON message_envelope BEGIN
    INSERT INTO message_fts (message_fts, rowid, subject, body_preview, from_address)
    VALUES ('delete', old.rowid, old.subject, old.body_preview, old.from_address);
END;

CREATE TRIGGER IF NOT EXISTS message_envelope_au AFTER UPDATE ON message_envelope BEGIN
    INSERT INTO message_fts (message_fts, rowid, subject, body_preview, from_address)
    VALUES ('delete', old.rowid, old.subject, old.body_preview, old.from_address);
    INSERT INTO message_fts (rowid, subject, body_preview, from_address)
    VALUES (new.rowid, new.subject, new.body_preview, new.from_address);
END;

-- ── 3. Attachment metadata ───────────────────────────────────────────────
-- Blob lives in object storage (MinIO/S3); this row is metadata only.
-- `keywords` is a free-form extracted token list (from attachment_extract)
-- so AI search can match attachments without re-parsing.

CREATE TABLE IF NOT EXISTS attachment_meta (
    id                  TEXT PRIMARY KEY,
    message_id          TEXT NOT NULL REFERENCES message_envelope(id) ON DELETE CASCADE,
    filename            TEXT NOT NULL DEFAULT 'attachment',
    content_type        TEXT NOT NULL DEFAULT 'application/octet-stream',
    filetype            TEXT NOT NULL DEFAULT '',
    size_bytes          INTEGER NOT NULL CHECK (size_bytes >= 0),
    sha256              TEXT NOT NULL,
    -- Object storage URL (s3://bucket/key or https://minio/bucket/key).
    -- NULL until the blob has been uploaded.
    object_url          TEXT,
    -- Extracted keyword index (space-separated) for FTS5.
    keywords            TEXT NOT NULL DEFAULT '',
    -- Schema fingerprint for attachment-aggregation clustering
    -- (column-hash for CSV/XLSX, keys-hash for JSON). NULL when unknown.
    schema_fingerprint  TEXT,
    created_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS attachment_meta_message
    ON attachment_meta (message_id);

CREATE INDEX IF NOT EXISTS attachment_meta_fingerprint
    ON attachment_meta (schema_fingerprint)
    WHERE schema_fingerprint IS NOT NULL;

CREATE VIRTUAL TABLE IF NOT EXISTS attachment_fts USING fts5 (
    filename,
    keywords,
    content='attachment_meta',
    content_rowid='rowid',
    tokenize='porter unicode61'
);

CREATE TRIGGER IF NOT EXISTS attachment_meta_ai AFTER INSERT ON attachment_meta BEGIN
    INSERT INTO attachment_fts (rowid, filename, keywords)
    VALUES (new.rowid, new.filename, new.keywords);
END;

CREATE TRIGGER IF NOT EXISTS attachment_meta_ad AFTER DELETE ON attachment_meta BEGIN
    INSERT INTO attachment_fts (attachment_fts, rowid, filename, keywords)
    VALUES ('delete', old.rowid, old.filename, old.keywords);
END;

CREATE TRIGGER IF NOT EXISTS attachment_meta_au AFTER UPDATE ON attachment_meta BEGIN
    INSERT INTO attachment_fts (attachment_fts, rowid, filename, keywords)
    VALUES ('delete', old.rowid, old.filename, old.keywords);
    INSERT INTO attachment_fts (rowid, filename, keywords)
    VALUES (new.rowid, new.filename, new.keywords);
END;

-- ── 4. Briefed-item dedup ────────────────────────────────────────────────
-- One row per (item_id, item_type) telling the pipeline "already briefed;
-- skip unless TTL expired AND still actionable".

CREATE TABLE IF NOT EXISTS briefed_item (
    item_id              TEXT NOT NULL,
    item_type            TEXT NOT NULL DEFAULT 'email',
    briefed_at_unix      INTEGER NOT NULL,
    re_brief_after_unix  INTEGER NOT NULL,
    ack_at_unix          INTEGER,
    last_card_id         TEXT,
    PRIMARY KEY (item_id, item_type)
);

CREATE INDEX IF NOT EXISTS briefed_item_fresh
    ON briefed_item (item_type, re_brief_after_unix)
    WHERE ack_at_unix IS NULL;

-- ── 5. Skill jobs (per-user queue) ───────────────────────────────────────

CREATE TABLE IF NOT EXISTS skill_job (
    id                  TEXT PRIMARY KEY,
    skill_id            TEXT NOT NULL,
    input_json          TEXT NOT NULL DEFAULT '{}',
    -- 'queued'|'running'|'succeeded'|'failed'|'awaiting_consent'|'cancelled'.
    status              TEXT NOT NULL DEFAULT 'queued',
    attempts            INTEGER NOT NULL DEFAULT 0,
    max_attempts        INTEGER NOT NULL DEFAULT 3,
    run_after_unix      INTEGER NOT NULL,
    result_json         TEXT,
    error               TEXT,
    worker_id           TEXT,
    locked_at_unix      INTEGER,
    consent_tier        TEXT NOT NULL DEFAULT 'confirm',
    approved_at_unix    INTEGER,
    created_at_unix     INTEGER NOT NULL,
    updated_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS skill_job_queue
    ON skill_job (status, run_after_unix)
    WHERE status IN ('queued', 'awaiting_consent');

CREATE INDEX IF NOT EXISTS skill_job_recent
    ON skill_job (created_at_unix DESC);

CREATE INDEX IF NOT EXISTS skill_job_stuck
    ON skill_job (locked_at_unix)
    WHERE status = 'running';

-- ── 6. Skill schedules (per-user cadence) ────────────────────────────────

CREATE TABLE IF NOT EXISTS skill_schedule (
    id                 TEXT PRIMARY KEY,
    skill_id           TEXT NOT NULL,
    input_template     TEXT NOT NULL DEFAULT '{}',
    interval_seconds   INTEGER NOT NULL CHECK (interval_seconds > 0),
    next_run_unix      INTEGER NOT NULL,
    enabled            INTEGER NOT NULL DEFAULT 1,
    created_at_unix    INTEGER NOT NULL,
    updated_at_unix    INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS skill_schedule_due
    ON skill_schedule (next_run_unix)
    WHERE enabled = 1;

-- ── 7. Opportunity per-user state ────────────────────────────────────────
-- Mirrors a row in master.opportunity by id. Read-time join: the gateway
-- either (a) ATTACHes master.sqlite read-only and joins, or (b) loads
-- catalog rows via a separate query and stitches in code.

CREATE TABLE IF NOT EXISTS opportunity_user_state (
    opportunity_id       TEXT PRIMARY KEY,
    -- 'new'|'saved'|'hidden'|'applied'|'rejected'.
    status               TEXT NOT NULL DEFAULT 'new',
    apply_assist_job_id  TEXT REFERENCES skill_job(id) ON DELETE SET NULL,
    applied_at_unix      INTEGER,
    created_at_unix      INTEGER NOT NULL,
    updated_at_unix      INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS opportunity_user_state_by_status
    ON opportunity_user_state (status, updated_at_unix DESC);

-- ── 8. Mail account (OAuth refresh tokens) ──────────────────────────────
-- One row per connected Gmail / IMAP account. Gateway-side only: the
-- client stores tokens in its own token_store (mobile) or session
-- storage (web). The refresh_token lives here so the ingester can
-- re-issue access_tokens without nagging the user.

CREATE TABLE IF NOT EXISTS mail_account (
    id                  TEXT PRIMARY KEY,
    provider            TEXT NOT NULL DEFAULT 'gmail',
    email               TEXT NOT NULL,
    refresh_token       TEXT NOT NULL,
    -- Short-lived bearer; refreshed on demand.
    access_token        TEXT,
    access_expires_unix INTEGER NOT NULL DEFAULT 0,
    scope               TEXT NOT NULL DEFAULT '',
    enabled             INTEGER NOT NULL DEFAULT 1,
    last_error          TEXT,
    -- IMAP UIDVALIDITY (RFC 3501 §2.3.1.1). Used to detect server-side
    -- UID resets and trigger a full envelope re-sync.
    imap_uidvalidity    INTEGER,
    -- Gmail history/watch state. When absent, the sync loop falls back to
    -- bounded polling and updates the cursor after a successful run.
    gmail_history_id    TEXT,
    gmail_watch_expiration_unix INTEGER,
    gmail_watch_topic   TEXT,
    sync_state_json     TEXT NOT NULL DEFAULT '{}',
    provider_capabilities_json TEXT NOT NULL DEFAULT '{}',
    created_at_unix     INTEGER NOT NULL,
    updated_at_unix     INTEGER NOT NULL,
    UNIQUE (provider, email)
);

-- ── 9. Sync cursor (per account, per entity) ─────────────────────────────
-- Tracks the last `server_seq` written. The ingester reads this at the
-- start of a sync cycle and writes the high watermark when it finishes.

CREATE TABLE IF NOT EXISTS sync_cursor (
    account_id       TEXT NOT NULL,
    entity           TEXT NOT NULL DEFAULT 'mail',
    last_server_seq  INTEGER NOT NULL DEFAULT 0,
    last_pulled_unix INTEGER NOT NULL DEFAULT 0,
    failure_streak   INTEGER NOT NULL DEFAULT 0,
    last_error       TEXT,
    PRIMARY KEY (account_id, entity)
);

-- ── 10. Outbound queue (server-side idempotency ledger) ──────────────────
-- Mirrors the client's outbound_queue: every mutation op the client
-- submits via `/v1/mail/apply` is recorded here with its idempotency
-- key so retries don't duplicate side effects. Succeeded ops are
-- pruned by a periodic housekeeping sweep.

CREATE TABLE IF NOT EXISTS outbound_queue (
    idempotency_key  TEXT PRIMARY KEY,
    account_id       TEXT NOT NULL,
    op               TEXT NOT NULL,
    payload_json     TEXT NOT NULL DEFAULT '{}',
    status           TEXT NOT NULL DEFAULT 'pending', -- pending|succeeded|failed
    result_json      TEXT,
    error            TEXT,
    attempts         INTEGER NOT NULL DEFAULT 0,
    created_at_unix  INTEGER NOT NULL,
    updated_at_unix  INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS outbound_queue_pending
    ON outbound_queue (account_id, status, created_at_unix)
    WHERE status = 'pending';

-- ── 11. Briefing visit cursor ────────────────────────────────────────────
-- Per-category "last briefing time" so the pipeline can answer
-- "what's new since last visit?". One row per category.

CREATE TABLE IF NOT EXISTS briefing_visit_cursor (
    category             TEXT PRIMARY KEY,           -- 'personal'|'career'|'news_interests'
    last_briefing_unix   INTEGER NOT NULL DEFAULT 0,
    generated_at_unix    INTEGER NOT NULL DEFAULT 0
);

-- ── 12. Autonomous action audit log ──────────────────────────────────────
-- Every action Mezaam takes on the user's behalf without explicit per-mail
-- click is appended here. UI shows "Mezaam took N actions" with one-tap
-- undo for `undoable_until_unix`.

CREATE TABLE IF NOT EXISTS autonomous_action_log (
    id                   TEXT PRIMARY KEY,
    kind                 TEXT NOT NULL,             -- 'archive'|'label'|'unsubscribe'|...
    mail_id              TEXT,                       -- nullable — kind=label-bulk applies to many
    payload_json         TEXT NOT NULL DEFAULT '{}',
    executed_at_unix     INTEGER NOT NULL,
    undoable_until_unix  INTEGER NOT NULL,
    undone_at_unix       INTEGER,
    trigger_source       TEXT NOT NULL DEFAULT 'unknown',
    citations_json       TEXT NOT NULL DEFAULT '[]',
    risk                 TEXT NOT NULL DEFAULT 'low',
    confidence           REAL NOT NULL DEFAULT 1.0,
    model_version        TEXT,
    provider_request_id  TEXT,
    provider_result_json TEXT NOT NULL DEFAULT '{}',
    undo_available       INTEGER NOT NULL DEFAULT 0,
    feedback_state       TEXT NOT NULL DEFAULT 'unreviewed',
    feedback_note        TEXT
);

CREATE INDEX IF NOT EXISTS autonomous_action_log_recent
    ON autonomous_action_log (executed_at_unix DESC);

ALTER TABLE autonomous_action_log ADD COLUMN trigger_source TEXT NOT NULL DEFAULT 'unknown';
ALTER TABLE autonomous_action_log ADD COLUMN citations_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE autonomous_action_log ADD COLUMN risk TEXT NOT NULL DEFAULT 'low';
ALTER TABLE autonomous_action_log ADD COLUMN confidence REAL NOT NULL DEFAULT 1.0;
ALTER TABLE autonomous_action_log ADD COLUMN model_version TEXT;
ALTER TABLE autonomous_action_log ADD COLUMN provider_request_id TEXT;
ALTER TABLE autonomous_action_log ADD COLUMN provider_result_json TEXT NOT NULL DEFAULT '{}';
ALTER TABLE autonomous_action_log ADD COLUMN undo_available INTEGER NOT NULL DEFAULT 0;
ALTER TABLE autonomous_action_log ADD COLUMN feedback_state TEXT NOT NULL DEFAULT 'unreviewed';
ALTER TABLE autonomous_action_log ADD COLUMN feedback_note TEXT;

-- ── 13. Cached knowledge documents ───────────────────────────────────────
-- relationships.md / memory.md / personality.md, generated server-side
-- and cached so the briefing pipeline has zero-RTT access. One row per
-- (kind, version). The newest row per kind is the live document.

CREATE TABLE IF NOT EXISTS cached_doc (
    kind             TEXT NOT NULL,                  -- 'relationships'|'memory'|'personality'
    version          INTEGER NOT NULL,
    markdown         TEXT NOT NULL,
    generated_at_unix INTEGER NOT NULL,
    inputs_hash      TEXT NOT NULL DEFAULT '',       -- digest of inputs for skip-rebuild
    PRIMARY KEY (kind, version)
);

CREATE INDEX IF NOT EXISTS cached_doc_latest
    ON cached_doc (kind, version DESC);

-- ── 14. Meta ─────────────────────────────────────────────────────────────

-- Durable understanding distilled from mail and user corrections.
CREATE TABLE IF NOT EXISTS understanding_entity (
    id                  TEXT PRIMARY KEY,
    entity_type         TEXT NOT NULL CHECK (entity_type IN (
                            'user_profile',
                            'relationship_profile',
                            'organization_profile',
                            'project',
                            'commitment',
                            'preference',
                            'tone_profile',
                            'opportunity',
                            'decision',
                            'memory_fact'
                        )),
    subject_key         TEXT NOT NULL DEFAULT '',
    title               TEXT NOT NULL DEFAULT '',
    body                TEXT NOT NULL DEFAULT '',
    attributes_json     TEXT NOT NULL DEFAULT '{}',
    source_message_id   TEXT REFERENCES message_envelope(id) ON DELETE SET NULL,
    source_thread_id    TEXT,
    citations_json      TEXT NOT NULL DEFAULT '[]',
    provenance_json     TEXT NOT NULL DEFAULT '{}',
    confidence          REAL NOT NULL DEFAULT 0 CHECK (confidence >= 0 AND confidence <= 1),
    status              TEXT NOT NULL DEFAULT 'active'
                            CHECK (status IN ('active', 'corrected', 'deleted')),
    correction_of_id    TEXT REFERENCES understanding_entity(id) ON DELETE SET NULL,
    corrected_by        TEXT,
    created_at_unix     INTEGER NOT NULL,
    updated_at_unix     INTEGER NOT NULL,
    last_seen_unix      INTEGER NOT NULL,
    deleted_at_unix     INTEGER,
    delete_reason       TEXT
);

CREATE INDEX IF NOT EXISTS understanding_entity_lookup
    ON understanding_entity (entity_type, subject_key, status, updated_at_unix DESC);

CREATE INDEX IF NOT EXISTS understanding_entity_thread
    ON understanding_entity (source_thread_id, status)
    WHERE source_thread_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS understanding_entity_message
    ON understanding_entity (source_message_id, status)
    WHERE source_message_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS understanding_entity_seen
    ON understanding_entity (last_seen_unix DESC);

CREATE TABLE IF NOT EXISTS understanding_correction (
    id                  TEXT PRIMARY KEY,
    entity_id           TEXT NOT NULL REFERENCES understanding_entity(id) ON DELETE CASCADE,
    correction_type     TEXT NOT NULL CHECK (correction_type IN ('edit', 'confirm', 'delete')),
    before_json         TEXT NOT NULL DEFAULT '{}',
    after_json          TEXT NOT NULL DEFAULT '{}',
    note                TEXT NOT NULL DEFAULT '',
    created_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS understanding_correction_entity
    ON understanding_correction (entity_id, created_at_unix DESC);

CREATE TABLE IF NOT EXISTS mail_task (
    id                  TEXT PRIMARY KEY,
    account_id          TEXT NOT NULL,
    message_id          TEXT NOT NULL,
    thread_id           TEXT NOT NULL,
    task_type           TEXT NOT NULL CHECK (task_type IN ('reminder', 'follow_up')),
    title               TEXT NOT NULL,
    note                TEXT NOT NULL DEFAULT '',
    source_subject      TEXT NOT NULL DEFAULT '',
    source_from         TEXT NOT NULL DEFAULT '',
    due_at_unix         INTEGER NOT NULL,
    status              TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done', 'cancelled')),
    created_at_unix     INTEGER NOT NULL,
    updated_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS mail_task_open_due
    ON mail_task (status, due_at_unix, created_at_unix)
    WHERE status = 'open';

CREATE INDEX IF NOT EXISTS mail_task_source
    ON mail_task (message_id, thread_id);

-- ── 15. Planner runs + durable action plans ───────────────────────────────

CREATE TABLE IF NOT EXISTS planner_run (
    id                  TEXT PRIMARY KEY,
    run_type            TEXT NOT NULL,
    provider            TEXT NOT NULL DEFAULT 'deterministic',
    model_version       TEXT NOT NULL DEFAULT 'deterministic-v1',
    input_summary       TEXT NOT NULL DEFAULT '',
    input_hash          TEXT NOT NULL DEFAULT '',
    output_json         TEXT NOT NULL DEFAULT '{}',
    error               TEXT,
    created_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS planner_run_recent
    ON planner_run (created_at_unix DESC);

CREATE TABLE IF NOT EXISTS action_plan (
    id                  TEXT PRIMARY KEY,
    planner_run_id      TEXT REFERENCES planner_run(id) ON DELETE SET NULL,
    account_id          TEXT,
    thread_id           TEXT,
    message_id          TEXT,
    type                TEXT NOT NULL,
    risk                TEXT NOT NULL DEFAULT 'medium',
    confidence          TEXT NOT NULL DEFAULT 'medium',
    requires_approval   INTEGER NOT NULL DEFAULT 1,
    recipients_json     TEXT NOT NULL DEFAULT '[]',
    draft               TEXT,
    provider_ops_json   TEXT NOT NULL DEFAULT '[]',
    citations_json      TEXT NOT NULL DEFAULT '[]',
    reasoning_summary   TEXT NOT NULL DEFAULT '',
    undo_plan_json      TEXT,
    expires_at_unix     INTEGER,
    feedback_state      TEXT NOT NULL DEFAULT 'unreviewed'
                            CHECK (feedback_state IN ('unreviewed', 'approved', 'edited', 'rejected')),
    feedback_note       TEXT,
    created_at_unix     INTEGER NOT NULL,
    updated_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS action_plan_review
    ON action_plan (feedback_state, updated_at_unix DESC);

CREATE INDEX IF NOT EXISTS action_plan_thread
    ON action_plan (account_id, thread_id, feedback_state);

-- ── 16. SQLite semantic retrieval baseline ────────────────────────────────

CREATE TABLE IF NOT EXISTS semantic_document (
    id                  TEXT PRIMARY KEY,
    source_kind         TEXT NOT NULL,              -- message|thread|understanding|task
    source_id           TEXT NOT NULL,
    account_id          TEXT,
    thread_id           TEXT,
    title               TEXT NOT NULL DEFAULT '',
    body                TEXT NOT NULL DEFAULT '',
    citations_json      TEXT NOT NULL DEFAULT '[]',
    updated_at_unix     INTEGER NOT NULL,
    UNIQUE (source_kind, source_id)
);

CREATE INDEX IF NOT EXISTS semantic_document_thread
    ON semantic_document (account_id, thread_id, updated_at_unix DESC);

CREATE TABLE IF NOT EXISTS semantic_embedding (
    document_id         TEXT PRIMARY KEY REFERENCES semantic_document(id) ON DELETE CASCADE,
    provider            TEXT NOT NULL DEFAULT 'disabled',
    model               TEXT NOT NULL DEFAULT 'none',
    dim                 INTEGER NOT NULL DEFAULT 0,
    vector_blob         BLOB NOT NULL,
    normalized          INTEGER NOT NULL DEFAULT 1,
    updated_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS semantic_embedding_model
    ON semantic_embedding (provider, model, updated_at_unix DESC);

-- ── 17. SQLite-backed mail memory map + proactive suggestions ─────────────

CREATE TABLE IF NOT EXISTS mail_memory_map (
    account_id          TEXT PRIMARY KEY,
    account_label       TEXT NOT NULL DEFAULT '',
    map_json            TEXT NOT NULL DEFAULT '{}',
    rendered_preview    TEXT NOT NULL DEFAULT '',
    inputs_hash         TEXT NOT NULL DEFAULT '',
    refreshed_at_unix   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS proactive_suggestion (
    id                  TEXT PRIMARY KEY,
    account_id          TEXT NOT NULL,
    status              TEXT NOT NULL DEFAULT 'pending'
                            CHECK (status IN ('pending', 'drafting', 'dismissed', 'done')),
    suggestion_json     TEXT NOT NULL DEFAULT '{}',
    draft_scaffold      TEXT,
    created_at_unix     INTEGER NOT NULL,
    updated_at_unix     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS proactive_suggestion_pending
    ON proactive_suggestion (account_id, status, updated_at_unix DESC);

CREATE TABLE IF NOT EXISTS schema_meta (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);

INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('version', '5');

-- ── 15. Idempotent migrations ────────────────────────────────────────────
-- Each ALTER below is wrapped so re-running on a v1 DB upgrades it in
-- place. SQLite has no `ADD COLUMN IF NOT EXISTS`; the apply_schema
-- helper in core/store/src/lib.rs treats "duplicate column name" errors
-- as benign during the migration phase. A fresh DB skips these because
-- the columns are already present in the CREATE TABLE block above.

ALTER TABLE message_envelope ADD COLUMN in_reply_to       TEXT;
ALTER TABLE message_envelope ADD COLUMN references_chain  TEXT;
ALTER TABLE message_envelope ADD COLUMN origin_ip         TEXT;
ALTER TABLE message_envelope ADD COLUMN origin_country    TEXT;
ALTER TABLE message_envelope ADD COLUMN origin_city       TEXT;
ALTER TABLE message_envelope ADD COLUMN origin_relay      TEXT;
ALTER TABLE message_envelope ADD COLUMN is_bulk           INTEGER NOT NULL DEFAULT 0;
ALTER TABLE message_envelope ADD COLUMN list_id           TEXT;
ALTER TABLE message_envelope ADD COLUMN unsubscribe_url   TEXT;
ALTER TABLE message_envelope ADD COLUMN auth_dkim         INTEGER NOT NULL DEFAULT 0;
ALTER TABLE message_envelope ADD COLUMN auth_spf          INTEGER NOT NULL DEFAULT 0;
ALTER TABLE message_envelope ADD COLUMN auth_dmarc        INTEGER NOT NULL DEFAULT 0;
ALTER TABLE message_envelope ADD COLUMN auto_submitted    INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mail_account     ADD COLUMN imap_uidvalidity  INTEGER;
ALTER TABLE mail_account     ADD COLUMN gmail_history_id  TEXT;
ALTER TABLE mail_account     ADD COLUMN gmail_watch_expiration_unix INTEGER;
ALTER TABLE mail_account     ADD COLUMN gmail_watch_topic TEXT;
ALTER TABLE mail_account     ADD COLUMN sync_state_json TEXT NOT NULL DEFAULT '{}';
ALTER TABLE mail_account     ADD COLUMN provider_capabilities_json TEXT NOT NULL DEFAULT '{}';
