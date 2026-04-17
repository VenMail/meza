# app/

Flutter client for Mezaam (iOS + Android, v1).

Populated in M0/M1 via `flutter create`. Until then, this directory is a placeholder; CI's Flutter job is skipped gracefully when `pubspec.yaml` is absent (see `.github/workflows/ci.yml`, which will fail if missing — regenerate with `flutter create .` when starting M1).

## Planned modules (under `lib/`)

- `features/onboarding/` — first 60s, voice-identity pick
- `features/companion/` — voice-first chat UI, avatar (Rive)
- `features/memories/` — timeline, person cards, moments
- `features/outreach/` — draft-preview-send flow
- `features/settings/` — consent, forget, export, delete
- `core/` — Rust bridge via `flutter_rust_bridge`
- `design/` — tokens, animations, haptics helpers

## Rules (from `.windsurf/rules/mezaam.md`)

- No direct LLM calls; talk only to the gateway over WSS/WebRTC.
- Banned UI copy (streaks, guilt) is CI-enforced — see `.github/workflows/budgets.yml`.
- No analytics SDK with default-on behavioral tracking.
