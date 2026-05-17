# Relationship-Aware Email Assistant Completion Plan

## Beta Acceptance Bar

Mezaam is beta-ready only when the primary Gmail flow has no visible mock path:
connect Gmail, sync, command center, open thread, draft reply, approve send,
provider success, audit entry, local cache update, and refresh-safe recovery.

Every AI recommendation must include citations. Every outbound send must require
approval. Every queued action must either reach the provider or show a durable
failed state with retry/forget controls.

## Current Implementation Status

Completed or materially wired:

1. Durable client user ids replace per-launch `dev-*` ids.
2. Gmail OAuth tokens are stored through OS/browser secure storage with
   migration from legacy shared preferences.
3. Gmail accounts are registered with the gateway after OAuth and re-registered
   on app restart when refresh tokens exist.
4. Local `SyncEngine` is wired to the gateway through `GatewayMailApi`.
5. Search accepts Flutter's durable `user-*` tenant ids and no longer rejects
   non-UUID users.
6. Gateway TTS streams Cartesia audio successfully; web playback now primes
   audio on pointer gestures and has WebAudio plus HTML audio fallback.
7. Provider-backed apply paths cover archive, mark read, draft/send/reply,
   reply-all, forward, snooze best-effort, unsubscribe best-effort, supported
   task/reminder types, schedule meeting, and decline meeting.
8. Action plans are represented in briefing recommendations and surfaced in the
   client queue.
9. Mail disconnect now revokes server-held provider credentials, stops sync,
   clears local tokens/cache, and resets visible command-center state.
10. The local mail/contact/action cache now field-encrypts sensitive rows and
    preserves offline recall through keyed search tokens; raw SQLite no longer
    stores message subjects, previews, senders, account emails, task notes,
    contact profile PII, or queued outbound payloads in plaintext.
11. The command center distinguishes not-connected, first-sync-running,
    sync-failed, and up-to-date states, and reports capabilities instead of
    pretending an empty cache means an empty inbox.
12. The autonomy ledger records provider-confirmed actions with trigger source,
    risk, confidence, provider request/result metadata, redacted payloads, and
    user feedback state.
13. Relationship tiles open a first-pass profile sheet with current context,
    open-loop framing, suggested next move, and guardrails against invented
    relationship memory.
14. The command center now derives first-sync insight cards from the encrypted
    local cache: active project clusters, opportunity signals, open loops, and
    safe-clear candidates, each with a cited cached message.
15. Relationship profiles now include recent timelines and editable saved
    memory facts with local provenance and delete/forget controls.
16. Search now supports practical local filters for unread, inbox, attachment,
    and recent mail and explains why each result matched with a citation.
17. A local mail-understanding pass now extracts cited asks, outbound promises,
    deadlines, decisions, opportunities, friction/risk, and relationship tone
    guidance for command-center and relationship-profile surfaces.
18. Gateway search now accepts unread, inbox, attachment, sender/domain, and
    date filters; searches attachment filenames/keywords; and returns
    server-side why/citation/label metadata for every hit.
19. Deterministic local-understanding eval tests now cover hallucinated-action
    rejection, sender-vs-user promise separation, citation presence, confidence
    bounds, and extraction of commitments/decisions.
20. Gateway durable-understanding APIs now persist `UserProfile`,
    `RelationshipProfile`, `OrganizationProfile`, `Project`, `Commitment`,
    `Preference`, `ToneProfile`, `Opportunity`, `Decision`, and `MemoryFact`
    rows with citations, provenance, confidence, correction history, and
    soft-delete controls.
21. Relationship-profile saved facts now sync through the gateway durable
    understanding API and remote `MemoryFact` rows are merged back into the
    profile sheet, using the local relationship hash as the subject key.
22. Gateway understanding hydration now writes deterministic cited
    `RelationshipProfile`, `Project`, `Commitment`, `Opportunity`, and
    `Decision` rows from synced mail, and the client triggers hydration after
    first connect, manual refresh, and gateway sync.
23. Relationship saved-memory rows now expose correction history in the
    profile sheet, and GDPR export/delete includes gateway understanding rows
    plus correction events.

Important remaining gaps:

1. Outlook/Graph sync and apply paths are not implemented.
2. Production memory/search is not yet Postgres plus pgvector; SQLite FTS is
   still the practical search layer.
3. Relationship profiles are still partly heuristic; deterministic gateway
   hydration now writes cited server profiles from synced mail, but planner-led
   semantic retrieval and model-updated profile entities are not yet wired.
4. `mailmap`, `growth`, and parts of `soul` still contain stub adapters.
5. The planner is not yet a Responses API structured-output tool planner.
6. The autonomy ledger does not yet include model-versioned planner inputs or
   executable provider undo for every reversible action.
7. Model/eval tests for extraction quality, citations, unsafe-send prevention,
   and hallucination rejection are still missing.

## Implementation Order

### 1. Trust And Recovery

1. Adopt encrypted local storage.
   Status: field-level encryption is implemented for sensitive local cache
   rows, with keyed search tokens for offline recall and secure-storage key
   wrapping where the platform supports it. SQLCipher remains a later hardening
   option for full-file encryption.
2. Add account revoke handling: local token deletion, server sync stop, cache
   tombstone, and UI state reset.
   Status: implemented for Gmail/IMAP account rows and local cache reset.
3. Extend the action ledger table and API so every provider mutation records
   trigger, citations, risk, model version, provider request id, result, undo
   availability, and user feedback.
   Status: provider apply actions now record trigger, citations, risk,
   confidence, provider request/result metadata, undo availability, and
   feedback state. Planner model-version/input capture and provider undo remain.

