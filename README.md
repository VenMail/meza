# Mezaam

Voice-first relationship-aware email assistant and AI companion. Mezaam is
currently a Flutter app backed by a Rust gateway, local encrypted mail cache,
mail-understanding pipeline, release website, and supporting worker/infra
packages.

The repo is proprietary. Treat user mail, contacts, tokens, relationship memory,
and release-signing material as sensitive by default.

## Current State

As of May 17, 2026 the practical product surface is:

- Flutter client in `app/` for Android, web, and Windows-oriented builds.
- Android release metadata at `version: 0.4.7+11` with APK artifacts under
  `site/download/`.
- Public download/marketing site in `site/`, plus deployed static artifacts in
  `deploy/brainpad/`.
- Rust workspace in `core/` with gateway APIs for auth, mail sync, search,
  briefings, digest, recovery, TTS/STT relays, OAuth, understanding, and client
  diagnostics.
- Gmail/Venmail mail sync paths, Google OAuth callback polling for unreliable
  mobile deep links, and bounded baseline mailbox polling for new accounts.
- Flutter local mail store with field encryption, keyed search tokens, optional
  FTS5, account disconnect cleanup, and deterministic mail intelligence tables.
- Deterministic local mail intelligence for category, sender identity, open
  loop state, relationship/profile hints, project candidates, evidence, and
  citations.
- TTS playback paths for web and native PCM abstraction, with gateway streaming
  support.
- Go workers under `workers/` for ingest, scheduling, embedder migration, Gmail,
  WhatsApp export parsing, Venmail, and related background jobs.
- SQLite schemas and migrations under `infra/`.
- Architecture docs, ADRs, runbooks, and completion tracking under `docs/`.

Important known gaps:

- Outlook/Graph sync and apply paths are not implemented.
- Production memory/search is still not Postgres plus pgvector end-to-end;
  SQLite FTS/token search is the practical local path today.
- Relationship profiles and project detection are still partly heuristic.
- Some `mailmap`, `growth`, and `soul` adapters are still stubs.
- The planner is not yet a Responses API structured-output tool planner.
- More model/eval coverage is still needed for extraction quality, citations,
  unsafe-send prevention, and hallucination rejection.
- `flutter analyze` and strict pedantic clippy currently report lint debt even
  though the app, core, and worker test suites pass locally.

For the email-assistant acceptance bar and detailed backlog, read
[`docs/completion-plan.md`](docs/completion-plan.md).

## Repository Map

```text
app/        Flutter client, local storage, onboarding, mail UI, TTS/STT clients
core/       Rust workspace and gateway HTTP surface
workers/    Go background workers and ingest adapters
infra/      SQLite schemas and migrations
site/       Public website and downloadable release artifacts
deploy/     Brainpad/mezaam deployment bundle and service config
docs/       Product docs, ADRs, runbooks, and milestone/completion plans
tools/      Cost, latency, cache, and other developer harnesses
waitlist/   Waitlist server and deployment config
scripts/    One-off support scripts
```

## Read First

Before non-trivial work, read:

1. [`docs/00-vision.md`](docs/00-vision.md)
2. [`docs/10-non-goals.md`](docs/10-non-goals.md)
3. [`docs/06-cost-budgets.md`](docs/06-cost-budgets.md)
4. [`docs/02-cache-architecture.md`](docs/02-cache-architecture.md)
5. [`docs/completion-plan.md`](docs/completion-plan.md)

If your change conflicts with an ADR in [`docs/adr/`](docs/adr/), add a new ADR
that supersedes the old decision rather than silently drifting.

## Local Setup

Prerequisites used by the repo:

- Flutter stable, Dart, Android SDK/Gradle for app work.
- Rust stable for `core/` and `tools/` harnesses.
- Go 1.22 for `workers/`.
- SQLite tooling is useful for migration inspection.

Common commands:

```powershell
# Flutter
cd app
flutter pub get
dart format .
flutter analyze
flutter test

# Rust
cd ..\core
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all --locked

# Go workers
cd ..\workers
go vet ./...
go test ./...
```

