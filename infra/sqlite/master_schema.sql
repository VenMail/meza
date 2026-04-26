-- master_schema.sql
--
-- Master SQLite database: tenant registry + shared opportunity catalog.
--
-- One master file per deployment (default path: `./data/master.sqlite`).
-- The master file holds:
--   1. tenant                — registry: user_id → per-user SQLite path
--   2. opportunity           — globally deduped catalog of discovered
--                              opportunities (jobs, grants, competitions,
--                              scholarships, events). Not per-user.
--   3. opportunity_fts       — FTS5 mirror for keyword search.
--   4. opportunity_embedding — dense vector for DuckDB vss similarity.
--
-- Per-user state (applied / saved / hidden) lives in the TENANT file,
-- not here. The catalog is shared so the same listing isn't re-fetched
-- per user.
--
-- All timestamps are UNIX seconds (INTEGER). UUIDs are TEXT. No RLS —
-- isolation is enforced at the filesystem layer (per-user file).

PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA synchronous  = NORMAL;

-- ── 1. Tenant registry ───────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS tenant (
    user_id             TEXT PRIMARY KEY,
    -- Absolute or relative path to the tenant's SQLite file. The gateway
    -- resolves + opens this on first request and caches the pool.
    db_path             TEXT NOT NULL UNIQUE,
    -- Bumped every time the tenant schema migrates. Lets the gateway
    -- run lazy migrations on open.
    schema_version      INTEGER NOT NULL DEFAULT 0,
    created_at_unix     INTEGER NOT NULL,
    last_accessed_unix  INTEGER NOT NULL DEFAULT 0,
    -- Set when the user is offboarded; tenant file becomes read-only
    -- then deleted after retention window.
    deleted_at_unix     INTEGER
);

CREATE INDEX IF NOT EXISTS tenant_active
    ON tenant (last_accessed_unix DESC)
    WHERE deleted_at_unix IS NULL;

-- ── 2. Opportunity catalog (shared) ──────────────────────────────────────

CREATE TABLE IF NOT EXISTS opportunity (
    id                  TEXT PRIMARY KEY,
    -- 'greenhouse'|'lever'|'remoteok'|'devpost'|'kaggle'|'grantsgov'|'opportunitydesk'|...
    source              TEXT NOT NULL,
    external_id         TEXT NOT NULL,
    -- 'job'|'grant'|'competition'|'scholarship'|'fellowship'|'event'.
    kind                TEXT NOT NULL,
    title               TEXT NOT NULL,
    organization        TEXT NOT NULL DEFAULT '',
    location            TEXT NOT NULL DEFAULT '',
    remote              INTEGER NOT NULL DEFAULT 0,
    summary             TEXT NOT NULL DEFAULT '',
    apply_url           TEXT NOT NULL,
    -- Comma-separated tags; FTS5 handles the tokenization for search.
    tags                TEXT NOT NULL DEFAULT '',
    closes_at_unix      INTEGER,
    posted_at_unix      INTEGER,
    discovered_at_unix  INTEGER NOT NULL,
    -- Raw payload from the source, stored as JSON for re-parse.
    raw_json            TEXT NOT NULL DEFAULT '{}',
    UNIQUE (source, external_id)
);

CREATE INDEX IF NOT EXISTS opportunity_kind_fresh
    ON opportunity (kind, discovered_at_unix DESC);

CREATE INDEX IF NOT EXISTS opportunity_closes
    ON opportunity (closes_at_unix)
    WHERE closes_at_unix IS NOT NULL;

-- ── 3. FTS5 keyword search over the catalog ──────────────────────────────

CREATE VIRTUAL TABLE IF NOT EXISTS opportunity_fts USING fts5 (
    title,
    organization,
    location,
    summary,
    tags,
    content='opportunity',
    content_rowid='rowid',
    tokenize='porter unicode61'
);

-- Keep FTS5 in sync with the base table.
CREATE TRIGGER IF NOT EXISTS opportunity_ai AFTER INSERT ON opportunity BEGIN
    INSERT INTO opportunity_fts (rowid, title, organization, location, summary, tags)
    VALUES (new.rowid, new.title, new.organization, new.location, new.summary, new.tags);
END;

CREATE TRIGGER IF NOT EXISTS opportunity_ad AFTER DELETE ON opportunity BEGIN
    INSERT INTO opportunity_fts (opportunity_fts, rowid, title, organization, location, summary, tags)
    VALUES ('delete', old.rowid, old.title, old.organization, old.location, old.summary, old.tags);
END;

CREATE TRIGGER IF NOT EXISTS opportunity_au AFTER UPDATE ON opportunity BEGIN
    INSERT INTO opportunity_fts (opportunity_fts, rowid, title, organization, location, summary, tags)
    VALUES ('delete', old.rowid, old.title, old.organization, old.location, old.summary, old.tags);
    INSERT INTO opportunity_fts (rowid, title, organization, location, summary, tags)
    VALUES (new.rowid, new.title, new.organization, new.location, new.summary, new.tags);
END;

-- ── 4. Dense embeddings for semantic match (DuckDB vss consumer) ─────────
-- We store the raw float32 bytes here; DuckDB ATTACHes this SQLite file
-- read-only and exposes the column to `vss_search` via its array adapter.
-- Dimension is fixed per deployment (e.g. 384 for gte-small, 1024 for
-- mxbai-embed-large). The embedder writes here after each opportunity
-- insert; missing rows just miss the semantic match silently.

CREATE TABLE IF NOT EXISTS opportunity_embedding (
    opportunity_id   TEXT PRIMARY KEY REFERENCES opportunity(id) ON DELETE CASCADE,
    -- Model identifier so we can re-embed on model upgrade.
    model            TEXT NOT NULL,
    -- Little-endian float32 bytes; length = 4 * dim.
    vector           BLOB NOT NULL,
    created_at_unix  INTEGER NOT NULL
);

-- ── 5. Meta ──────────────────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS schema_meta (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);

INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('version', '1');