### 2. First Ten Minutes

1. Add first-sync progress that reports capabilities rather than raw counts:
   mail connected, recent threads read, people mapped, commitments found,
   safe cleanup prepared.
   Status: implemented in the command center capability strip.
2. Hydrate command-center cards from real gateway deltas after first sync.
   Status: implemented through `GatewayMailApi` + `SyncEngine` on connect,
   resume, timer, manual sync paths, and local encrypted cache hydration.
3. Add fallback command-center messages for "sync still running" and "provider
   failed" that never pretend there is no mail.
   Status: implemented.
4. Make refresh and app resume idempotent: stored tokens, stored accounts,
   sync cursors, local cache, and failed queued actions must all survive.
   Status: implemented for Gmail credentials/account registration, sync cursors,
   encrypted local cache, pending outbound actions, and durable failed actions.

### 3. Understanding Layer

Implement durable entities with provenance:

1. `UserProfile`
2. `RelationshipProfile`
3. `OrganizationProfile`
4. `Project`
5. `Commitment`
6. `Preference`
7. `ToneProfile`
8. `Opportunity`
9. `Decision`
10. `MemoryFact`

Each entity needs confidence, source citations, last seen, correction history,
and deletion/export handling.

Status: a practical local-understanding layer is implemented for the current
Gmail beta surface. It derives cited asks, promises, deadlines, decisions,
opportunities, friction, and tone guidance from cached mail. The gateway now
has tenant-scoped durable entity tables plus `/v1/understanding/upsert`,
`/v1/understanding/list`, `/v1/understanding/correct`,
`/v1/understanding/corrections`, `/v1/understanding/hydrate`, and
`/v1/understanding/forget` APIs, with correction history and soft deletion.
User-saved relationship facts now upsert/delete through those APIs, remote
facts are merged into the relationship profile sheet, correction history is
visible from saved facts, and GDPR export/delete covers understanding rows.
Hydration writes deterministic cited relationship/project/commitment/
opportunity/decision rows after sync. Remaining work: planner-updated profiles,
model-derived preferences/tone profiles beyond heuristics, and semantic
retrieval over these rows.

### 4. Planner And Composer

1. Introduce a public `ActionPlan` API contract for all recommended actions:
   id, type, risk, confidence, requires approval, recipients, draft,
   provider ops, citations, reasoning summary, undo plan, expiration, and
   feedback state.
2. Move planning/drafting to OpenAI Responses structured outputs with retrieval
   and constrained tool calls.
3. Build composer context from thread, relationship profile, user tone,
   calendar availability, commitments, attachments, and explicit user intent.
4. Add send-safety tests that reject hallucinated context, unsupported
   commitments, missing citations, risky recipients, and silent sends.

### 5. Provider Completeness

1. Gmail: finish watch/history invalidation handling, labels, drafts, send,
   reply-all, forward, archive, mark read, snooze, unsubscribe, calendar
   proposal, meeting accept/decline, tasks/reminders, and undo where supported.
2. Outlook: implement Microsoft Graph delta, change notifications, sendMail,
   draft/reply/replyAll/forward, message move/read, categories, calendar, and
   tasks where available.
3. IMAP: keep read-mostly and honest about unsupported actions.

### 6. Search And Relationship Views

1. Replace search stubs with hybrid exact/FTS, semantic, contact/entity,
   date, attachment, and label filters.
   Status: local exact/token search, gateway FTS thread search, and practical
   unread/inbox/attachment/recent filters are wired. Gateway search now applies
   the same unread, inbox, attachment, sender/domain, and date filters, and it
   searches attachment filename/keyword FTS. Semantic vector retrieval, richer
   entity facets, label taxonomy, and full date-range UI remain.
2. Add "why this result" citations for every search hit.
   Status: user-facing search results now show why they matched and cite the
   cached sender/subject. Gateway hits now also return why/citation/labels
   directly, including attachment-match explanations.
3. Build relationship views with timeline, current context, open asks,
   promises, last touch, mutual projects, tone guidance, sentiment/friction,
   suggested next move, and guardrails for what would be odd to say.
   Status: relationship profiles now include cached timelines, open-loop
   framing, project labels, cited asks/promises/deadlines/decisions, heuristic
   tone guidance, friction/risk signals, suggested next move, saved user facts,
   correction history, fact delete controls, and guardrails. Organization
   profile UI, deeper sentiment, and semantic profile retrieval remain.

### 7. Evaluation And Tests

1. Golden path: new Gmail account -> first sync -> command center -> thread ->
   draft -> approve send -> provider success -> audit -> local update.
2. Failure paths: expired token, provider rate limit, invalid sync cursor,
   offline queued action, malformed MIME, failed send, undo unavailable, and
   rejection feedback.
3. Model evals: commitment extraction, relationship tiering, project
   clustering, draft quality, citation correctness, unsafe-send prevention,
   and hallucinated-context rejection.
   Status: deterministic client evals now cover local commitment/decision
   extraction, citation correctness, confidence bounds, and hallucinated-action
   rejection. Relationship tiering, project clustering, draft quality,
   unsafe-send prevention, and model-backed planner evals remain.
4. UI tests: onboarding, command center, relationship profile, composer,
   search, action queue, autonomy ledger, desktop and mobile breakpoints.
5. Privacy/security tests: secure tokens, encrypted cache, revoke stops sync,
   deleted memory excluded from retrieval, action logs avoid unnecessary
   secrets.
