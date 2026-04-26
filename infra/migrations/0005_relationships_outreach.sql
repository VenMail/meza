-- 0005_relationships_outreach.sql
--
-- M4 — Relationships & Outreach.
--
-- Adds the tables that back the Rust `mezaam-relationships` and
-- `mezaam-outreach` crates when they swap from the in-memory reference
-- impls to a persistent backend. ADR 0013 has the "why" for every
-- shape; this file has the "what".
--
-- Invariants encoded here:
--   * `outreach_draft.status` is a closed set; transitions that violate
--     the state machine are caught at the application layer, but the
--     CHECK constraint guarantees no other values exist at rest.
--   * `relationship_interaction.depth` is bounded [0, 1] — the
--     on-device classifier promises normalized output; we assert it.
--   * Every draft references a `consent_grant_id` — there is no path
--     to create a draft without consent.
--   * Closeness and cadence are cached, not authoritative. The
--     authoritative source is the interaction log; these columns
--     materialize recomputed values so the scheduler can skip the
--     window walk when it's just taking a quick peek.

-- ---------------------------------------------------------------------
-- relationship_interaction
-- ---------------------------------------------------------------------
-- One row per recorded interaction between the user and a person. The
-- on-device classifier produces `depth` and `initiated_by_user`; the
-- server stores them verbatim (no free text, no message body).
--
-- Gapped index on (user_id, person_id, at) supports the scheduler's
-- tail-window query: "last N interactions for this person, ordered by
-- time."
CREATE TABLE IF NOT EXISTS relationship_interaction (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    person_id UUID NOT NULL,

    at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- True = user reached out; false = person reached out. Drives the
    -- reciprocity signal in closeness scoring.
    initiated_by_user BOOLEAN NOT NULL,
    -- Classifier output in [0, 1]. Bounded at insert time.
    depth REAL NOT NULL CHECK (depth >= 0.0 AND depth <= 1.0),

    CONSTRAINT rel_int_at_not_future CHECK (at <= now() + interval '1 minute')
);

CREATE INDEX IF NOT EXISTS relationship_interaction_user_person_at_idx
    ON relationship_interaction (user_id, person_id, at DESC);

-- ---------------------------------------------------------------------
-- closeness_snapshot
-- ---------------------------------------------------------------------
-- Materialized closeness score per (user, person). Recomputed by the
-- scheduler's maintenance pass; the gateway reads from here rather than
-- walking the full interaction log on every request.
--
-- `stale_at` is set whenever a new interaction lands for this
-- (user, person) pair; the scheduler recomputes when it sees a stale
-- row. Keeping stale rows around (rather than deleting them) lets the
-- UI render a best-effort closeness value during recompute latency.
CREATE TABLE IF NOT EXISTS closeness_snapshot (
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    person_id UUID NOT NULL,
    value REAL NOT NULL CHECK (value >= 0.0 AND value <= 1.0),
    recency REAL NOT NULL CHECK (recency >= 0.0 AND recency <= 1.0),
    depth REAL NOT NULL CHECK (depth >= 0.0 AND depth <= 1.0),
    reciprocity REAL NOT NULL CHECK (reciprocity >= 0.0 AND reciprocity <= 1.0),
    consistency REAL NOT NULL CHECK (consistency >= 0.0 AND consistency <= 1.0),
    median_gap_days REAL,
    computed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    stale_at TIMESTAMPTZ,
    PRIMARY KEY (user_id, person_id)
);

CREATE INDEX IF NOT EXISTS closeness_snapshot_user_value_idx
    ON closeness_snapshot (user_id, value DESC);

-- ---------------------------------------------------------------------
-- outreach_draft
-- ---------------------------------------------------------------------
-- One row per draft. Status values mirror `DraftStatus` in Rust.
CREATE TABLE IF NOT EXISTS outreach_draft (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    person_id UUID NOT NULL,
    -- Every draft traces to a specific consent grant.
    consent_grant_id UUID NOT NULL REFERENCES consent_grant(id) ON DELETE CASCADE,

    status TEXT NOT NULL CHECK (status IN (
        'pending_review', 'approved', 'sent', 'discarded', 'failed'
    )),

    -- The client-rendered body. Short — pre-approved templates + handle
    -- substitution keep these well under any reasonable cap.
    body TEXT NOT NULL CHECK (char_length(body) > 0 AND char_length(body) <= 4000),

    first_contact BOOLEAN NOT NULL DEFAULT false,

    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    error TEXT,

    -- Provider-issued id on successful delivery. Null for any non-sent state.
    provider_message_id TEXT,

    CONSTRAINT outreach_draft_terminal_has_finished CHECK (
        (status IN ('sent', 'discarded', 'failed')) = (finished_at IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS outreach_draft_user_status_idx
    ON outreach_draft (user_id, status);

CREATE INDEX IF NOT EXISTS outreach_draft_user_created_idx
    ON outreach_draft (user_id, created_at DESC);

-- ---------------------------------------------------------------------
-- nudge_suppression
-- ---------------------------------------------------------------------
-- Per (user, person) snooze records produced when the user dismisses a
-- nudge. The scheduler's maintenance pass prunes expired rows.
CREATE TABLE IF NOT EXISTS nudge_suppression (
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    person_id UUID NOT NULL,
    until TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (user_id, person_id)
);

CREATE INDEX IF NOT EXISTS nudge_suppression_until_idx
    ON nudge_suppression (until);

-- ---------------------------------------------------------------------
-- scheduler_counter
-- ---------------------------------------------------------------------
-- Per-user session + daily counters. Rolled by the Go scheduler worker's
-- maintenance pass (workers/scheduler/).
CREATE TABLE IF NOT EXISTS scheduler_counter (
    user_id UUID PRIMARY KEY REFERENCES "user"(id) ON DELETE CASCADE,
    per_session_count INTEGER NOT NULL DEFAULT 0 CHECK (per_session_count >= 0),
    per_day_count INTEGER NOT NULL DEFAULT 0 CHECK (per_day_count >= 0),
    day_bucket_utc DATE NOT NULL DEFAULT (now() AT TIME ZONE 'UTC')::date
);

COMMENT ON TABLE relationship_interaction IS
    'Per-interaction log that drives closeness + cadence. No message bodies.';
COMMENT ON TABLE closeness_snapshot IS
    'Materialized closeness score + cadence, recomputed by the scheduler.';
COMMENT ON TABLE outreach_draft IS
    'Consent-gated outreach drafts. Status machine: pending_review → approved → sent/failed; or → discarded.';
COMMENT ON TABLE nudge_suppression IS
    'User dismissals of nudges. Prunes via workers/scheduler/ maintenance.';
COMMENT ON TABLE scheduler_counter IS
    'Per-user session + daily nudge counts. Session cleared on app open; day rolled at UTC midnight.';
