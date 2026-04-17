---
description: Scaffold a new ADR file using the template
---

1. List files in `docs/adr/` to find the next ADR number (highest `NNNN-*.md` + 1).
2. Ask the user for a short title (hyphenated, lowercase).
3. Copy `docs/adr/_template.md` to `docs/adr/NNNN-<title>.md`.
// turbo
4. Fill in the `Date` field with today's date and `Status: Proposed`.
5. Open the new ADR and ask the user for: Context, Decision, Consequences, Alternatives considered.
6. Update `docs/adr/README.md` index with the new entry in the Index section.
