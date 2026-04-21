# M5 Field Test Protocol

- **Duration:** 4 weeks per user.
- **Cohort size:** 20 users (target).
- **Success signal:** user, unprompted, describes Meza as "a friend" or "knows me."
- **Anti-signal:** user describes Meza as "another app" or "a journal."

This runbook is binding for every field-test cycle. Deviations require an ADR.

## Recruitment

1. Participants are recruited by founder outreach only — **no paid acquisition** (docs/10-non-goals.md).
2. Each participant signs a one-page consent that covers:
   - What Meza stores on-device vs on the server (ciphertext + embeddings, never plaintext).
   - What OTel signals we collect (latency, cost, cache hit rate, crash traces).
   - That weekly interviews are recorded with the participant's consent and destroyed after the cohort ends.
   - Right to withdraw at any time — triggers `/v1/memory/forget` with `EverythingForUser` scope.
3. Participants get a dedicated `MEZAAM_FIELD_TEST_USER_ID` tag on their OTel traces so cohort analysis doesn't co-mingle with general users.

## Week-by-week cadence

| Week | What happens | Data gathered |
|---|---|---|
| 0   | Setup + 60-sec wow onboarding in a 15-min session. Confirm consent. | Installation, voice pick, first memory |
| 1   | Free use. Weekly 15-min interview at end of week. | Interview transcript + OTel traces |
| 2   | Free use. Interview. | Interview transcript + OTel traces |
| 3   | Free use. Interview. Look for first "resurface wow" moment. | Interview transcript + OTel traces |
| 4   | Free use. Exit interview (30 min). Then full forget. | Exit interview transcript |

## Interview prompts

See [`field-test-interview-prompts.md`](field-test-interview-prompts.md) for the question library. **Never ask metric questions** ("how many times did you open it?"). Always qualitative.

Core weekly prompts (in order):

1. **Opener:** "What's on your mind this week about Meza?" (silent wait up to 20s)
2. **Unprompted phrasing:** "How would you describe Meza to a close friend?" (listen for "a friend," "knows me," "remembers")
3. **Moment prompt:** "Was there a moment this week where Meza surprised you, good or bad?"
4. **Pain prompt:** "Anything feel off? Anything you wished it did differently?"
5. **Closer:** "Would you open it tomorrow?" (gate on answer quality, not yes/no)

Exit-interview extras:

6. "Did Meza change how you thought about anyone in your life? Who, and how?"
7. "What would you miss if we turned it off tomorrow?"
8. "Was there a moment you wanted to forget something? Did forget feel real?"

## OTel trace review

After each interview, the researcher pulls that user's OTel traces for the week and looks for:

- **Latency anomalies** — p95 > 800ms on any non-L6 path. Each becomes a test case.
- **Cost anomalies** — any day over $0.15/DAU. Investigate which intents fired.
- **Cache hit-rate drop** — under 50% for >2 days in a row. Usually signals a `memory_version` bug.
- **"Plaintext in logs"** grep — zero tolerance. Any hit is a P0 — the build that produced it is recalled and the user is informed per the incident-response runbook.
- **Post-forget cache holds** — the 5-minute post-forget hold must be 100%. Any hit is a cache-invalidation bug.

The researcher writes a one-pager per user per week pairing the qualitative signal with the quantitative signal. Anomalies that land in more than one user's week become shared test cases.

## Success gate

At the end of week 4:

- Week-4 retention > 45% (i.e. at least 9 of 20 still opening Meza daily).
- Zero critical bugs carried from the cohort.
- At least **8 of 20** used an unprompted "a friend" / "knows me" phrase in interview.
- Zero participants reported feeling guilted, nudged too often, or shamed.
- No banned copy ("N days", "streak", "falling behind", etc.) observed in any Meza output during the cohort (automated check; any hit is a P0).

Falling short of any of these bars requires a written re-scope before M6 can open.

## Full-cycle end

1. Every participant's data is purged via `POST /v1/memory/forget` with `EverythingForUser` scope.
2. Interview recordings are destroyed (documents retained in anonymized, aggregated form).
3. Consent grants revoked.
4. OTel traces anonymized (user id rotated; no identifiable joining possible afterwards).
5. Cohort report written to `docs/field-tests/m5-<YYYY-MM>.md` — not in this repo for privacy, in the internal wiki.

## Related docs

- [`../04-psychology.md`](../04-psychology.md) — the behavioral design the test measures against.
- [`../05-privacy-security.md`](../05-privacy-security.md) — breach / recall protocol.
- [`../09-testing-strategy.md`](../09-testing-strategy.md) — where the field test sits in the full strategy.
- [`field-test-interview-prompts.md`](field-test-interview-prompts.md) — full prompt library.
