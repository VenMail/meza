---
trigger: always_on
description: Mezaam project guardrails — read before every non-trivial change
---

# Mezaam agent rules (workspace-scoped)

These rules apply to every session in the `mezaam` workspace. They take precedence over general instincts and must not be softened without an ADR.

## Always

- Before any non-trivial change, re-read `docs/00-vision.md`, `docs/06-cost-budgets.md`, and `docs/10-non-goals.md`.
- When touching the realtime path, also re-read `docs/02-cache-architecture.md` and `docs/03-voice-ux.md`.
- Prefer the smallest change that satisfies the requirement.
- Match existing patterns, naming, and architecture.

## Routing & providers

- **No LLM SDK may be imported outside `core/router/`.** If you need an LLM call somewhere else, call into the router.
- **No new third-party provider** (LLM, STT, TTS, DB, vendor) without an ADR in `docs/adr/`.
- **Do not hardcode model or provider names** outside `core/router/`. Use config.
- **No cloud call without a reason.** Every escalation past L4 must be justified in the router and logged for cost attribution.

## Cache

- All new response paths must go through the L0–L6 ladder in `core/router/`.
- Never cache an entry flagged `emotional` by L0.
- Never cache a response referencing a specific `person.id` without a `memory_version` stamp.
- L2 (cross-user) writes go through the PII classifier allowlist — and only offline, never from a live turn.

## Outreach

- All outbound messaging goes through `core/outreach/` and the consent + template gate.
- No HTTP client for messaging outside `core/outreach/`.
- Templates must be pre-approved before merge.

## UX & copy

- **No streaks, badges, leaderboards, XP, points.**
- **No guilt copy** ("you haven't...", "it's been X days..."). CI greps for these strings.
- **No metric-cited nudges in user-facing copy.**
- **No dark patterns** in consent, delete, downgrade flows.
- Nudges are emotion-framed (see `docs/04-psychology.md`).

## Privacy

- Server never sees plaintext content. Embeddings are computed on-device on **redacted** text.
- `forget` commands purge synchronously across memories, embeddings, and cache rows.
- No secrets in code, ever.

## Budgets

- If a change would break a number in `docs/06-cost-budgets.md`, stop, surface it, and either fix or propose a budget-change ADR.
- Do not edit `tools/budgets.toml` or `tools/provider-pricing.toml` without an ADR.

## Dependencies

- No dependency larger than 50 MB without an ADR.
- Forbidden substrings in manifests: `whatsmeow`, `mtproto`, `telethon`, `pyrogram`, `baileys`, `whatsapp-web`.
- No GPL/AGPL in the client.

## Testing

- New public Rust/Go functions ship with tests.
- New Flutter screens/components ship with widget tests.
- Do not delete or weaken tests.

## When unsure

Run `/check-alignment` or `/drift-report` before proceeding.
