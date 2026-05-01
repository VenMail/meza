# Mezaam Mail Client — Deep Review & Remediation Plan

## Context

Mezaam is a personal-assistant mail client targeting Garry Tan (President, YCombinator) as the
showcase user. The product promise:

- News briefings, career/work briefings, inbox briefings.
- Each briefing card is a **dense summary** that group-summarizes up to **20 mails** of
  subjects, importance-sorted. Subjects are already summaries — the card synthesizes across
  them, it does NOT produce per-mail mini-summaries. Tapping the card drills to the per-email
  level.
- **Summary style is named-and-grouped:** name well-known contacts and active conversations
  inline as one-clause atoms; cluster the long tail by geography or category. Worked example:
  > "Marcel says he's ready. Leon appreciates your advice. George wants to meet this week.
  > Susan asked for $150,000. 3 other contacts inquiring about your health. New mail from
  > 10 new contacts in Nigeria and San Francisco."
- Cap is **20 mails per category per day-bucket**.
- Multi-day grouping triggers when EITHER volume>20 OR last_visit>24h.
- Apple-grade architecture: accuracy, voice, auto-drafting, suggested actions, mail reputation
  score + sender info that doesn't compete with main content.
- **IP-country decode of every inbound mail** is critical product surface: distinguishes
  "10 new contacts" from "10 new contacts in Lagos" and feeds the trust/reputation badge.

This plan documents what's built, where it diverges from the promise, and a remediation roadmap
covering all three milestones (P0 + P1 + P2). Output of a three-axis audit (Flutter UI, Rust
briefing pipeline, gateway sync/OAuth/IMAP).

---

## End-to-end UX flow — the three-level navigation model

The inbox is read **as a stack of three nested levels**, all scrollable, all consistent across
the Deck / Scroll / Classic view modes. Every navigation gesture is reversible with a single
swipe-back. No modal popups for content; the full screen IS the content.

### Level 1 — Briefing cards (the daily glance)

- Three cards per day-bucket (Personal · Career · News & Interests). Each card carries the
  named/grouped atoms from A1.
- Cards displayed in `BriefingDeck` (voice-first, 3 cards swipeable horizontally) or
  `BriefingScrollView` (read-first, vertical paging with parallax) — same data, two surfaces.
- Header chip on each card shows `mail_count_total` ("Career — 20 of 47 today") with a tap
  affordance to expand the cap if user wants more depth.
- **The 20-cap is customizable per user** (`UserPreferences.briefing_card_cap` int default 20,
  range 5–50). Stored in `accounts` table; sent with each briefing call.
- Down-swipe / tap on the card body → Level 2 for that category + day-bucket.

### Level 2 — Per-email summary stream + recommended action cards

When user taps a card or a specific atom, transition to a vertically scrollable feed of
**EmailSummaryCard** widgets, one per `source_mail_id` from the bucket. Two card kinds
intermixed in importance order:

1. **EmailSummaryCard** — for every mail. Contents:
   - Sender row: avatar + display name + voice tag if known + tier dot + small geo line
     ("Lagos · NG", subtle).
   - Subject (single line, full).
   - **Body summary** (≤80 words, generated lazily on first open and cached). Uses the same
     atomize prompt, just expanded.
   - Meta line: time received, attachment count, thread count, DKIM/SPF/DMARC pass icon.
   - Down arrow → Level 3 (full mail details).
2. **RecommendedActionCard** — appears immediately after the EmailSummaryCard for any mail
   the inbox judges actionable. Contents:
   - Action verb header ("Reply to George", "Decline politely", "Decide on Susan's bridge",
     "Snooze until Monday", "Unsubscribe — 12 newsletters from this sender this month").
   - Pre-drafted body if applicable (≤3 sentences, rendered as editable text).
   - Three CTAs: **Send / Edit & send / Skip**. Long-press Send → silent send; tap Send →
     2-second undo countdown.
   - "Why?" tap-disclosure → small panel referencing the relationships.md / memory.md / open
     ask that triggered the suggestion. Auditability for the user.

