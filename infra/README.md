# infra/

Deployment & environment configuration.

Populated as milestones bring services online.

## v1 plan

- **Early:** Fly.io (regions close to target users) or Railway for fast iteration.
- **Later:** Hetzner or AWS for controlled cost and EU data residency.
- **DB:** managed Postgres (Neon/Supabase Postgres/Timescale) with `pgvector` + `pg_trgm`; Apache AGE added when relationship queries land.
- **Redis:** managed (Upstash or Fly Redis) for session + hot cache.
- **Object store:** S3-compatible (Tigris, Cloudflare R2, or AWS S3).
- **Secrets:** Fly secrets early; Vault or cloud KMS later.
- **IaC:** Terraform modules under `terraform/`.
- **Observability:** OpenTelemetry Collector → Grafana Cloud (free tier) in v1.

## Environments

- `dev` — single-region, ephemeral, no real user data.
- `staging` — mirror of prod, seeded with synthetic traces.
- `prod` — M6+.

## Secrets

- No secrets in this directory, ever. Gitleaks enforces (`.github/workflows/ci.yml`).
