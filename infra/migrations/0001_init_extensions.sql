-- 0001_init_extensions.sql
--
-- Enable the Postgres extensions Mezaam's memory spine depends on. See
-- ADR 0008 for the rationale (one datastore for vectors + graph).
--
-- Idempotent: re-running is safe. Every extension statement uses
-- `IF NOT EXISTS`. The `age` graph creation is guarded by an existence
-- check because AGE does not support `CREATE GRAPH IF NOT EXISTS`.

CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE EXTENSION IF NOT EXISTS vector;
CREATE EXTENSION IF NOT EXISTS age;

-- AGE requires this in the session for its openCypher helpers. Migrations
-- that use cypher() should issue this SET LOCAL before doing so. Leaving
-- it here as an explicit reminder.
LOAD 'age';
SET search_path = ag_catalog, "$user", public;

-- Named graph for Mezaam's people relationships. We keep a single graph
-- for v1; per-user sharding is an operational concern revisited post-M5.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM ag_catalog.ag_graph WHERE name = 'mezaam_people'
    ) THEN
        PERFORM ag_catalog.create_graph('mezaam_people');
    END IF;
END $$;

COMMENT ON EXTENSION vector IS
    'pgvector — 384-dim embeddings from bge-small-en-v1.5 (ADR 0009).';
COMMENT ON EXTENSION age IS
    'Apache AGE — people graph per ADR 0008.';