The Level 2 stream is itself bucketed by `named_atoms` first, then by `grouped_atoms`. Group
headers visible ("Checking in (3)", "New founders, Lagos (5)") with their own
RecommendedActionCard — bulk action ("Reply 'Thanks for reaching out, please use my Calendly'
to all 8 SF VC intros") that user can review before sending.

### Level 3 — Full mail / conversation view

- **Single-responder thread or one-off mail:** existing `EmailDetailView` extended.
- **Multi-responder conversation (≥3 distinct senders):** new `ConversationView`.
  Contextual handling required:
  - Threading by `In-Reply-To` / `References` chain on Gmail, plus heuristic threading on
    IMAP using normalized subject + within-window-of-time when those headers are missing.
  - Header strip lists all participants with their relationship tier badges and last-spoken
    timestamps ("Marcel spoke 2h ago · Leon 3d ago · 4 others").
  - Body shows threaded messages, oldest at top, with **per-participant collapse**: tap a
    name in the header strip to filter to only their replies.
  - Quoted text auto-collapsed; smart "show 3 quoted lines" affordance.
  - Single composer at bottom. **Reply-to-all by default** (multi-responder default), reply-to-
    one is a long-press option. The recommended-action draft, if any, is preloaded.
  - Side rail: timeline of decisions/dates/numbers extracted from the conversation
    ("Apr 23: Marcel committed to fellowship", "Apr 22: Susan asked $150K"). Pulled from
    `memory.md` for that thread.

### Cross-level consistency

- All three levels share the same color palette, typography (HankenGrotesk + Fraunces), motion
  curves (240ms easeOutCubic), haptic patterns.
- A persistent breadcrumb `Career › Today › Susan Albright › full thread` lives at the
  top-left of Level 2 and Level 3 (tap segment to jump back to that level).
- Every transition is a single shared-axis push. No modals. No popups.
- Voice mode (TTS reading) works at every level: Level 1 reads `spoken_line`, Level 2 reads
  individual `body_summary`s, Level 3 reads quoted-stripped thread text.

### What "the inbox is constantly aware" means concretely

- **relationships.md** updated weekly + on-demand → who matters and how.
- **memory.md** rebuilt at start of every briefing call (5-min cache) → what's in flight.
- **Pipeline pre-pass** (atomize.rs) cross-references both before any LLM call → named-vs-
  grouped split is ALWAYS done with full context.
- **Recommended action engine** (A10 below) consults both docs to generate Level 2 action
  cards.
- **Autonomous action engine** (A11 below) operates only within a strictly bounded set of
  actions Garry has whitelisted in settings — never silently sends mail without double opt-in.

---

## Worked example — 20 inbox mails → one career card

This is the spec by example. Every architectural decision below traces to producing this
output from this input.

### Input (Garry Tan's inbox, last 24h, career category, after Phase 0 dedup)

| # | From | Domain | Subject | Country | Known? | Active thread? | Score |
|---|---|---|---|---|---|---|---|
| 1 | Marcel Renoir | mistral.ai | Re: Founder fellowship — I'm ready to commit | FR | yes (close) | yes | 10 |
| 2 | Leon Ng | a16z.com | Re: Your note on the Series A pacing — appreciate this | US | yes (peer) | yes | 9 |
| 3 | George Hotz | comma.ai | Coffee this Thursday or Friday? | US | yes (peer) | new | 9 |
| 4 | Susan Albright | rippling.com | Following up — $150K bridge ask | US | yes (founder) | yes | 9 |
| 5 | Daniel Ek | spotify.com | How are you holding up? | SE | yes (close) | new | 7 |
| 6 | Aileen Lee | cowboy.vc | Hope you're doing well | US | yes (peer) | new | 7 |
| 7 | Patrick Collison | stripe.com | Checking in | IE | yes (close) | new | 7 |
| 8 | Adaeze Okwu | flutterwave.com | YC W26 application — quick intro | NG | no | new | 6 |
| 9 | Tunde Lawal | paystack.com | Investment thesis — Lagos fintech | NG | no | new | 6 |
| 10 | Chiamaka Eze | piggyvest.com | Founder pitch deck attached | NG | no | new | 6 |
| 11 | Ada Nwosu | bambooapp.com | Application — YC W26 batch | NG | no | new | 6 |
| 12 | Kenneth Aluko | kuda.com | Quick intro from Lagos | NG | no | new | 5 |
| 13 | Maya Chen | sequoiacap.com | Curious about your AI thesis | US (SF) | no | new | 6 |
| 14 | Raj Patel | benchmark.com | Intro request | US (SF) | no | new | 6 |
| 15 | Sarah Lin | foundersfund.com | Coffee in SF? | US (SF) | no | new | 6 |
| 16 | Marcus Holt | coatue.com | Quick chat next week | US (SF) | no | new | 5 |
| 17 | Priya Anand | greylock.com | YC alum intro | US (SF) | no | new | 5 |
| 18 | Helena Park | accel.com | YC office hours — request | US (SF) | no | new | 5 |
| 19 | David Cho | indexvc.com | Brief intro — emerging fund | US (SF) | no | new | 4 |
| 20 | Nina Reyes | bondcap.com | Pitch — bond/credit AI | US (SF) | no | new | 4 |

### Expected card output

```json
{
  "id": "briefing-career",
  "category": "career",
  "headline": "Career — 20 of 47 today",
  "spoken_line": "Marcel ready to commit on the fellowship. Leon appreciated your Series A note. George wants coffee Thursday or Friday. Susan circled back on the 150K bridge. Daniel, Aileen, and Patrick checking in. Five new founders pitching from Lagos. Eight new VC intros from San Francisco.",
  "day_buckets": [
    {
      "day_label": "Today",
      "day_start_unix": 1745539200,
      "day_end_unix": 1745625600,
      "mail_count_total": 47,
      "mail_count_shown": 20,
      "summary_150": "Marcel ready. Leon thanks. George wants Thu/Fri. Susan: 150K. Daniel/Aileen/Patrick checking in. 5 new from Lagos. 8 new from SF.",
      "named_atoms": [
        {"contact": "Marcel Renoir",   "atom": "ready to commit",          "mail_id": "gmail:m1"},
        {"contact": "Leon Ng",         "atom": "appreciates your advice",  "mail_id": "gmail:m2"},
        {"contact": "George Hotz",     "atom": "wants Thu/Fri coffee",     "mail_id": "gmail:m3"},
        {"contact": "Susan Albright",  "atom": "asked for $150K",          "mail_id": "gmail:m4"}
      ],
      "grouped_atoms": [
        {"label": "checking in",          "count": 3, "names": ["Daniel Ek","Aileen Lee","Patrick Collison"], "mail_ids": ["gmail:m5","gmail:m6","gmail:m7"]},
        {"label": "new founders, Lagos",  "count": 5, "geo": "NG", "city": "Lagos",         "mail_ids": ["gmail:m8","gmail:m9","gmail:m10","gmail:m11","gmail:m12"]},
        {"label": "new VC intros, SF",    "count": 8, "geo": "US", "city": "San Francisco", "mail_ids": ["gmail:m13","gmail:m14","gmail:m15","gmail:m16","gmail:m17","gmail:m18","gmail:m19","gmail:m20"]}
      ],
      "source_mail_ids": ["gmail:m1","gmail:m2", "...",  "gmail:m20"],
      "top_senders": ["Marcel Renoir","Leon Ng","George Hotz"]
    }
  ],
  "dive_in_prompts": [
    "What did Susan say about the bridge?",
    "Which Lagos founders look strongest?",
    "Should I reply to George before tomorrow?"
  ],
  "mood": 3
}
```

### Algorithm distilled from the example

1. **Classify each mail's role in the summary**:
   - `named_atom` — sender is in `relationships.md` AND has a concrete actionable verb in the
     subject/body (commit, ready, ask for X, want to meet, deadline). One short clause per mail.
   - `named_grouped` — sender is in `relationships.md` BUT the message is small-talk / check-in
     (≤ 1 score-point urgency, no action). Cluster as `"checking in", count: 3, names: [...]`.
   - `unknown_grouped` — sender NOT in `relationships.md`. Cluster by `(intent_label, country,
     city)` from IP-country decode + intent classifier. Examples: `"new founders, Lagos"`,
     `"new VC intros, SF"`, `"new press from London"`.

2. **Importance ladder** (decides which atoms get named, which get grouped, which fall under
   the 20-cap):
   1. Score from Pass 1 (1-10).
   2. Known-relationship boost (+2 if in `relationships.md` close-tier, +1 peer-tier).
   3. Active-conversation boost (+1 if `In-Reply-To` matches an open thread in `memory.md`).
   4. Action_needed (boolean) breaks ties.
   5. `received_at_unix DESC`, then `id ASC` for full determinism.

3. **150-char vs 40-80 word forms.** `summary_150` is the **screen** card; `spoken_line` is
   the **read-aloud** version (longer, includes verbs, avoids slashes/dashes that don't speak
   well). Both are LLM-emitted but constrained by the named/grouped atoms which the runtime
   provides — so the LLM only writes the prose, not the facts.

---

## What's actually built today

### Frontend — Flutter (`app/lib/briefings`, `app/lib/mail`)

- **OAuth + token store** — Google PKCE flow ([app/lib/mail/oauth_google_client.dart](app/lib/mail/oauth_google_client.dart)),
  tokens in `shared_preferences` (unencrypted on Windows preview).
- **Sync engine** — Pull `/v1/mail/delta` → upsert. Push outbound queue oldest-first with
  idempotency keys. Distinguishes transient/permanent failures
  ([app/lib/mail/sync_engine.dart](app/lib/mail/sync_engine.dart)).
- **Offline store** — sqflite + FTS5 (Porter on subject/preview/from). Schema v1: accounts,
  threads, messages, attachments, sync_cursor, outbound_queue. SHA-256 verified attachment cache
  with 20 MB LRU ([app/lib/mail/mail_store.dart](app/lib/mail/mail_store.dart),
  [app/lib/mail/attachment_cache.dart](app/lib/mail/attachment_cache.dart)).
- **Three view surfaces** sharing one `BriefingSet`:
  - `BriefingDeck` — voice-first flashcard swipe ([app/lib/briefings/briefing_deck.dart](app/lib/briefings/briefing_deck.dart))
  - `BriefingScrollView` — read-first horizontal paging with parallax
    ([app/lib/briefings/briefing_scroll_view.dart](app/lib/briefings/briefing_scroll_view.dart))
  - `ClassicMailView` — list, date range, summarise unread
    ([app/lib/briefings/classic_mail_view.dart](app/lib/briefings/classic_mail_view.dart))
- **Email detail** — Tovbase trust badge + recommended reply
  ([app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart)).

### Backend — Briefings (`core/briefings/src`)

7-pass pipeline in [core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs):

1. **Phase 0** — Gmail `messages.list` (≤150 unread), parallel metadata, rule-based bulk classify
   via `mezaam_triage::classify`, dedup against `BriefedItemStore` (72h TTL).
2. **Pass 1 — Triage** — single Groq call assigns score 1-10 + category (personal / career /
   news_interests) + relationship map. Top **15 per category** kept
   ([core/briefings/src/passes/triage.rs](core/briefings/src/passes/triage.rs)).
3. **Phase 2a/b/c** — full body fetch (≤45 emails, 4k char cap), attachment download + extract
   (PDF/DOCX/PPTX, ≤10, 3k char cap), link fetch (≤15 URLs, 3k char cap).
4. **Pass 2 / Pass 3** — conditional doc + link summarisation (parallel, batched 8 per LLM call).
5. **Passes 4-6** — three parallel synthesis calls, one per category, 120-180 word dense
   paragraphs ([core/briefings/src/passes/synthesis.rs](core/briefings/src/passes/synthesis.rs)).
6. **Pass 7** — final card LLM call → 3 `BriefingCard` (personal, career, news_interests).
   Citation IDs **injected post-parse** from pipeline's deterministic set
   ([core/briefings/src/passes/cards.rs:52-62](core/briefings/src/passes/cards.rs)) — clever guard
   against LLM hallucinating IDs and poisoning the dedup ledger.

### Backend — Sync / OAuth / IMAP (`core/gateway/src`)

- **Gmail sync** — `messages.list?labelIds=INBOX&q=newer_than:30d`, metadata-only headers, 5-min
  poll, watermark via `sync_cursor.last_server_seq`
  ([core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs)).
- **IMAP sync** — last 100 of INBOX, UID-based dedup
  ([core/gateway/src/imap_sync.rs](core/gateway/src/imap_sync.rs)).
- **OAuth Google** — PKCE S256, refresh window 60s, postMessage + deep-link callback
  ([core/gateway/src/oauth_google.rs](core/gateway/src/oauth_google.rs)).
- **OAuth Venmail** — proxy to external Venmail OTP API
  ([core/gateway/src/oauth_venmail.rs](core/gateway/src/oauth_venmail.rs)).
- **Storage** — SQLite `message_envelope` (id, account_id, thread_id, message_uid,
  rfc5322_message_id, subject, body_preview, from_address/domain, unread, has_attachments,
  sent/received_at_unix, server_seq).

---

## Findings — where reality diverges from the promise

Severity ladder: **P0 = blocks ship to Garry**, **P1 = first-impression hit**, **P2 = polish**.

### P0 — blocks ship

1. **Wrong cap and no importance-aware truncation.**
   Pipeline keeps top **15** per category. Promise is **20 per category per day-bucket**. Card
   `body` is "2 sentences", not the **150-char dense single-string** the product calls for.
   No deterministic importance ordering surfaced into the card structure.
   - `top_by_category(.., 15)` in [core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs)
   - `BriefingCard.body` free-form in [core/briefings/src/flashcards.rs](core/briefings/src/flashcards.rs)

2. **No "since last visit" temporal awareness.**
   `BriefedItemStore` tracks per-email re-brief TTL (72h), not per-user "last briefing time". A
   9am briefing and a 3pm briefing on the same day surface the same set, regardless of mail that
   arrived between. No "what's new since you last looked", which we need both as a freshness
   signal AND as a multi-day-bucket trigger.
   - [core/briefings/src/pipeline.rs:98-121](core/briefings/src/pipeline.rs)

3. **No multi-day grouping.** Output is a flat 3-card structure. Day buckets (today / yesterday
   / earlier) do not exist in the model or the pipeline. Required whenever volume exceeds 20
   in a category OR last visit was >24h ago.
   - `BriefingSet { generated_at_unix, spoken_intro, cards }` —
     [core/briefings/src/flashcards.rs](core/briefings/src/flashcards.rs)

4. **No mark-as-read / unread / archive path.** `mail_store.dart` stores `unread` but exposes no
   mutator and no UI affordance writes it. Users can read briefings but cannot action mail. This
   is a core mail-client gap that will be felt within seconds of Garry opening the app.
   - [app/lib/mail/mail_store.dart](app/lib/mail/mail_store.dart)

5. **OTP / sensitive-data leakage into briefing text.** Triage and synthesis send raw subject +
   body snippets to the LLM, which can re-emit 2FA codes, password reset links, account numbers
   verbatim into the spoken card. No regex pre-filter, no redaction.
   - [core/briefings/src/passes/synthesis.rs](core/briefings/src/passes/synthesis.rs)

6. **Conversation threading absent in UI.** Store has `thread_id` and `listThread()`, gateway
   stores Gmail `threadId`, but `EmailDetailView` always shows a single envelope. IMAP path also
   doesn't parse `In-Reply-To` / `References` so cross-provider threading is impossible.
   - [app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart),
     [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs)

7. **No newsletter / bulk classification surfaced to UI.** Phase 0 rule-based classifier exists
   but its output is not persisted to `message_envelope`. Briefing surfaces newsletters on equal
   footing with personal mail; classic view has no filter.
   - [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs) (no
     `is_newsletter`/`list_id`/`precedence` columns).

### P1 — first-impression hits

8. **RFC 2047 encoded subjects not decoded.** `=?utf-8?B?...?=` stored verbatim. International
   senders show as gibberish.
   - [core/gateway/src/mail_sync.rs:959](core/gateway/src/mail_sync.rs)

9. **OAuth token refresh window of 60s is too tight.** A sync that takes >50s past the refresh
   threshold races into `invalid_grant`. Should be 600s.
   - `TOKEN_REFRESH_WINDOW_SECS = 60` —
     [core/gateway/src/mail_sync.rs:35](core/gateway/src/mail_sync.rs)

10. **No IMAP `UIDVALIDITY` check.** RFC 3501 §2.3.1.1 requires it. Server reset → duplicate
    rows.
    - [core/gateway/src/imap_sync.rs](core/gateway/src/imap_sync.rs)

11. **Hard 30-day Gmail cutoff.** `q=newer_than:30d` hardcoded. Garry hasn't opened the app for
    a month → older mail silently invisible.
    - [core/gateway/src/mail_sync.rs:829](core/gateway/src/mail_sync.rs)

12. **`MAX()` in `sync_cursor` UPSERT** silently discards lower seq updates after schema
    migrations or seq resets. Should be `excluded.last_server_seq` or accompanied by a versioning
    field.
    - [core/gateway/src/mail_sync.rs:896](core/gateway/src/mail_sync.rs)

13. **Recommended reply has no "send / edit / dismiss" CTA.** `_ReplyBlock` renders read-only.
    User must copy-paste into a separate composer.
    - [app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart)

14. **No DKIM/SPF/DMARC parsing.** `digest.rs:305` hardcodes `true`. Sender reputation cannot
    distinguish authenticated mail from spoofs — a credibility gap for an "intelligence" product.
    - [core/gateway/src/digest.rs:305](core/gateway/src/digest.rs)

15. **No offline / sync-state indicator.** UI silently reads cache. User mistakes stale data for
    live data.
    - [app/lib/app/app_shell.dart](app/lib/app/app_shell.dart)

16. **HTML body strip is regex-based** (`<[^>]+>`). Mangles tables, lists, links. Use
    `flutter_html` for render path or `html` parser for plaintext extract.
    - [app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart)

17. **Tovbase trust badge competes for header real estate** on narrow widths and shows raw
    score `0` when sparse. Needs subtler treatment (icon + tier word, hide score until score >
    threshold; hover/longpress for detail).
    - [app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart)

### P2 — polish

18. Non-deterministic tiebreak when triage scores tie (HashMap iteration order).
    [core/briefings/src/pipeline.rs:622-630](core/briefings/src/pipeline.rs)
19. No body-truncation marker — LLM doesn't know it's seeing a clipped body.
    [core/briefings/src/body_extract.rs:22-28](core/briefings/src/body_extract.rs)
20. No `.ics` calendar invite extraction.
    [core/briefings/src/attachment_extract.rs](core/briefings/src/attachment_extract.rs)
21. Pagination broken in classic view (`limit: 200` hardcoded, in-memory date filter).
    [app/lib/briefings/classic_mail_view.dart:299-312](app/lib/briefings/classic_mail_view.dart)
22. Venmail bearer token in **query string** (logs leak).
    [core/gateway/src/oauth_venmail.rs:206](core/gateway/src/oauth_venmail.rs)
23. IMAP attachment detection by `format!("{bs:?}")` debug-string heuristic — fragile.
    [core/gateway/src/mail_sync.rs:1362](core/gateway/src/mail_sync.rs)
24. Tokens unencrypted at rest in `shared_preferences` (Windows preview limitation, but needs a
    secure-storage path before non-preview ship).
    [app/lib/mail/token_store.dart](app/lib/mail/token_store.dart)
25. JS escape in OAuth callback only handles `\` and `"` — not enough if `code` /
    `error_description` ever carries `<` or `>`.
    [core/gateway/src/oauth_google.rs:490-491](core/gateway/src/oauth_google.rs)

### Note — claim corrected during verification

The sync agent flagged `general_purpose::URL_SAFE.decode` in [core/gateway/src/mail_sync.rs:1300](core/gateway/src/mail_sync.rs)
as a bug. **It is not.** Gmail API returns message-body data as base64url; `URL_SAFE` is the
right engine. Leaving as-is.

---

## Knowledge documents — `personality.md`, `relationships.md`, `memory.md`

Three flat docs, all client-cached and passed back per briefing call so the pipeline stays
stateless. Versioned independently — bump on rebuild.

### `personality.md` — already exists

`PersonalityDoc` in [core/briefings/src/personality.rs](core/briefings/src/personality.rs).
≤400 words, six sections, built once from ~20 important + ~40 recent emails. **No changes
needed for this milestone.**

### `relationships.md` — NEW (P0)

A who's-who the briefing pipeline reads to decide named-vs-grouped. Format:

```markdown
# Relationships

Last rebuilt: 2026-04-25T09:00:00Z
Built from: 6 months of mail, 412 distinct contacts, top 80 retained.

## Close
- Marcel Renoir <marcel@mistral.ai> — co-founder peer, Paris. Active fellowship deal. Voice tag: "Marcel"
- Daniel Ek <daniel@spotify.com> — long-running monthly check-in. Voice tag: "Daniel"
- Patrick Collison <patrick@stripe.com> — quarterly catch-ups. Voice tag: "Patrick"

## Peers
- Leon Ng <leon@a16z.com> — investor peer, currently advising on Series A pacing
- George Hotz <george@comma.ai> — coffee cadence ~6w
- Aileen Lee <aileen@cowboy.vc>
- Susan Albright <susan@rippling.com> — open ask: $150K bridge

## Founders we're tracking
- (rolled up from YC batches; up to 30 names with one-line context)

## Vendors / service
- (rolled up; rarely named in briefings, almost always grouped)
```

**Build inputs:**
- 6 months of mail (gateway query, paginated).
- For each contact: count of inbound + outbound, last interaction, average reply latency,
  thread count.
- Closeness score from existing `mezaam_relationships::closeness_score`.
- Personality.md "Who matters" section for hint on names to keep.

**Build trigger:**
- First-time on signup.
- Recurring weekly (Sunday) via cron.
- On-demand via `POST /v1/relationships/build`.

**Storage:** SQLite blob `personality_artifact(user_id, kind='relationships', md, version,
generated_at_unix)`; client caches and passes via the same channel as `personality.md`.

**Pipeline consumption:** Pass 1 already produces a `relationship_map: Vec<RelationshipEntry>`;
**augment** that with relationships.md tier + voice_tag fields so Pass 7 can name people the
way Garry himself names them ("Patrick" not "Patrick Collison").

### `memory.md` — NEW (P0)

A short live document of **active conversations + open asks + recent decisions**. The "what's
in flight right now" companion to relationships.md's "who's who".

```markdown
# Memory

Last updated: 2026-04-25T09:00:00Z

## Active conversations
- Marcel Renoir — fellowship commit. Last reply: 2026-04-23. Awaiting his confirmation.
- Susan Albright — $150K bridge. Asked 2026-04-22. Action: decide by Apr 30.
- Leon Ng — Series A pacing thread. Garry advised 2026-04-21; Leon thanked 2026-04-25.

## Open asks (on Garry)
- Susan: bridge decision (Apr 30)
- George Hotz: confirm Thu vs Fri coffee
- YC alum intros backlog: 8 founders waiting on intro reply

## Recently closed
- Daniel Ek check-in — replied Apr 18. No action.
```

**Build inputs:**
- `mezaam_memory` snippets (already have a redacted store).
- Last 14 days of threads with status `awaiting_reply` or `active_thread` from Pass 1's
  relationship-map output.
- Outbound queue — anything sent in last 7 days with no reply yet.

**Build trigger:** rebuilt at the start of every briefing call (cheap; no LLM, just SQL +
template). Cached for 5 minutes to avoid recompute on rapid re-fetch.

**Pipeline consumption:** passed verbatim into Pass 7 system prompt under
`# Memory — active conversations`. Pass 7 weights named_atoms by membership in this doc:
contacts mentioned in `## Active conversations` get +1 importance boost.

---

## IP-country decode — sender geography

Critical product surface for the "10 new contacts in Lagos / 8 in San Francisco" output.

### Source — `Received` header chain

Every inbound email carries one or more `Received:` lines. The first (closest to the sender)
typically contains the originating IP:

```
Received: from mail.flutterwave.com (mail.flutterwave.com [102.165.16.42])
        by mx.google.com with ESMTPS id ...
        for <garry@mezaam.app>;
        Wed, 24 Apr 2026 14:12:08 -0700 (PDT)
```

Gateway currently fetches Gmail in `format=metadata` with header allowlist (FROM, TO,
SUBJECT, DATE) — `Received` headers are NOT collected.

### Implementation

1. **Header collection.** Extend the Gmail metadata header list in
   [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs) to include `Received`,
   `Authentication-Results`, `List-Unsubscribe`, `List-ID`, `Precedence`, `Auto-Submitted`,
   `Reply-To`, `Return-Path`, `Message-ID`, `In-Reply-To`, `References`. (Header-only fetch is
   still cheap — these don't trigger full body retrieval.)
2. **IP extraction.** Parse the FIRST `Received:` line that contains a public IP literal in
   square brackets (matches `[... \d+\.\d+\.\d+\.\d+ ...]` or IPv6 form). Skip private ranges
   (RFC1918, fc00::/7, 169.254/16, 100.64/10 CGNAT). Skip well-known cloud egress (AWS SES,
   SendGrid, Mailgun, Mandrill, Postmark) — those are mail relays not sender geography; fall
   through to the next `Received` line. Maintain an allowlist of relay CIDR ranges.
3. **GeoIP lookup.** Use MaxMind GeoLite2 City (free, monthly DB). Embed reader in gateway,
   refresh DB via cron. Resolve IP → `(country_iso2, region, city, latitude, longitude)`.
4. **Persistence.** Add columns to `message_envelope`:
   - `origin_ip TEXT NULL` (kept for audit, pruned after 30 days)
   - `origin_country TEXT NULL` (ISO-2)
   - `origin_city TEXT NULL`
   - `origin_relay TEXT NULL` (e.g., "sendgrid", "google_mx") — for transparency when geo
     lookup falls back to relay rather than originator
5. **Fallback chain.**
   1. First public-IP `Received` line that is NOT a known relay → that geo.
   2. If only relay IPs found → use sender domain WHOIS country (cached, lazy).
   3. If WHOIS unknown → `null`. Briefing summary groups as "10 new contacts" (no geo).
6. **Privacy.** `origin_ip` redacted from all LLM prompts. Only country + city ever reach the
   LLM. Audit trail in DB only.

### Surfacing in UI / briefings

- **Trust badge:** "Sender from Lagos · DKIM ✓" subtle line under the trust tier. Hide when
  geo is unknown.
- **Briefing grouping atoms:** `unknown_grouped` clustering uses `(intent_label, country,
  city)` as the key. City fallback to country if mixed within a country.
- **Reputation signal:** mismatch between sender domain country (WHOIS) and origin country
  (Received) → minor flag in trust badge (e.g., domain registered in NG, sent from RU).

### Library + DB choice

- `maxminddb` crate for GeoLite2.
- `whois-rust` for WHOIS country, with disk cache.
- Embed GeoLite2-City.mmdb in gateway image (~70 MB); update via a side-cron pulling from
  MaxMind monthly. Acceptable size for the gateway container; alternative is a separate geo
  microservice (out of scope for this milestone).

---

## Recommended approach — sequenced remediation

Sequenced by user-perceived blast radius and dependency order, not by effort.

### Milestone A — "Garry can use it for one morning without flinching"

Target: P0-1 through P0-7. Without these the demo collapses.

- **A1. Reshape `BriefingCard` to day-bucketed named/grouped atoms + 20-cap.**
  - New wire shape (Rust + Dart in lockstep):
    ```
    BriefingSet {
      generated_at_unix,
      previous_briefing_unix,      // for "since last visit" rendering
      spoken_intro,
      cards: [BriefingCard],
    }
    BriefingCard {
      id, category, headline, spoken_line,   // spoken_line drawn from atoms
      mood, dive_in_prompts,
      day_buckets: [DayBucket],              // always ≥1
    }
    DayBucket {
      day_label,                             // "Today" | "Yesterday" | "Mon Apr 21" | "Apr 14–20"
      day_start_unix, day_end_unix,
      mail_count_total,                      // true count of category mails landing in this bucket
      mail_count_shown,                      // ≤20 — what we surface
      summary_150,                           // ≤150 char dense summary, drawn from atoms
      named_atoms: [NamedAtom],              // ≤4 — named contacts with verb clauses
      grouped_atoms: [GroupedAtom],          // rolled-up tail — known check-ins + unknown geo groups
      source_mail_ids: [String],             // ≤20, importance-sorted
      top_senders: [String],                 // ≤3 — header chip
    }
    NamedAtom {
      contact: String,                       // voice tag from relationships.md ("Marcel")
      atom: String,                          // ≤8-word verb-led clause ("ready to commit")
      mail_id: String,                       // for tap dive-in
      reason_tier: enum { Action, ActiveThread, OpenAsk, CheckIn },
    }
    GroupedAtom {
      label: String,                         // "checking in" | "new founders, Lagos" | "newsletters"
      count: u32,
      names: Option<Vec<String>>,            // ≤5 names if known-contact group ("Daniel, Aileen, Patrick")
      geo: Option<{country, city}>,          // populated for unknown-contact groups via IP decode
      mail_ids: Vec<String>,
    }
    ```
  - **Importance ladder** (also drives named/grouped split — see "Worked example" above):
    1. Pass 1 LLM score (1-10).
    2. Known-relationship boost (+2 close-tier, +1 peer-tier) from `relationships.md`.
    3. Active-conversation boost (+1) if mail's `In-Reply-To` matches an open thread in
       `memory.md`.
    4. action_needed boolean breaks ties.
    5. `received_at_unix DESC`, then `id ASC` — full determinism.
  - **Named-vs-grouped policy** (deterministic Rust pre-pass, runs BEFORE Pass 7):
    - Sender in `relationships.md` AND verb-leading subject/snippet AND adjusted score ≥ 7
      → `named_atom`.
    - Sender in `relationships.md` BUT lower score (small talk, "checking in", "hope you're
      well") → bucket into `grouped_atoms[label="checking in", names=[…]]`.
    - Sender NOT in `relationships.md` → bucket into `grouped_atoms` keyed by
      `(intent_label, country, city)` from IP-country decode + a small intent classifier.
    - Cap: ≤4 `named_atoms` per bucket; rest of known senders roll into "checking in".
  - **LLM role** in Pass 7 narrows: given deterministic atoms, write `summary_150`,
    `spoken_line`, `headline`. LLM does NOT pick named-vs-grouped, does NOT invent atoms.
    Atoms produced by new module `core/briefings/src/passes/atomize.rs`.
  - **Atom verb extraction** uses one batched LLM call per category (≤4 named candidates per
    bucket → ~12 inputs per category total), prompt: "Convert `(subject, snippet)` to
    ≤8-word verb-led clause. Examples: 'ready to commit', 'wants Thu/Fri coffee', 'asked for
    150K bridge'." Temperature 0.
  - **Citation injection** extends the existing `inject_cited_ids` pattern: `source_mail_ids`,
    `named_atoms[].mail_id`, `grouped_atoms[].mail_ids` all injected post-parse from the
    deterministic atomize pre-pass — never trust the LLM to emit IDs.
  - Files: [core/briefings/src/flashcards.rs](core/briefings/src/flashcards.rs),
    [core/briefings/src/passes/cards.rs](core/briefings/src/passes/cards.rs),
    [core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs),
    new `core/briefings/src/passes/atomize.rs`,
    [app/lib/briefings/briefing_model.dart](app/lib/briefings/briefing_model.dart),
    [app/lib/briefings/briefing_deck.dart](app/lib/briefings/briefing_deck.dart),
    [app/lib/briefings/briefing_scroll_view.dart](app/lib/briefings/briefing_scroll_view.dart),
    [app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart).

- **A2. "Since last visit" cursor.**
  - Add `last_briefing_unix` per `(tenant_id, category)` to `BriefedItemStore`.
  - Pipeline filter for "new since last visit" runs **before** the 20-cap selection. If `now -
    last_briefing_unix < 24h` and unread arrival count fits in one bucket, emit single `Today`
    bucket. Otherwise day-bucket (see A3).
  - Returned `BriefingSet.previous_briefing_unix` lets UI render "since 09:42" / "since
    yesterday".
  - Files: [core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs),
    [core/gateway/src/briefings.rs](core/gateway/src/briefings.rs),
    [app/lib/briefings/briefing_model.dart](app/lib/briefings/briefing_model.dart).

- **A3. Multi-day grouping with combined trigger.**
  - Trigger if **either** `mail_count_in_category > 20` **or** `now - last_briefing_unix > 24h`.
  - Bucket strategy:
    - Last 48h → day-of-week buckets (`Today`, `Yesterday`).
    - 2-7 days ago → individual day buckets (`Mon Apr 21`).
    - >7 days ago → week roll-up (`Apr 14–20`).
  - Each bucket independently caps at 20 mails (per category per bucket). If more than 20 hit a
    bucket, take the top 20 by importance and set a `mail_count` reflecting the true count so UI
    can show "20 of 47".
  - Files: [core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs).

- **A4. Mark read / unread / archive.**
  - Add `markRead(id)`, `markUnread(id)`, `archive(id)` to
    [app/lib/mail/mail_store.dart](app/lib/mail/mail_store.dart) — local optimistic update +
    push-queue entry.
  - Gateway endpoint `POST /v1/mail/apply` already exists for outbound ops
    ([core/gateway/src/mail_sync.rs:588](core/gateway/src/mail_sync.rs)). Wire ops through Gmail
    `users.messages.modify` (`removeLabelIds: ["UNREAD"]`, etc).
  - UI: gesture (swipe-left = archive, long-press = mark-read) on every list item; persistent in
    detail view top-right.

- **A5. Sensitive-data redaction before LLM.**
  - Pre-LLM filter helper `briefings::redact::scrub(text)` — 6-digit codes after `code|otp|verification`,
    Bearer tokens, JWT shapes, password-reset URL paths. Redact to `[redacted]` and log a
    counter.
  - Hook into [core/briefings/src/passes/synthesis.rs](core/briefings/src/passes/synthesis.rs)
    `push_email_block` and `triage.rs` snippet path.

- **A6. Conversation thread view.**
  - New `ConversationView` widget consuming `MailStore.listThread(threadId)`.
  - On IMAP sync path, parse `In-Reply-To` + `References`; populate `thread_id` from
    canonical-message hash so threads survive across providers.
  - Files: new `app/lib/briefings/conversation_view.dart`,
    [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs).

- **A7. Surface bulk / newsletter / list classification.**
  - New columns: `is_bulk BOOLEAN`, `list_id TEXT`, `unsubscribe_url TEXT`.
  - Persist Phase 0 classifier output + parsed `List-Unsubscribe`.
  - Briefing pipeline: bulk mail goes only to `news_interests` (never `personal` / `career`).
  - UI: chip + "Unsubscribe" affordance in detail view.

- **A8. Build `relationships.md` + `memory.md` and wire into Pass 7.**
  - **relationships.md builder** — new endpoint `POST /v1/relationships/build`. Pulls 6 months
    of mail, computes per-contact stats (inbound/outbound count, last interaction, avg reply
    latency, thread count), runs `mezaam_relationships::closeness_score`, formats as markdown
    (Close / Peers / Founders / Vendors). LLM fills role hints + voice tags from a single
    structured prompt; cached to `personality_artifact(kind='relationships')`.
  - **memory.md builder** — pure-template Rust function. Reads:
    - Last Pass 1 relationship_map output for active threads (status `active_thread` /
      `awaiting_reply`).
    - `mezaam_memory` snippets for "open asks" and "recently closed".
    - Outbound queue for "sent, no reply yet".
    - Renders ≤200 lines markdown. Built per briefing call (5-min cache).
  - **Pipeline wiring** — both docs passed into Pass 7 system prompt; atomize pre-pass uses
    `relationships.md` to decide named-vs-grouped (A1).
  - **Client cache** — both docs returned to client alongside personality.md, cached under
    `briefing_artifacts/`, sent back on every briefing call so gateway stays stateless.
  - Files: new `core/gateway/src/relationships_doc.rs`, new
    `core/gateway/src/memory_doc.rs`, [core/briefings/src/passes/cards.rs](core/briefings/src/passes/cards.rs),
    [core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs),
    [app/lib/briefings/briefing_model.dart](app/lib/briefings/briefing_model.dart).

- **A9. IP-country decode of inbound mail.**
  - **Header collection.** Extend Gmail metadata header allowlist in
    [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs) to include `Received`,
    `Authentication-Results`, `List-Unsubscribe`, `List-ID`, `Precedence`, `Auto-Submitted`,
    `Reply-To`, `Return-Path`, `Message-ID`, `In-Reply-To`, `References`. IMAP path
    similarly fetches these via `BODY.PEEK[HEADER.FIELDS (...)]`.
  - **Origin IP extraction.** Walk `Received:` chain top-to-bottom, take first public IP NOT
    in known relay CIDR allowlist (AWS SES, SendGrid, Mailgun, Mandrill, Postmark, Google MX,
    Outlook, Mimecast). Skip RFC1918, fc00::/7, 169.254/16, 100.64/10. Implementation in new
    `core/gateway/src/origin_ip.rs`.
  - **GeoIP.** `maxminddb` crate + GeoLite2-City.mmdb embedded in gateway image
    (~70 MB). Monthly refresh cron. Resolve → `(country_iso2, region, city, lat, lon)`.
  - **WHOIS fallback.** When all `Received` IPs are relays, fall back to `whois-rust` query
    on sender domain → registrant country. Disk-cached, lazy.
  - **Persistence.** Add to `message_envelope`:
    - `origin_ip TEXT NULL` (audit only, pruned at 30d)
    - `origin_country TEXT NULL`
    - `origin_city TEXT NULL`
    - `origin_relay TEXT NULL` (transparency when geo lookup is via relay)
  - **Privacy.** `origin_ip` never reaches LLM. Country + city only.
  - **UI surface.** Trust badge subline: "Sender from Lagos · DKIM ✓". Briefing
    `grouped_atoms` use `(country, city)` for unknown-contact clustering ("new founders,
    Lagos"). Reputation flag when `whois_country != origin_country`.
  - Files: new `core/gateway/src/origin_ip.rs`,
    [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs),
    [core/gateway/src/imap_sync.rs](core/gateway/src/imap_sync.rs),
    new schema migration adding the four columns,
    [app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart).

- **A10. Recommended-action engine — Level 2 action cards.**
  - New module `core/gateway/src/recommendations.rs`. Inputs per mail:
    - Pass 1 output (score, urgency, action_needed, status).
    - relationships.md tier + open-asks from memory.md.
    - User preference policy (whitelist of action kinds the user has opted into).
  - Output: optional `RecommendedAction { kind, rationale, body_draft, confidence }`. Kinds:
    `reply`, `reply_to_all`, `decline`, `accept_meeting`, `propose_time`, `forward_to`,
    `archive`, `snooze`, `unsubscribe`, `mark_done`, `add_to_memory`. Each kind has a
    deterministic template + an LLM polish step for the body when one is needed.
  - **Confidence calibration.** Three tiers: `high` (auto-show with prefilled body), `medium`
    (show as suggestion chip, body generated on tap), `low` (suppressed unless user expands
    the bucket).
  - Wire into briefing response so client receives recommendations alongside cards. New field
    `EmailSummaryCard.recommendation: Option<RecommendedAction>` filled in lazily on first
    Level 2 open (per-card, not per-briefing — keeps initial briefing call fast).
  - Files: new `core/gateway/src/recommendations.rs`,
    [core/gateway/src/briefings.rs](core/gateway/src/briefings.rs),
    new `app/lib/briefings/email_summary_card.dart`,
    new `app/lib/briefings/recommended_action_card.dart`,
    new `app/lib/briefings/conversation_view.dart`.

- **A11. Autonomous action engine — strictly bounded.**
  - **Premise:** the inbox can act on Garry's behalf, but ONLY within an explicit whitelist.
    No silent-send for replies. Conservative defaults.
  - Whitelist (settable in `UserPreferences.autonomous_actions`):
    - `auto_archive_bulk` — newsletters more than 14 days old, no opens. Default ON.
    - `auto_label_intent` — apply Gmail labels `mezaam/news`, `mezaam/career`, `mezaam/personal`
      based on Pass 1 category. Default ON.
    - `auto_unsubscribe_dismissed` — when user has dismissed the same newsletter 3+ times,
      auto-trigger `List-Unsubscribe`. Default OFF, opt-in.
    - `auto_decline_spam_pitches` — for unknown senders pitching with no prior thread, send a
      one-line "thanks, I'll review and revert if interested" template. Default OFF.
    - `auto_calendar_propose` — when a sender asks for a meeting, propose 3 slots from
      Garry's calendar. Default OFF, opt-in (calendar-scope OAuth required).
  - All autonomous actions logged to a `autonomous_action_log(account_id, kind, mail_id,
    payload, executed_at, undoable_until)` table; a single "Mezaam took 4 actions" chip in
    Level 1 expands to an audit list with one-tap undo for 24h after each action.
  - **No autonomous action ever sends a fresh email to a human.** Replies, even templated
    ones, always go through `Reply` recommendation card with explicit user click. The autonomous
    set is limited to actions on mail that already exists (label, archive, unsubscribe).
  - Files: new `core/gateway/src/autonomous.rs`,
    [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs) (apply hook),
    new `app/lib/briefings/autonomous_audit_view.dart`,
    new schema migration for `autonomous_action_log`.

### Milestone B — "It feels accurate and trustworthy"

P1 items. Tackle in this order:

- **B1.** RFC 2047 subject decoder — add `mailparse::dheaders::decode_value` or a small custom
  decoder behind `decode_subject(raw: &str) -> String`.
- **B2.** Refresh window 60 → 600 seconds + jitter (±60s) on the 5-min sync tick.
- **B3.** IMAP `UIDVALIDITY` tracking. Add column, compare on each SELECT, full re-sync on
  mismatch.
- **B4.** Replace hardcoded `newer_than:30d` with adaptive `newer_than:{ days_since_last_sync + 7 }d`,
  clamped to [7, 365].
- **B5.** Fix `MAX()` UPSERT — drop the MAX wrap or version the cursor. Use
  `excluded.last_server_seq` with a comment about the previous behaviour.
- **B6.** Recommended reply CTA: "Use this draft" (opens composer prefilled) / "Refine" /
  "Dismiss". Track engagement signal for prompt tuning.
- **B7.** DKIM/SPF/DMARC parsing — read `Authentication-Results` header, persist three booleans;
  surface badge "verified sender" in UI.
- **B8.** Sync-state banner in `AppShell` (last pulled, online/offline, retry button).
- **B9.** HTML body — switch from regex strip to `flutter_html` for render and the `html`
  package's parser for plaintext extraction.
- **B10.** Trust badge redesign: small tier icon + word, hide numeric score under threshold,
  full panel only on tap.

### Milestone C — Polish

All P2 items in a single sweep (one combined release):

- **C1.** Deterministic tiebreak in triage when scores match — secondary sort by
  `received_at_unix DESC`, then `id ASC` (also embedded in A1 importance order).
- **C2.** Body-truncation marker: append `\n[truncated at 4000 chars]` so the LLM knows.
- **C3.** `.ics` calendar invite extraction in
  [core/briefings/src/attachment_extract.rs](core/briefings/src/attachment_extract.rs); surface
  event title / time / RSVP buttons in detail view.
- **C4.** Classic view pagination: replace in-memory date filter + `limit:200` with
  scroll-to-load. Keep FTS5 query path.
- **C5.** Venmail bearer token: query string → `Authorization: Bearer` header.
  [core/gateway/src/oauth_venmail.rs:206](core/gateway/src/oauth_venmail.rs).
- **C6.** Structured IMAP BODYSTRUCTURE parser to replace `format!("{bs:?}")` heuristic.
  [core/gateway/src/mail_sync.rs:1362](core/gateway/src/mail_sync.rs).
- **C7.** Secure-storage migration: `flutter_secure_storage` for tokens on Android/iOS, OS
  keychain on Windows/macOS. Keep `shared_preferences` fallback only for the web preview.
  [app/lib/mail/token_store.dart](app/lib/mail/token_store.dart).
- **C8.** OAuth callback hardening: full JSON-encode the deep-link payload (or use
  `serde_json::to_string` of the inner string) instead of two-replace string surgery.
  [core/gateway/src/oauth_google.rs:490-491](core/gateway/src/oauth_google.rs).
- **C9.** Attachment download progress + size limit (reject >25 MB inline, route to background
  download with progress UI in detail view).

---

## Critical files

| Concern | File |
| --- | --- |
| Briefing wire model | [core/briefings/src/flashcards.rs](core/briefings/src/flashcards.rs) |
| Pipeline orchestration | [core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs) |
| Pass 1 — Triage / categorization | [core/briefings/src/passes/triage.rs](core/briefings/src/passes/triage.rs) |
| Passes 4-6 — Synthesis | [core/briefings/src/passes/synthesis.rs](core/briefings/src/passes/synthesis.rs) |
| Pass 7 — Card emission + ID injection | [core/briefings/src/passes/cards.rs](core/briefings/src/passes/cards.rs) |
| Atomize pre-pass (NEW) | core/briefings/src/passes/atomize.rs |
| Personality builder | [core/briefings/src/personality.rs](core/briefings/src/personality.rs) |
| Relationships doc builder (NEW) | core/gateway/src/relationships_doc.rs |
| Memory doc builder (NEW) | core/gateway/src/memory_doc.rs |
| Origin-IP + GeoIP decode (NEW) | core/gateway/src/origin_ip.rs |
| Memory store | [core/gateway/src/memory.rs](core/gateway/src/memory.rs) |
| Relationships scoring | [core/gateway/src/relationships.rs](core/gateway/src/relationships.rs) |
| Gateway briefing endpoints | [core/gateway/src/briefings.rs](core/gateway/src/briefings.rs) |
| Gmail sync + delta + apply | [core/gateway/src/mail_sync.rs](core/gateway/src/mail_sync.rs) |
| IMAP sync | [core/gateway/src/imap_sync.rs](core/gateway/src/imap_sync.rs) |
| Google OAuth | [core/gateway/src/oauth_google.rs](core/gateway/src/oauth_google.rs) |
| Flutter mail store | [app/lib/mail/mail_store.dart](app/lib/mail/mail_store.dart) |
| Flutter briefing model | [app/lib/briefings/briefing_model.dart](app/lib/briefings/briefing_model.dart) |
| Email detail / trust badge / reply | [app/lib/briefings/email_detail_view.dart](app/lib/briefings/email_detail_view.dart) |
| Briefing deck | [app/lib/briefings/briefing_deck.dart](app/lib/briefings/briefing_deck.dart) |
| Classic view | [app/lib/briefings/classic_mail_view.dart](app/lib/briefings/classic_mail_view.dart) |

---

## Reusable utilities found during exploration

- **`inject_cited_ids`** ([core/briefings/src/passes/cards.rs:52](core/briefings/src/passes/cards.rs)) —
  template for any "LLM produces structure, runtime injects facts" pattern. Reuse for
  per-highlight `mail_id` attachment in Milestone A1.
- **`BriefedItemStore`** ([core/briefings/src/pipeline.rs](core/briefings/src/pipeline.rs)) —
  already tenant-scoped, already has TTL semantics. Extend for `last_briefing_unix` (A2) rather
  than introducing a new table.
- **`MailStore.outbound_queue`** ([app/lib/mail/mail_store.dart](app/lib/mail/mail_store.dart)) —
  reuse for mark-read / archive (A4); the idempotency-key + retry/backoff plumbing is already
  there.
- **`mezaam_triage::classify`** (workspace crate, called in
  [core/gateway/src/triage.rs](core/gateway/src/triage.rs)) — output already exists at Phase 0;
  just needs to be persisted to the envelope row (A7).
- **`/v1/mail/apply` outbound endpoint** ([core/gateway/src/mail_sync.rs:588](core/gateway/src/mail_sync.rs)) —
  existing path for write-through ops; A4 plugs into it directly.

---

## Verification plan

For each milestone, end-to-end check before declaring done.

### Milestone A

1. **Card shape + 20-cap + day-bucketing + named/grouped split** — seed with the 20-mail
   fixture from "Worked example" above. Run `/v1/briefings/flashcards`. Assert verbatim:
   - `summary_150.len() ≤ 150`
   - `named_atoms` contains exactly Marcel/Leon/George/Susan with verb clauses ≤ 8 words.
   - `grouped_atoms` contains a "checking in" group naming Daniel/Aileen/Patrick (count: 3),
     plus "new founders, Lagos" (count: 5, geo: NG/Lagos), plus "new VC intros, San
     Francisco" (count: 8, geo: US/San Francisco).
   - `mail_count_total: 20`, `mail_count_shown: 20`.
   Re-run with 80 mails spread across 4 days → assert per-day buckets, each named/grouped
   internally, `mail_count_total` truthful when >20 shown.
2. **Importance ordering determinism** — run pipeline twice on identical fixture; `source_mail_ids`
   identical across runs. Score-tied mails sort by recency, not HashMap order.
3. **Since last visit** — call twice within 5 minutes; second call returns single `Today` bucket
   showing only mails arrived in the gap (or empty bucket with `mail_count: 0`). Wait 25h
   simulated → call returns multi-day buckets even with low volume.
4. **Mark read / archive** — UI gesture → optimistic flip → backend Gmail label removal verified
   via `users.messages.get`. Replay from cold start: still archived.
5. **OTP redaction** — send self a 2FA-shaped email with code `123456`. Card `summary_150`
   contains `[redacted]`, never `123456`. Unit test for the scrubber covers Bearer tokens, JWTs,
   reset URLs, 6-digit-after-`code|otp|verification`.
6. **Threading** — reply to a thread three times. `ConversationView` shows all four; quoted text
   collapsed by default. Test on IMAP account too once `In-Reply-To` parsing lands.
7. **Bulk classification** — newsletter with `Precedence: bulk` + `List-Unsubscribe` lands in
   `news_interests` only, not `personal`. Unsubscribe chip visible in detail view.
8. **relationships.md + memory.md** — first build runs in <30s on a 6-month, ~5k-mail mailbox.
   Output contains "Marcel Renoir" as Close, "Leon Ng" as Peer, voice tags populated. Briefing
   from worked-example fixture references "Marcel" not "Marcel Renoir" in `spoken_line`.
   memory.md lists Susan's $150K bridge under "## Open asks" and Marcel's fellowship under
   "## Active conversations".
9. **IP-country decode** — synthetic mail with `Received: from x.x.x.x [102.165.16.42]` →
   `origin_country: NG`, `origin_city: Lagos`. Mail through SendGrid relay (167.89.123.45) →
   first IP recognised as relay, falls through to next; if no other IP, `origin_relay:
   "sendgrid"`, country falls back to WHOIS of sender domain. Confirm `origin_ip` is NEVER
   present in any LLM call (grep tracing output for the IP literal). Confirm trust badge
   shows "Sender from Lagos" subline in `email_detail_view.dart` rendering on a Lagos-origin
   fixture.
10. **Reputation mismatch flag** — fixture: domain WHOIS country = NG, origin country = RU.
    Detail view shows a small amber flag "Sent from RU but registered in NG".

### Milestone B

7. **RFC 2047** — sample `=?utf-8?B?VGVzdCBmcmllbmTwn5Cs?=` decodes to `Test friend🐬`.
8. **UIDVALIDITY** — kill IMAP server, restart with `uidvalidity++`. Sync detects mismatch, full
   re-sync, no duplicates in `message_envelope`.
9. **Refresh window** — force a 5-minute clock skew; sync still completes without
   `invalid_grant`.
10. **Adaptive sync window** — last_pulled = 90 days ago → query `newer_than:97d`.
11. **Trust badge / DKIM** — spoofed sender (DMARC fail) → no green tick; verified sender →
    visible badge.
12. **Sync banner** — kill gateway → "offline" indicator within 30s. Restore → green within
    one tick.

### Milestone C

13. Seed `.ics` invite → event card with title/time/RSVP buttons.
14. 500-mail inbox in classic view → infinite-scroll with no row drops, FTS still ≤200ms.

### Cross-cutting smoke checklist before any ship to Garry

- 5-day mailbox replay (recorded fixtures) → identical card structure across runs (modulo LLM
  paraphrase).
- Voice path: deck swipe + dive-in prompts work end-to-end on Android + Web + Windows.
- Cold-start time on 1k-mail mailbox < 4s to first card render.
- No PII / OTP in any tracing output (grep `tracing::info!` / `warn!` callsites that include
  `body`, `subject`, `snippet`).

---

## Decisions captured

Resolved with the user before this plan was finalized:

- **Card shape:** 3 cards per `BriefingSet`. Each card is a single dense summary per
  day-bucket (≤150 chars on screen, longer for `spoken_line`), NOT per-mail summaries. Tap to
  drill into the per-email level.
- **Summary style:** named-and-grouped — well-known contacts and active conversations named
  inline as one-clause atoms; long tail clustered by intent + IP-country geography ("3 other
  contacts inquiring about your health"; "10 new contacts in Lagos and SF").
- **Cap:** 20 mails per category per day-bucket.
- **Multi-day grouping:** triggers if EITHER volume>20 OR last_visit>24h.
- **Knowledge docs:** add `relationships.md` + `memory.md` as flat user-cached docs alongside
  the existing `personality.md`; pipeline reads all three each call.
- **IP-country decode:** parse `Received` chain + GeoIP (MaxMind GeoLite2-City) + WHOIS
  fallback. Critical for the "10 new contacts in Lagos" bucket and the trust badge.
- **Scope:** ship all three milestones (A + B + C) — full P0/P1/P2 cleanup.

Still open (defer-able, not blocking):

- **OTP redaction stance** — full redact (`[redacted]`) vs fuzzy ("a 6-digit code from
  PayPal") vs exclude-from-briefing-entirely. Default in plan: full redact + log counter.
- **Day-bucket label format** — `"Today" / "Yesterday" / "Mon Apr 21"` vs locale-aware
  relative format. Default in plan: short relative for ≤2 days, absolute date for older.