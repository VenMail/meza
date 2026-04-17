---
description: Self-audit the current branch diff against Mezaam vision, cost budgets, and non-goals
---

1. Read `docs/00-vision.md`, `docs/06-cost-budgets.md`, `docs/10-non-goals.md`, and `docs/02-cache-architecture.md`.
2. Run `git diff --name-only origin/main...HEAD` to list changed files.
3. For each changed file, answer in writing:
   - Does this change align with the 6 pillars in `00-vision.md`?
   - Does this change violate any item in `10-non-goals.md`?
   - Does this change affect any budget in `06-cost-budgets.md`? If yes, is the related test updated?
   - If the change is in `core/router/`, `core/cache/`, or `workers/outreach/`, is there a linked ADR?
4. Produce a short alignment report with sections: **Aligned**, **Concerns**, **Blockers**.
5. If any **Blockers**, stop and surface them to the user before continuing.
