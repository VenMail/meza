-- 0007_growth_persona.sql
--
-- Growth engine schema (career timeline, social presence, persona profile).
--
-- Design decisions:
--   * `career_event` is append-only: corrections add a new row that sets
--     `superseded_by`; the application never updates titles in place.
--   * `social_presence` is a snapshot table: one row per user, upserted by
--     the Venmail worker after each scan. The JSONB `platforms` column is
--     an array of {kind, activity_level, profile_url_hint} objects.
--   * `persona_profile` is a singleton per user, refreshed on user request
--     under an explicit consent grant. `wikipedia_title` is null for private
--     individuals.
--   * `growth_recommendation` caches the most recent recommendation; the
--     application overwrites on each regeneration. TTL enforcement is in
--     the gateway (24 h), not in the DB.
--   * None of these tables store raw email bodies or plaintext PII. The
--     `career_event.title` and `organisation` values are the LLM's
--     structured output over already-redacted text — they may still contain
--     residual information but have passed the redaction pipeline.
--
-- Extends `consent_grant.channel` allowlist to include 'venmail'.
-- Extends `consent_grant` data-type allowlist to include the three new
-- types; the column is JSONB so no schema change is required there.

-- ── 1. Extend channel CHECK constraint on consent_grant ──────────────────

ALTER TABLE consent_grant
    DROP CONSTRAINT IF EXISTS consent_grant_channel_check;

ALTER TABLE consent_grant
    ADD CONSTRAINT consent_grant_channel_check
    CHECK (channel IN ('gmail', 'wa_export', 'photo_library', 'venmail'));

-- ── 2. Venmail token storage ─────────────────────────────────────────────
-- Stores the Venmail agent bearer token for each user, encrypted with the
-- user's data-key (same pattern as Gmail refresh tokens in 0004).
-- The plaintext token NEVER appears in this table.

CREATE TABLE IF NOT EXISTS venmail_credential (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- ma-vm_{prefix}_{secret} encrypted with user data-key (AES-256-GCM).
    token_ciphertext BYTEA NOT NULL,
    -- Scopes granted at issuance (JSON array: ["inbox:read","thread:read"]).
    scopes          JSONB NOT NULL DEFAULT '[]'::jsonb,
    issued_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at      TIMESTAMPTZ,
    revoked_at      TIMESTAMPTZ,
    UNIQUE (user_id)
);

-- ── 3. Career events ─────────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS career_event (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    -- One of: job_offer, promotion, new_role, client_win, project_launch,
    -- publication, conference, award, partnership, funding_round, speaking, other.
    kind            TEXT NOT NULL,
    -- LLM-extracted title (≤ 60 chars). Already passed redaction pipeline.
    title           TEXT NOT NULL,
    -- Organisation name from LLM output. May be "REDACTED" or empty.
    organisation    TEXT NOT NULL DEFAULT '',
    -- Unix epoch of the email timestamp (not the extraction time).
    occurred_at     TIMESTAMPTZ NOT NULL,
    -- Extraction confidence [0, 1].
    confidence      REAL NOT NULL CHECK (confidence BETWEEN 0.0 AND 1.0),
    -- Opaque thread id from the ingest channel (e.g. Venmail thread UUID).
    source_ref      TEXT NOT NULL DEFAULT '',
    -- Corrections: if this event is superseded, points to the newer row.
    superseded_by   UUID REFERENCES career_event(id),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    consent_grant_id UUID REFERENCES consent_grant(id)
);

CREATE INDEX IF NOT EXISTS career_event_user_occurred
    ON career_event (user_id, occurred_at DESC)
    WHERE superseded_by IS NULL;

-- ── 4. Social presence snapshot ──────────────────────────────────────────

CREATE TABLE IF NOT EXISTS social_presence (
    user_id         UUID PRIMARY KEY REFERENCES "user"(id) ON DELETE CASCADE,
    -- JSONB array of SocialPlatform objects:
    -- [{"kind":"linkedin","activity_level":2,"profile_url_hint":"https://..."}]
    platforms       JSONB NOT NULL DEFAULT '[]'::jsonb,
    scanned_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ── 5. Persona profile ───────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS persona_profile (
    user_id             UUID PRIMARY KEY REFERENCES "user"(id) ON DELETE CASCADE,
    -- One of: private, emerging_public, public_figure.
    tier                TEXT NOT NULL DEFAULT 'private'
        CHECK (tier IN ('private', 'emerging_public', 'public_figure')),
    -- Wikipedia article title if found.
    wikipedia_title     TEXT,
    -- First 300 chars of the Wikipedia extract. Displayed to the user for
    -- confirmation only; never used as memory.
    public_bio_snippet  TEXT,
    refreshed_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ── 6. Growth recommendation cache ───────────────────────────────────────

CREATE TABLE IF NOT EXISTS growth_recommendation (
    user_id         UUID PRIMARY KEY REFERENCES "user"(id) ON DELETE CASCADE,
    -- JSONB matching the GrowthRecommendation wire type.
    recommendation  JSONB NOT NULL,
    generated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ── 7. Row-level security (same pattern as 0002) ─────────────────────────

ALTER TABLE career_event          ENABLE ROW LEVEL SECURITY;
ALTER TABLE social_presence       ENABLE ROW LEVEL SECURITY;
ALTER TABLE persona_profile       ENABLE ROW LEVEL SECURITY;
ALTER TABLE growth_recommendation ENABLE ROW LEVEL SECURITY;
ALTER TABLE venmail_credential    ENABLE ROW LEVEL SECURITY;

-- Application role can only see its own user's rows.
-- The app connects as `mezaam_app`; adjust to match your deployment.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_roles WHERE rolname = 'mezaam_app'
    ) THEN
        CREATE ROLE mezaam_app;
    END IF;
END
$$;

CREATE POLICY career_event_user_isolation ON career_event
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY social_presence_user_isolation ON social_presence
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY persona_profile_user_isolation ON persona_profile
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY growth_recommendation_user_isolation ON growth_recommendation
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);

CREATE POLICY venmail_credential_user_isolation ON venmail_credential
    FOR ALL TO mezaam_app
    USING (user_id = current_setting('app.current_user_id')::uuid);
