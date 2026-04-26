-- 0003_people_graph.sql
--
-- People graph via Apache AGE. See ADR 0008.
--
-- Design notes:
--   * Person nodes carry NO PII server-side. `display_handle_ciphertext`
--     is optional and opaque; the client holds the name↔id map. Server
--     sees only the id.
--   * Relationship edges carry a small allowlisted `kind` string
--     ('partner', 'parent', 'friend', 'coworker', ...). The allowlist is
--     enforced client-side; server accepts the string but nothing else.
--   * `closeness` and `cadence_days` land here because M4 uses them, but
--     they are populated by a worker (workers/scheduler/) and are opt-in.

-- AGE graph `mezaam_people` was created in 0001. This migration adds the
-- vertex and edge label metadata so openCypher statements can reference
-- them without upsert churn.

LOAD 'age';
SET search_path = ag_catalog, "$user", public;

-- Person vertex label. Properties stored as JSONB on the vertex:
--   { user_id, person_id, display_handle_ciphertext, closeness_score,
--     cadence_days, last_contact_at }
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM ag_label
        WHERE name = 'person' AND graph = (
            SELECT graphid FROM ag_graph WHERE name = 'mezaam_people'
        )
    ) THEN
        PERFORM create_vlabel('mezaam_people', 'person');
    END IF;
END $$;

-- Relationship edge label. Properties: { kind, strength, user_id }
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM ag_label
        WHERE name = 'relationship' AND graph = (
            SELECT graphid FROM ag_graph WHERE name = 'mezaam_people'
        )
    ) THEN
        PERFORM create_elabel('mezaam_people', 'relationship');
    END IF;
END $$;

-- Mirror table for common attributes we want to index with plain SQL.
-- AGE is great for traversals but weak at secondary indexes; a small
-- mirror lets us answer "closest 20 people to user X" in O(log n).
CREATE TABLE IF NOT EXISTS person_attrs (
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    person_id UUID NOT NULL,
    -- Closeness in [0, 1]; NULL means unknown / not computed yet.
    closeness REAL,
    -- Optimal cadence between contacts, in days. NULL = unspecified.
    cadence_days INTEGER,
    last_contact_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, person_id),
    CONSTRAINT closeness_bounded CHECK (closeness IS NULL OR (closeness >= 0 AND closeness <= 1)),
    CONSTRAINT cadence_positive CHECK (cadence_days IS NULL OR cadence_days > 0)
);

CREATE INDEX IF NOT EXISTS person_attrs_user_closeness_idx
    ON person_attrs (user_id, closeness DESC NULLS LAST);
CREATE INDEX IF NOT EXISTS person_attrs_user_last_contact_idx
    ON person_attrs (user_id, last_contact_at NULLS FIRST);

COMMENT ON TABLE person_attrs IS
    'Mirror of AGE person vertex attributes for SQL-indexed queries. '
    'AGE remains the source of truth for the GRAPH shape; this table '
    'caches scalar attributes for closeness-weighted retrieval.';
