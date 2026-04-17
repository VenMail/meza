---
description: Diff the current code state against docs and flag divergences
---

1. Read all files under `docs/` (especially `00`, `02`, `06`, `10`).
2. Walk `core/`, `workers/`, `app/` and check:
   - Any `use`/`import` of LLM SDKs (`openai`, `anthropic`, `groq`, `cerebras`, `google-genai`, `gemini`) outside `core/router/`.
   - Any outbound HTTP client outside `core/outreach/` that could send messages.
   - Any dependency matching the forbidden list in `docs/07-integrations.md`.
   - Any UI string containing banned copy ("streak", "points", "you haven't", "it's been N days").
   - Any file in `core/router/`, `core/cache/`, `workers/outreach/` changed in the last 30 commits without a matching ADR in `docs/adr/`.
3. Run `git log --since="14 days ago" --name-only --pretty=format:"%h %s" --no-merges` to survey recent changes.
4. Produce a drift report grouped by severity: **Blockers**, **Warnings**, **Observations**.
5. Propose fixes for each Blocker.
