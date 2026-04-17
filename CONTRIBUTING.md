# Contributing to Mezaam

## Before you start

1. Read [`docs/00-vision.md`](docs/00-vision.md), [`docs/10-non-goals.md`](docs/10-non-goals.md), and [`docs/06-cost-budgets.md`](docs/06-cost-budgets.md).
2. If your change deviates from any decision in `docs/adr/`, open a new ADR first.
3. If your change touches `core/router/`, `core/cache/`, `workers/outreach/`, or adds a dependency, an ADR is required.

## PR checklist

See [`.github/pull_request_template.md`](.github/pull_request_template.md). CI will fail if budgets are broken or docs/ADRs are out of sync.

## Slash commands (Windsurf)

- `/check-alignment` — self-audit the current diff against vision + non-goals
- `/new-adr` — scaffold a new ADR
- `/cost-audit` — run cost tests vs `docs/06-cost-budgets.md`
- `/latency-audit` — run latency tests vs `docs/06-cost-budgets.md`
- `/drift-report` — diff code state against docs, flag divergences

## ADR process

1. Copy `docs/adr/_template.md` to `docs/adr/NNNN-title.md` (next number).
2. Fill Context / Decision / Consequences / Alternatives / Links.
3. Link it from the changing code in the PR body.
4. ADRs are immutable once merged; supersede via a new ADR referencing the prior one.

## Non-negotiables

- **No LLM call** outside `core/router/`.
- **No outbound messaging** outside the consent + template gate.
- **No streaks, badges, leaderboards, guilt copy, metric-based nudges.**
- **No new third-party provider** without an ADR.
- **No hardcoded secrets, ever.**
