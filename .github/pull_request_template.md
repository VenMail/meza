# Pull Request

## Summary

<!-- One paragraph: what and why. Link the ADR if applicable. -->

## Alignment checklist

- [ ] I have read `docs/00-vision.md` and `docs/10-non-goals.md`.
- [ ] This change does not move Mezaam toward any non-goal.
- [ ] No new LLM SDK imports outside `core/router/`.
- [ ] No new outbound HTTP for messaging outside `core/outreach/`.
- [ ] No new third-party provider or dependency >50 MB without a linked ADR.
- [ ] No streaks / badges / guilt copy / metric-cited nudges introduced.
- [ ] No secrets hardcoded.

## Budgets

- [ ] `/cost-audit` — $/DAU within `docs/06-cost-budgets.md` target.
- [ ] `/latency-audit` — p95 per path within budget.
- [ ] Cache hit-rate floor for the current milestone still met.
- [ ] If a budget moved, an ADR is linked below.

## Tests

- [ ] Unit tests added / updated.
- [ ] Integration tests added / updated (if applicable).
- [ ] Fitness functions still pass.
- [ ] No tests deleted or weakened.

## ADR

<!-- Link any ADR added by this PR, or "n/a" with reason -->

## Screenshots / traces

<!-- For UI or latency-sensitive changes -->