Fitness harnesses from the repo root:

```powershell
cargo run -q --manifest-path tools/latency-harness/Cargo.toml --release -- --budgets tools/budgets.toml
cargo run -q --manifest-path tools/cost-harness/Cargo.toml --release -- --budgets tools/budgets.toml --pricing tools/provider-pricing.toml
cargo run -q --manifest-path tools/cache-harness/Cargo.toml --release -- --budgets tools/budgets.toml --gate steady
```

## App Notes

- The app version lives in [`app/pubspec.yaml`](app/pubspec.yaml).
- Local mail state is managed by [`app/lib/mail/mail_store.dart`](app/lib/mail/mail_store.dart).
- Deterministic mail classification lives in
  [`app/lib/mail/mail_intelligence.dart`](app/lib/mail/mail_intelligence.dart).
- Gateway calls are centralized in
  [`app/lib/api/gateway_client.dart`](app/lib/api/gateway_client.dart).
- The app should not call LLM providers directly. Route provider-backed
  reasoning through the gateway/core path.
- Never store populated tokens, mail cache databases, keystores, or production
  env files in git.

## Gateway Notes

- Gateway routing is assembled in [`core/gateway/src/app.rs`](core/gateway/src/app.rs).
- Google OAuth proxy/callback handling is in
  [`core/gateway/src/oauth_google.rs`](core/gateway/src/oauth_google.rs).
- Mail sync and provider-backed mail endpoints live in
  [`core/gateway/src/mail_sync.rs`](core/gateway/src/mail_sync.rs).
- Client diagnostics are accepted at `POST /v1/client/log`.
- Keep new provider integrations isolated and documented. New third-party
  providers or dependency-heavy choices need an ADR.

## Contributor Rules

- No hardcoded secrets.
- No LLM SDK imports outside `core/router/`.
- No outbound messaging HTTP outside the consent/template-gated outreach path.
- No unofficial WhatsApp/Telegram/scraping clients.
- No streaks, badges, leaderboards, guilt copy, or metric-based nudges.
- Do not weaken tests or delete guardrails to make a change pass.
- Keep user-facing recommendations cited when they derive from mail or memory.
- Require explicit approval before outbound sends.
- Keep generated release artifacts intentional. Do not commit local scratch logs,
  build intermediates, databases, keystores, or `.env` files.

Use [`CONTRIBUTING.md`](CONTRIBUTING.md) and
[`.github/pull_request_template.md`](.github/pull_request_template.md) for the
full PR checklist.

## Documentation Index

- [`docs/00-vision.md`](docs/00-vision.md) - vision and product pillars
- [`docs/01-architecture.md`](docs/01-architecture.md) - stack and services
- [`docs/02-cache-architecture.md`](docs/02-cache-architecture.md) - cache ladder
- [`docs/03-voice-ux.md`](docs/03-voice-ux.md) - voice UX principles
- [`docs/04-psychology.md`](docs/04-psychology.md) - behavioral design guardrails
- [`docs/05-privacy-security.md`](docs/05-privacy-security.md) - privacy/security model
- [`docs/06-cost-budgets.md`](docs/06-cost-budgets.md) - latency and cost budgets
- [`docs/07-integrations.md`](docs/07-integrations.md) - provider integrations
- [`docs/08-data-model.md`](docs/08-data-model.md) - entities and schemas
- [`docs/09-testing-strategy.md`](docs/09-testing-strategy.md) - testing strategy
- [`docs/10-non-goals.md`](docs/10-non-goals.md) - explicit non-goals
- [`docs/11-ui-ux-brief.md`](docs/11-ui-ux-brief.md) - UI/UX brief
- [`docs/12-milestones.md`](docs/12-milestones.md) - milestone roadmap
- [`docs/13-m2-scope.md`](docs/13-m2-scope.md) - memory-spine scope
- [`docs/14-meza-character.md`](docs/14-meza-character.md) - character direction
- [`docs/runbooks/`](docs/runbooks/) - operational and release runbooks
- [`docs/adr/`](docs/adr/) - architecture decision records

## License

Proprietary. All rights reserved.
