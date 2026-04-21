# Incident Response Runbook

Binding. When an incident fires, open this file, start the checklist at the top, and don't skip steps.

## Severity ladder

| Severity | Examples | Paging | User notification |
|---|---|---|---|
| **P0** | plaintext memory content in logs; server-side decryption of user content; unauthorized release of a server shard; forbidden-dep PR merged to main | page on-call immediately | within 72h (GDPR Art 34) |
| **P1** | auth bypass; rate-limit bypass on `/v1/compliance/delete`; credential leak in CI artifacts | page on-call within 30 min | within 72h if user data touched |
| **P2** | denial-of-service on gateway; cache-harness gate regression; cost-harness gate regression | email next business morning | no direct user notice |
| **P3** | UI bug with no privacy or correctness impact | filed as an issue | no notice |

## First 30 minutes (every severity)

1. **Stop the bleed.**
   - Revert the offending commit or disable the deployment with the runbook-approved `fly scale count=0 <service>` command.
   - If a credential is in play, rotate it immediately via the cloud provider console. Do not email yourself the old credential.
2. **Preserve evidence.**
   - Snapshot current logs into an isolated bucket. Do NOT tail-grep production logs during an incident — pull the whole slice.
   - Freeze the affected Postgres branch (`pg_basebackup` to a time-stamped bucket).
3. **Declare severity** and open an incident channel. The first on-call person writes severity + one-line summary to the channel.
4. **Start a running scratchpad** under `docs/incidents/<YYYY-MM-DD>-<slug>.md`. One author until the all-clear; others comment, never edit.

## User notification (P0 / P1 with data touched)

1. Within **72 hours** of the moment the incident was declared P0/P1, email every affected user.
2. Email copy is pre-written in `docs/incidents/templates/breach-notification.md` (write this template before your first incident — not during).
3. Notification must state, in plain language:
   - What happened.
   - What data was involved — the user sees the ciphertext / embedding posture even on a worst-case event, because plaintext never leaves their devices.
   - What we're doing about it.
   - What the user can do (typically: nothing, because E2EE means the attacker got opaque bytes; sometimes: rotate trusted contacts).
4. Do NOT minimize. Do NOT say "out of an abundance of caution" — say what happened.

## Forbidden-dep / banned-copy PR merged to main

Treated as P0 for legal posture even if no user data moved.

1. Revert the PR on main. Re-run CI on the reverted branch to confirm the arch fitness checks go green.
2. If the PR was tagged in a release, yank the release and issue a point-release that omits it.
3. Write an incident note: `docs/incidents/<date>-banned-dep-<slug>.md`.

## Plaintext-in-logs discovery

Immediate P0.

1. `fly logs archive rm` the affected range across every region.
2. Issue `POST /v1/compliance/delete` for every user touched in that log window, as a precaution — the user can re-enroll.
3. Patch the logger that produced the plaintext. Add a unit test that asserts the class of log line we just saw is redacted.
4. Publish an incident report within 72h.

## Key rotation (server shard compromise suspected)

1. Generate a new server shard for every affected user. In `core/recovery/src/shamir.rs` terms: mint a fresh 2-of-3 set, store shard 1 as the new `server_shard`, send shard 2 back to the user's primary device over an authenticated channel, store shard 3 for social recovery.
2. Update `server_shard.provenance = 'rewrap_after_recovery'`.
3. If the old shard's existence is a confidentiality risk (rare — the master key requires another shard too), proactively null-write the old shard bytes first.

## Hard-delete verification

After any P0/P1 that required user hard-deletes:

1. Check `gdpr_deletion_ledger` for the expected number of rows.
2. For a spot check of 3 affected users, run:
   - `SELECT count(*) FROM memory WHERE user_id = ?` → must be 0.
   - `SELECT count(*) FROM relationship_interaction WHERE user_id = ?` → must be 0.
   - `SELECT count(*) FROM outreach_draft WHERE user_id = ?` → must be 0.
   - `SELECT count(*) FROM server_shard WHERE user_id = ?` → must be 0.
   - Cache: `redis-cli KEYS 'u:<id>:*'` → must return zero keys.
3. Capture the spot-check output in the incident report.

## Post-incident

Within 7 business days of the all-clear:

1. Post-mortem meeting. No names, no blame — actions only.
2. Write `docs/incidents/<date>-<slug>.md` with:
   - Timeline (UTC).
   - What was affected.
   - What we did.
   - What we're changing in the system to prevent recurrence (test, lint, runbook, or architecture change — preferably more than one).
3. File issues for each change-in-the-system item, tagged `incident-action`.
4. Validate the changes closed before the quarter ends.

## Related docs

- [`../05-privacy-security.md`](../05-privacy-security.md) — breach-notification policy this runbook operationalizes.
- [`../adr/0006-memory-quiz-recovery.md`](../adr/0006-memory-quiz-recovery.md) — recovery protocol the rotation step uses.
- [`field-test-protocol.md`](field-test-protocol.md) — overlaps with the post-incident update to OTel review.
