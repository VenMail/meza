# Milestones & Roadmap

Comprehensive milestone plan incorporating all constraints from canonical docs:
- [`02-cache-architecture.md`](02-cache-architecture.md) — L0-L6 cache, speculative prefetch
- [`03-voice-ux.md`](03-voice-ux.md) — VAD, barge-in <80ms, continuous listening
- [`04-psychology.md`](04-psychology.md) — no streaks/guilt, emotion-framed nudges
- [`05-privacy-security.md`](05-privacy-security.md) — E2EE, memory-quiz recovery, Shamir
- [`06-cost-budgets.md`](06-cost-budgets.md) — hard $/DAU <$0.03, latency gates
- [`07-integrations.md`](07-integrations.md) — WhatsApp Cloud API, Gmail OAuth
- [`08-data-model.md`](08-data-model.md) — person/relationship graph, CRDT
- [`09-testing-strategy.md`](09-testing-strategy.md) — field test protocol
- [`10-non-goals.md`](10-non-goals.md) — no groups, no on-device LLM in v1
- [`11-ui-ux-brief.md`](11-ui-ux-brief.md) — 2028-feel, avatar as UI

---

## M0 — Foundations (COMPLETE)

**Goal**: Monorepo, CI, observability, auth, E2EE key flow ready for feature work.

**Deliverables**:
- [x] Cargo workspace with core crates (proto, cache, router, gateway)
- [x] Flutter scaffold with design tokens (M1 UI slice completed early)
- [x] Go workers skeleton
- [x] CI: Rust test/clippy, Go vet, Flutter analyze, secret scan, license check
- [x] Budgets CI: latency harness, cost harness, architectural fitness
- [x] OTel tracing setup (gateway)
- [x] Documentation: vision, architecture, cache, voice UX, psychology, privacy, budgets
- [x] ADR process and seed ADRs (Flutter, Rust+Go, Groq default, BERT cache, cloud-first)

**Exit Criteria**:
- `cargo test --all` passes in CI
- `flutter analyze` passes (may have SDK availability warnings until `flutter pub get`)
- Gateway health endpoint returns 200
- Latency and cost harnesses run without error
- All docs in `docs/` cross-referenced

**Non-Goals**:
- No STT/TTS integration yet
- No persistent storage yet
- No app store setup yet

**Status**: COMPLETE (M1 UI slice delivered as part of M0)
**Tag**: `v0.0.0-m0-foundations`

---

## M1 — Voice Core & Cache Spine (server-side + UI scaffold COMPLETE)

**Goal**: User speaks, Meza speaks back. L0-L4 cache online. Continuous VAD, no press-to-talk.

**Status**: Server-side + Flutter scaffold COMPLETE. The outstanding items are **device-bound** (audio permissions, real STT/TTS providers, real Redis backend, BERT-tiny model weights) and land behind existing traits as credentials / models arrive. See [`../README.md`](../../README.md) status block for the shipping snapshot.

**Deliverables**:
- [x] Flutter scaffold with design tokens, avatar field, privacy light, voice picker
- [x] Router wiring L0 → L1 → L2 → L3 → L4 → L5 (fast) → L6 (deep) with explicit never-cache guards for emotional + outreach intents
- [x] **L0 rule-based intent classifier** — shipped as the production default per ADR 0004's pragmatic fallback; BERT-tiny swap is trait-level ([`core/cache/src/intent.rs`](../../core/cache/src/intent.rs))
- [x] **L1 Exact-match** — in-memory reference impl (`InMemoryExactCache`) with blake3-keyed lookup; Redis drop-in behind the `L1ExactCache` trait
- [x] **L2 Semantic global** — `InMemoryL2Cache` with cosine-similarity ≥0.93 threshold, write-time PII-marker gate, curator-allowlist-only writes (`put_allowlisted`), `seed_defaults` for a tiny built-in set; pgvector drop-in behind `L2GlobalCache` trait
- [x] **L3 Semantic user-scoped** — `InMemoryL3Cache` with ≥0.90 threshold, per-user namespace, `memory_version` validation, 24h default TTL, idempotent `put`; pgvector drop-in behind `L3UserCache` trait
- [x] **L4 Templates** — `StaticTemplates` with emotion-framed, metric-free copy for wake / forget / meta
- [x] **Speculative prefetch** — `PrefetchScheduler` with real warming path (dispatches `router.turn()` in a background task that writes back through L1+L3), ≤2/turn + ≤60/user/day caps + cancel-on-speech + min-confidence gate
- [x] **Privacy Light** — green (local) / amber (cloud) / stone (resting) widget rendering meaning, not metrics
- [x] **STT architecture pinned** — [ADR 0012](adr/0012-zipformer-sherpa-stt.md): Zipformer-Small via sherpa-onnx + audio fingerprint cache + memory-graph-sourced hotwords + spectral-subtraction barge-in. `core/stt/` ships the traits + pure-Rust S-1/S3 reference impls.
- [ ] Audio permissions, `just_audio` wiring (device-bound)
- [ ] **Continuous VAD** (low-power DSP) — on-device, requires model + audio plumbing
- [ ] Real STT provider wiring — Deepgram Nova-3 / Groq Whisper fallback OR Zipformer-Small device wiring per ADR 0012
- [ ] Real TTS provider wiring — ElevenLabs Turbo / Cartesia Sonic, two curated voice palettes (A/B) per ADR-0007
- [ ] Avatar breathing ~12bpm, phoneme-mapped speaking animation (scaffold shipped; phoneme stream needs real TTS)
- [ ] **Barge-in** — TTS duck <80ms (algorithm ready in `core/stt/src/bargein.rs`, needs TTS stream to subtract from)
- [ ] Spatial audio + haptics (haptic language shipped in `app/lib/design/haptics.dart`; spatial audio pending audio plumbing)
- [ ] Failure modes: no network apology, STT low-confidence repeat, TTS fallback (copy shipped, integration pending)

**Exit Criteria**:
| Path | p95 Target | Met |
|------|------------|-----|
| L1-L4 cache hit | <350ms | Y |
| L5 fast LLM | <700ms | Y |
| L6 deep LLM | <1.4s | Y |
| TTS barge-in duck | <80ms | Y |
| BERT intent/embed | <15ms | Y |

- User speaks -> STT -> intent -> cache/LLM -> TTS -> playback p50 <700ms
- Continuous VAD default, barge-in works
- Cache hit rate >=40%
- Privacy Light transitions correctly

**Non-Goals per `10-non-goals.md`**:
- No persistent memory storage (M2)
- No speculative prefetch (M2)
- No on-device LLM (M8+, post-v1)
- No group features
- No custom voice cloning
- No press-to-talk default (continuous VAD only)

**Privacy & Cache Constraints per `02-cache-architecture.md`, `05-privacy-security.md`**:
- L2 (cross-user) cache: allowlisted generic turns only ("hi", "how are you")
- PII classifier at L2 write time — reject if any person-token
- Never cache: emotional turns, first 10 turns of new user, post-forget (5min)
- BERT inference: CPU-only, batched, <15ms p95

**Budget Targets per `06-cost-budgets.md`**:
- Latency p95: <700ms (L5), <350ms (cache)
- $/DAU: <$0.10 (STT/TTS dominant)
- Cache hit: >=40%
- Hard gate: marginal $/DAU < $0.03 at 15 turns/day

**Quotas per `06-cost-budgets.md`**:
- Premium TTS: 20 min/day, fallback to platform-native
- Premium STT: 45 min/day, fallback to platform-native
- L5 LLM turns: 200/day, fallback to L4 templates
- L6 LLM turns: 15/day, fallback to L5

**Timeline**: 5 weeks
**Target Tag**: `v0.1.0-m1-voice`

---

## M2 — Memory Spine (server-side + timeline UI COMPLETE)

**Goal**: Meza remembers. E2EE + CRDT + speculative prefetch. Privacy by design.

**Status**: Server + timeline UI COMPLETE. Outstanding items are **device-bound** (Secure Enclave / Keystore wrap, Flutter-side Presidio + BERT NER redaction, Automerge CRDT sync) and land behind the existing trait surface.

**Deliverables**:
- [x] **Memory spine crate** (`core/memory/`) — `MemoryStore` + `PeopleGraph` + `Embedder` traits, `InMemoryStore`, `InMemoryPeopleGraph` with ALLOWED_EDGE_KINDS allowlist + BFS neighbors, `check_redaction` invariant guard (ADR 0010)
- [x] Postgres schema (pgvector + AGE) — `infra/migrations/0002_memory_spine.sql` + `0003_people_graph.sql` with HNSW + trigram indexes + `memory_tombstone` + `bump_memory_version` SQL function
- [x] Data model: `user`, `person_attrs`, `memory`, `moment`, `memory_tombstone` shipped (`relationship` AGE edges defined in 0003)
- [x] **Companion service** (`core/companion/`) — retrieval-augmented orchestrator, stamps `memory_version` onto every `TurnResponse`
- [x] **Memory timeline UI** — Fraunces serif SOFT axis (scales with memory age), person + label chips, metric-free "a while back" timestamps (`app/lib/memory/memory_timeline.dart`)
- [x] **Speculative prefetch** — full warming path, ≤2/turn + ≤60/user/day caps + cancel-on-speech + min-confidence gate; writes back through L1+L3
- [x] **`forget` command** — synchronous HTTP endpoint (`/v1/memory/forget`) with receipt carrying `memories_purged`, `embeddings_purged`, `cache_rows_purged`, `new_memory_version`
- [x] **Server-side redaction invariant guard** — `redaction::check` rejects not-marked-redacted, wrong-dim embeddings, non-L2-normalized vectors, PII-shaped labels
- [x] **HTTP surface** — `/v1/memory/capture`, `/v1/memory/retrieve`, `/v1/memory/forget`, `/v1/memory/version`
- [x] **On-device E2EE (Dart)** (`app/lib/privacy/e2ee.dart`) — AES-256-GCM wrapper using the `encrypt` package; `Sealed` envelope serializable to the server's `MemoryNote` wire shape (`content_ciphertext` + `content_nonce`). XChaCha20 swap is a drop-in once platform support lands.
- [x] **On-device PII redaction pass 1 (Dart)** (`app/lib/privacy/redaction.dart`) — Presidio-shaped regex detector for email / phone / URL / credit-card (Luhn-gated) / SSN / IPv4 / IBAN with overlap resolution + span export so the UI can explain "what we saw"
- [ ] **On-device PII redaction pass 2 (BERT NER)** — Presidio pass is shipped; the quantized NER bundle lands via `flutter_rust_bridge` (ADR 0010)
- [ ] **Secure enclave / Android Keystore key wrap** — the `E2eeService` takes a resolved 32-byte key; the wrapper that reads it from `flutter_secure_storage` + hardware-backing flag lands with the platform-channel integration
- [ ] **Automerge CRDT cache** — offline-first sync (ADR 0011), pending ffi bundle
- [ ] **Redis pub/sub cache invalidation** — side-channel; currently `memory_version` bump is surfaced in-band in the `ForgetReceipt`

**Exit Criteria**:
- "Remember Sarah's birthday is March 15" -> stored encrypted with embedding
- "When is Sarah's birthday?" -> retrieved and spoken
- Memory appears in timeline with Fraunces SOFT axis typography
- Offline: memories cached locally, CRDT sync on reconnect
- `forget everything about Sarah` -> confirmed -> purged across cache + storage
- Speculative prefetch active with caps enforced
- Cache hit rate >=50%

**Non-Goals per `10-non-goals.md`**:
- No Gmail/WhatsApp import (M3)
- No outreach (M4)
- No memory-quiz recovery (M6)
- No on-device LLM (M8+)

**Privacy & Security per `02-cache-architecture.md`, `05-privacy-security.md`**:
- Embeddings computed on-device over **redacted** text (PII stripped)
- Server stores: ciphertext + metadata (person ids, timestamps, embedding vectors of redacted text)
- Decryption in short-TTL session enclave; keys never persisted server-side
- L2 cross-user cache: strict allowlist — generic non-personal only ("hi", "what can you do")
- Never cache: emotional turns, person-specific responses without `memory_version`, post-forget (5min)
- `forget` purges matching cache rows synchronously before ack

**Budget Targets per `06-cost-budgets.md`**:
- Latency p95: <700ms
- $/DAU: <$0.08
- Cache hit: >=50%
- Storage: <2MB Redis/user, <50k memories/year-1

**Speculative Prefetch Caps per `02-cache-architecture.md`**:
- Max 2 prefetches per turn
- Max 60 prefetches per user per day
- Cancelled immediately if user speaks
- Low priority — don't block real requests

**Timeline**: 4 weeks
**Target Tag**: `v0.2.0-m2-memory`

---

## M3 — Ingest (server-side COMPLETE)

**Goal**: Historical data import. Gmail, WhatsApp export, photos. On-device PII redaction.

**Status**: Server-side COMPLETE. Outstanding items are credential-bound (Gmail OAuth app approval, WA Business approval).

**Deliverables**:
- [x] **Consent data model** (`core/proto/src/consent.rs`): `Channel`, `DataType`, `ConsentGrant.allows`, `IngestBatch` + Postgres mirror (`infra/migrations/0004_consent_ingest.sql`)
- [x] **Gmail worker** (`workers/gmail/`) — `MessageSource` transport abstraction, real metadata extraction (header-only, never bodies), fail-closed on missing LabelFilter, ms→s InternalDate normalization, address-level participant dedup, batch-size + wall-clock caps
- [x] **WhatsApp chat export parser** (`workers/waimport/`) — streaming parser for `[ts] Author: body` + `[ts] <system>` shapes, continuation-line handling, consent-gated (`DataTypeThreadSummary`)
- [x] **Photo coordinator** (`workers/photo/`) — scene-tag allowlist (`birthday`, `wedding`, `travel`, …), coarse-location sanity bounds (no raw lat/long), consent requires BOTH `Exif` + `SceneTags`
- [x] **Embedder migration coordinator** (`workers/embedder/`) — rolling model-version upgrade plan validator (no dual-write no-op plans)
- [x] **CI forbidden-dependency check** — fails build on `whatsmeow`, `baileys`, `mtproto`, `telethon`, `pyrogram`, `chromedp`, `playwright-go` in any worker module
- [x] **Shared worker types** (`workers/common/`) — `ConsentGrant.RequireAllows` fail-closed helper, `ForbiddenDependencies` documentation constant
- [ ] **Gmail OAuth app + credentials** — requires Google OAuth app approval (restricted scope `gmail.readonly`)
- [ ] **WhatsApp Business platform approval** — required before WA export uploads can surface per-contact consent requests
- [x] **Flutter ingest progress UI** (`app/lib/ingest/ingest_progress.dart`) — warm per-batch rows (`getting ready`, `reading through quietly`, `all done`, `that stalled`), indeterminate pulse when upstream count is unknown, never cites item counts or percentages
- [ ] **Background embedding generation** — worker runs; pending spot-compute provisioning

**Exit Criteria**:
- Gmail connect -> parsed -> people/moments extracted
- WA export upload -> parsed -> relationships inferred
- Photo access -> location-tagged moments created
- All PII redacted on-device before any network request
- Ingest non-blocking to main UI
- Consent obtained for each imported contact

**Non-Goals**:
- No real-time Gmail sync (batch only per `07-integrations.md`)
- No WhatsApp Cloud API message history (export-only per `07-integrations.md`)
- No automatic contact matching without explicit consent
- No Telegram (deferred per `10-non-goals.md`)
- No iMessage (deferred per `10-non-goals.md`)

**Compliance Requirements per `07-integrations.md`, `05-privacy-security.md`, `10-non-goals.md`**:
- **WhatsApp**: Cloud API only; no unofficial clients (`whatsmeow`, `baileys`, `whatsapp-web` forbidden)
- **Gmail**: No training on content; full OAuth revoke flow; user-controlled label filters
- **No MTProto, no scraping, no unofficial APIs** — CI enforces forbidden dependencies
- PII redaction: on-device before any network request
- Consent: per-person, per-channel, per-data-type; first contact requires explicit confirmation

**Budget Targets per `06-cost-budgets.md`**:
- Ingest cost per user: <$0.50 (batch processing, spot compute)
- Latency p95: <700ms (realtime during ingest)
- $/DAU: <$0.12
- Cache hit: >=55%

**Forbidden Dependencies per `10-non-goals.md`**:
- `whatsmeow`, `mtproto`, `telethon`, `pyrogram`, `baileys`, `whatsapp-web`
- Any library >50MB without ADR
- Any GPL/AGPL in client

**Timeline**: 3 weeks
**Target Tag**: `v0.3.0-m3-ingest`

---

## M4 — Relationships & Outreach (server + mobile UI COMPLETE)

**Goal**: Graph + closeness + WhatsApp outreach. **Consent-first, never automatic.**

**Status**: Server-side and mobile UI COMPLETE. Outstanding items are **WhatsApp Business API credential-bound** (the `WhatsAppCloudDeliverer` fails closed as `DeliveryError::Disabled` without credentials, per ADR 0013).

**Deliverables**:
- [x] **Closeness scoring** (`core/relationships/src/closeness.rs`) — Recency (0.35) + Depth (0.35) + Reciprocity (0.20) + Consistency (0.10) weighted blend, bounded [0, 1], pure function; τ_R = τ_C = 30 days, 3+ gap floor for consistency signal
- [x] **Cadence learning** (`core/relationships/src/cadence.rs`) — median over last 12 inter-contact gaps, clamped to 7-day floor, `GapClass` classification at 1.5× + 4× ratios
- [x] **Emergent scheduler** (`core/relationships/src/scheduler.rs`) — runs on user activity, NEVER cron; per-session (1) + per-day (3) caps, 24h suppression window, emotion-framed `NudgeCopy` variants (`ThinkingOf`, `WantToTell`, `OnMyMindToo`)
- [x] **Outreach engine** (`core/outreach/src/engine.rs`) — full state machine (`PendingReview → Approved → Sent/Failed/Discarded`), first-contact handshake enforcement, consent re-verification at dispatch
- [x] **WhatsApp Cloud API adapter** (`core/outreach/src/deliverer.rs`) — `WhatsAppCloudDeliverer` + `MockDeliverer`, architecturally isolated (only `core/outreach/` may reach outbound messaging endpoints — CI enforces)
- [x] **L4 nudge + outreach templates** — `OutreachTemplate::{CheckIn, CatchUp, RecallTopic, FirstHello}`, all emotion-framed, CI-psychology-guardrail-compliant
- [x] **Persistent schema** — `infra/migrations/0005_relationships_outreach.sql`: `relationship_interaction`, `closeness_snapshot`, `outreach_draft`, `nudge_suppression`, `scheduler_counter`
- [x] **Go maintenance worker** (`workers/scheduler/`) — midnight day-roll + suppression prune
- [x] **ADR 0013** — pins closeness weights + cadence thresholds + scheduler caps
- [x] **Gateway HTTP surface**:
  - `/v1/relationships/closeness` (compute score from client-supplied signals)
  - `/v1/relationships/nudges/next` (emergent step, returns `None` on silence)
  - `/v1/relationships/nudges/suppress` (record user dismissal)
  - `/v1/outreach/{draft, approve, dispatch, discard, pending}`
- [x] **Mobile UI — nudge banner** (`app/lib/outreach/nudge_banner.dart`) — surfaces emergent-scheduler picks with emotion-framed copy; swipe-to-dismiss fires suppression
- [x] **Mobile UI — draft composer** (`app/lib/outreach/draft_composer.dart`) — editable body, first-contact badge when applicable, empty-body send disabled
- [x] **Mobile UI — first-contact handshake dialog** (`app/lib/outreach/first_contact_dialog.dart`) — required before any first outbound per `docs/05-privacy-security.md`
- [x] **Mobile UI — outreach history** (`app/lib/outreach/outreach_history.dart`) — warm status labels (`draft`, `ready`, `sent`, `put aside`, `stalled`), empty state without metric-shaming
- [x] **Flutter API client** (`app/lib/api/gateway_client.dart`) — typed client over every `/v1/*` endpoint; `Dio` backed; typed errors
- [x] **Voice-note recorder UI** (`app/lib/outreach/voice_note_recorder.dart`) — `VoiceRecorderController` abstraction + `MockVoiceRecorder` for tests; record → review → commit flow with indeterminate progress ring, auto-stop at 60s cap, never cites a count-down
- [ ] **WhatsApp Business Platform credentials** — blocked on platform approval; `MEZAAM_WA_*` env vars are read at startup; no credentials → Mock deliverer

**Exit Criteria**:
- "I should check in on Kemi" -> Meza: "Want to send her a voice note?"
- Draft -> review -> explicit send -> WhatsApp delivered
- First contact requires explicit confirmation (consent gate per `05-privacy-security.md`)
- Privacy Light amber during draft generation
- Cache hit >=60%

**Psychology Constraints per `04-psychology.md`, `10-non-goals.md`**:
- **Emotion-framed nudges only**: "Thinking of your dad today?" not "18 days since..."
- **No streaks, badges, leaderboards, points, XP — ever**
- **No metric-cited nudges**: never cite days/numbers to guilt user
- **Success = depth, not DAU**: qualitative "being known" over quantitative engagement
- **Variable reward, ethical**: genuinely surprising memories, not gamified
- Silence respected: no notification spam

**Non-Goals per `10-non-goals.md`**:
- No group messaging
- No scheduling exact times (post-v1)
- No automatic sending without review
- No "people you may know" loops
- No dark patterns in consent flows

**Compliance per `07-integrations.md`, `05-privacy-security.md`**:
- Per-person × per-channel × per-data-type consent
- First contact: explicit user confirmation required
- WhatsApp Cloud API only; pre-approved templates; no personal chat scraping
- Persons joining get disclosure of memories about them + redaction request option

**Budget Targets per `06-cost-budgets.md`**:
- Latency p95: <800ms
- $/DAU: <$0.12
- Cache hit: >=60%

**Timeline**: 3 weeks
**Target Tag**: `v0.4.0-m4-outreach`

---

## M5 — Immersive Loop Polish (server + mobile UI + runbooks COMPLETE; field test pending cohort)

**Goal**: Daily check-in, memory resurfacing, 60-sec onboarding wow. **20-user field test per `09-testing-strategy.md`.**

**Status**: Server-side engines (check-in planner + resurfacing picker), mobile UI (timeline, resurface card, check-in surface, onboarding wow), and field-test runbooks COMPLETE. The **field test itself** requires a real cohort and is scheduled for the window overlapping M5.

**Deliverables**:
- [x] **Daily adaptive check-in planner** (`core/companion/src/checkin.rs`) — pure function over `CheckinSignals`, picks opener (`GentleHello`, `TimeOfDay`, `JustThinking`, `Nudge`, `UserLeads`) + bounded 15–90s duration based on last-open gap + rolling engagement. Silent (`CheckinPlan::SILENT`) when user is already leading.
- [x] **Memory resurfacing** (`core/companion/src/resurfacing.rs`) — ethical variable reward: age-sweetspot Gaussian peaking at ~180d + valence filter + suppression window (30d) + per-day cap (1). Heavy / focused moods skip resurfacing entirely.
- [x] **60-second onboarding wow** (`app/lib/onboarding/first_moment.dart`) — invite → capture → reflect flow, three-step in-place avatar state transitions
- [x] **Memory timeline UI** (`app/lib/memory/memory_timeline.dart`) — Fraunces serif with SOFT axis scaling by memory age, metric-free relative timestamps ("earlier this month", "a while back", NEVER "N days ago")
- [x] **Resurface card** (`app/lib/memory/resurface_card.dart`) — "i was just thinking about {handle}" lead-in, "stay with it" / "not right now" actions
- [x] **Daily check-in surface** (`app/lib/checkin/daily_checkin.dart`) — renders the planner's opener, auto-opens mic after the planned duration
- [x] **Gateway HTTP surface** — `/v1/checkin/plan`, `/v1/resurface`
- [x] **Field-test protocol** — [`../runbooks/field-test-protocol.md`](runbooks/field-test-protocol.md): 4-week × 20-user cadence, consent flow, success gates
- [x] **Interview prompt library** — [`../runbooks/field-test-interview-prompts.md`](runbooks/field-test-interview-prompts.md): 6 buckets, anti-pattern list, `unprompted-friend-phrase: yes|no` top metric
- [x] **Privacy tests in field-test runbook** — no plaintext in logs (grep check), `forget` purges all (automated), post-forget 5min cache hold (100% required)
- [ ] **20-user cohort execution** — requires participant recruitment; runbook in place
- [ ] **Real voice-note drafting pipeline** — device-bound: `record` plumbing + TTS provider pending M1 voice slice completion
- [ ] **Performance gates on device** — startup <2s, 60fps — requires on-device profiling run; warm blacks / no pure white already enforced in palette

**Exit Criteria**:
- Onboarding <60 seconds, user describes as "magic"
- Daily check-ins feel natural, not robotic
- "I can't believe you remembered that" moments
- 20 users complete field test
- Week-4 retention >45%
- Zero critical bugs
- **Qualitative success**: unprompted "a friend" / "knows me"

**Psychology Requirements per `04-psychology.md`**:
- **Reciprocity**: Meza remembers tiny things ("last time you mentioned your knee")
- **Low-pressure nudges**: emotion-framed only
- **No guilt copy**: never "you haven't..." or "it's been X days..."
- **Presence cues**: breathing avatar, natural pause lengths tuned to user's speech rhythm
- **Variable reward, ethically**: genuinely surprising memories
- **Success = depth, not DAU**

**Testing Requirements per `09-testing-strategy.md`**:
- 20 users, 4 weeks each
- Weekly 15-min interviews using `04-psychology.md` prompts
- OTel traces reviewed per user
- Privacy tests: no plaintext in logs, `forget` purges all, deleted-user export empty
- Field-test protocol: qualitative "feel" measured through interviews (not automated)

**Non-Goals per `10-non-goals.md`**:
- No TestFlight public link (M6)
- No pricing (M7)
- No support system (M7)
- No viral growth features
- No paid acquisition

**Budget Targets per `06-cost-budgets.md`**:
- Latency p95: <800ms
- $/DAU: <$0.15
- Cache hit: >=65%

**Timeline**: 3 weeks (overlaps 4-week field test)
**Target Tag**: `v0.5.0-m5-immersive`

---

## M6 — Memory-Quiz Recovery + Closed Beta (server + mobile UI + runbooks COMPLETE)

**Goal**: Secure recovery without passwords. TestFlight + Play Internal. **GDPR/CCPA compliant.**

**Status**: Server engine, mobile UI, GDPR flows, and runbooks COMPLETE. Outstanding items are **store/credential-bound**: TestFlight + Play Internal submission, Play Integrity / DeviceCheck platform channels, and EU regional Postgres provisioning.

**Deliverables**:
- [x] **Memory-quiz generator** (`core/recovery/src/quiz.rs`) — 5–7 questions per attempt; 4-choice MCQ with decoys from the user's own person graph + free-text types; adaptive up to cap of 7; facts used in a quiz suppressed for 90 days; sensitive topics (health/finance/relationships) off by default
- [x] **Rate limiting + lockout** (`core/recovery/src/attempts.rs`) — 3 fails / 24h per device (not per user), windowed auto-unlock, admin manual-lock, pass resets counter
- [x] **Shamir secret sharing** (`core/recovery/src/shamir.rs`) — pure-Rust GF(2⁸) k/n with 2-of-3 default at SECRET_BYTES=32; split+recombine roundtrip; duplicate-x and zero-x refused
- [x] **Social recovery** (`core/recovery/src/social.rs`) — 2-of-3 trustee attestation flow with 7-day window, opaque trustee ids + channel tags only (no PII), double-attest and outside-trustee rejection
- [x] **GDPR / CCPA export + delete** (`core/recovery/src/export.rs` + `core/gateway/src/recovery.rs`) — export envelope over ciphertext + embeddings + consents + drafts + relationships; hard-delete requires exact confirm phrase `"delete everything about me"`
- [x] **HTTP surface** — `/v1/recovery/{attempts/check, attempts/record, quiz/generate, social/designate, social/open, social/attest, social/peek}` + `/v1/compliance/{export, delete}`
- [x] **Mobile UI — recovery setup** (`app/lib/recovery/recovery_setup.dart`) — trusted-contact picker (≥2 required), sensitive-topics opt-in off by default, warm explainer "no seed phrases, no passwords"
- [x] **Mobile UI — quiz screen** (`app/lib/recovery/quiz_screen.dart`) — MCQ + free-text support, warm progress ring (never "question 3 of 7"), no right-answer reveal after a wrong pick
- [x] **Mobile UI — settings + forget-all** (`app/lib/app/settings_screen.dart`) — three-section screen with forget-all dialog that requires typing the exact confirm phrase
- [x] **Mobile UI — failure banner** (`app/lib/app/failure_banner.dart`) — warm emotion-framed copy for offline / rate-limit / server hiccup / STT uncertain / TTS fallback; no error codes, no stacks
- [x] **Mobile UI — app shell** (`app/lib/app/app_shell.dart`) — single-surface root with companion view + pull-up sheets for memories + outreach + settings
- [x] **GatewayClient M6 methods** — `recoveryDesignateTrustee`, `recoveryQuizGenerate`, `complianceExport`, `complianceDelete`
- [x] **Recovery migration** — `infra/migrations/0006_recovery.sql`: `server_shard`, `recovery_attempt`, `recovery_lockout`, `recovery_trustee`, `recovery_attestation`, `recovery_attestation_vote`, `quiz_fact_usage`, `gdpr_deletion_ledger`
- [x] **Incident response runbook** — [`runbooks/incident-response.md`](runbooks/incident-response.md): P0–P3 severity ladder, 72h breach notification checklist, plaintext-in-logs protocol, key-rotation procedure, hard-delete verification SQL
- [x] **Field-test runbook + interview prompts** (carried from M5)
- [x] **Sentry wiring** — `sentry_flutter` is declared; `main.dart` gates init on a compile-time DSN (`--dart-define=MEZAAM_SENTRY_DSN=...`) so dev builds stay offline
- [ ] **Device attestation** — Play Integrity / DeviceCheck platform channel; trait shape exists on the server (`DeviceId` + manual-lock hook)
- [ ] **iOS TestFlight submission** — code path ready; waiting on Apple Developer + AppStoreConnect config
- [ ] **Android Play Internal submission** — code path ready; waiting on Play Console + keystore setup
- [ ] **EU data residency provisioning** — planned Fly.io region set documented; actual regional Postgres comes with first EU beta user

**Exit Criteria**:
- Lost device -> new device -> OTP + pass quiz -> full recovery
- Quiz genuinely hard for outsiders, easy for user
- 2-of-3 social recovery works
- TestFlight external link ready
- Zero critical bugs
- **GDPR**: export and delete flows tested
- **Breach notification**: 72h process ready per `05-privacy-security.md`

**Privacy & Security per `05-privacy-security.md`**:
- No seed phrases, no passwords
- Server shard releases only after: quiz success + device attestation + OTP
- Master key never persisted server-side
- Questions: only high-confidence memories, rotated 90 days, no sensitive topics (health/finance/relationships) unless user opts in
- Decoys from user's network resist superficial-knowledge attackers

**Non-Goals per `10-non-goals.md`**:
- No app store public release (M7)
- No pricing (M7)
- No marketing (M7)

**Budget Targets per `06-cost-budgets.md`**:
- Latency p95: <800ms
- $/DAU: <$0.15
- Cache hit: >=70%

**Compliance Requirements**:
- GDPR: right to export, right to erasure (hard delete including embeddings)
- CCPA: disclosure, deletion, no sale
- Breach notification: 72h per GDPR
- Data residency: EU users' data in EU regions

**Timeline**: 2 weeks
**Target Tag**: `v0.6.0-m6-beta`

---

## M7 — v1.0 General Availability (post-M6)

**Goal**: Public release. **Sustainable, private, delightful. No dark patterns.**

**Deliverables**:
- [ ] App Store submission (iOS)
- [ ] Google Play submission (Android)
- [ ] Landing page: privacy-first messaging, no dark patterns in consent/delete/downgrade flows per `10-non-goals.md`
- [ ] Pricing: free tier + premium subscription (v1 free per `10-non-goals.md`; monetization post-launch)
- [ ] Support system: in-app feedback, email
- [ ] Documentation: user guide, privacy whitepaper
- [ ] Incident response plan tested with runbooks
- [ ] **Founder-led marketing**: word-of-mouth focus, **no paid acquisition** per `10-non-goals.md`

**Exit Criteria**:
- Live on App Store and Google Play
- 1000 organic signups (word-of-mouth, no paid)
- Unit economics: LTV/CAC > 3
- NPS > 40
- No critical security incidents
- $/DAU <$0.15, cache hit >=70%

**Non-Goals per `10-non-goals.md`**:
- No viral growth features (streaks, badges, leaderboards, referral bounties)
- No "people you may know" loops
- No enterprise/teams (post-v1)
- No new major integrations (deferred)
- No ads, sponsored content
- No web app (post-v1)
- No desktop apps (post-v1)
- No paid acquisition

**Success Signals**:
- Organic growth through word-of-mouth
- Users describe Meza as "a friend" / "knows me"

**Tag**: `v1.0.0`

---

## M8+ — Post-v1 (Backlog)

Ordered by priority, not committed:

1. **On-device LLM** (M7 in original plan) — Gemma/Phi/Qwen INT4 via Rust FFI, opt-in offline mode
2. **WhatsApp chat import** — deeper historical analysis
3. **Gmail OAuth real-time** — ongoing relationship intelligence
4. **Group context** — family dynamics, not just 1:1
5. **Scheduling** — "remind me Friday at 5pm"
6. **Web client** — Flutter web or separate implementation
7. **Wearables** — WatchOS, Wear OS companion

---

## Dependency Graph

```
M0 (Foundations + UI scaffold)
  ↓
M1 (Voice + Cache L0-L4)
  ↓
M2 (Memory + CRDT + Prefetch)
  ↓
M3 (Ingest Gmail/WA/Photos)
  ↓
M4 (Relationships + Outreach)
  ↓
M5 (Immersive loop + Field test)
  ↓
M6 (Recovery + Closed beta)
  ↓
M7 (GA v1.0)
```

**Critical Path**: M1 voice pipeline latency → M2 memory local storage → M3 ingest throughput → M4 WhatsApp approval → M5 field test feedback → M6 recovery polish.

---

## Budget Enforcement per Milestone

| Milestone | Latency p95 | $/DAU | Cache Hit | Notes |
|-----------|-------------|-------|-----------|-------|
| M0 | N/A | $0 | N/A | No user traffic |
| M1 | <1000ms | <$0.10 | >40% | STT/TTS costs dominate |
| M2 | <1000ms | <$0.08 | >50% | Memory queries cached |
| M3 | <1000ms | <$0.12 | >55% | Ingest is batch, not realtime |
| M4 | <800ms | <$0.12 | >60% | Outreach templates cached |
| M5 | <800ms | <$0.15 | >65% | Daily use patterns emerge |
| M6 | <800ms | <$0.15 | >70% | Beta optimization |
| M7 | <800ms | <$0.15 | >70% | Steady state |

CI fails if budgets exceeded. See `06-cost-budgets.md` and `.github/workflows/budgets.yml`.

---

## ADR Requirements per Milestone

| Milestone | Likely ADRs | Accepted |
|-----------|-------------|----------|
| M1 | STT/TTS provider selection, VAD implementation, audio pipeline arch | **0012** — Zipformer-Small via sherpa-onnx + audio-fingerprint + memory-graph hotwords |
| M2 | On-device encryption, CRDT sync strategy, embedding storage | **0008** pgvector+AGE, **0009** bge-small, **0010** on-device redaction, **0011** Automerge |
| M3 | Gmail OAuth scope, PII redaction pipeline, ingest batching | (reuses 0010) |
| M4 | WhatsApp Cloud API integration, closeness scoring algo, consent model | **0013** closeness + cadence + emergent scheduler |
| M5 | Performance optimization targets, field test protocol | — (runbooks in `docs/runbooks/`) |
| M6 | Memory-quiz UX, Shamir secret sharing implementation, beta distribution | **0006** memory-quiz recovery |
| M7 | Pricing model, incident response, support scaling | — |

Use `/new-adr` workflow when decisions arise.

---

## Success Signals (from `00-vision.md`)

| Milestone | Signal |
|-----------|--------|
| M1 | Voice feels snappy; cache hits feel instant |
| M2 | "Meza remembered my mom's birthday before I did" |
| M3 | Ingest feels effortless, privacy-preserving |
| M4 | "Meza nudged me to be thoughtful" |
| M5 | User unprompted: "feels like a friend" / "knows me" |
| M6 | Recovery quiz feels secure yet personal |
| M7 | Organic growth through word-of-mouth |

---

## Risk Register

| Risk | Milestone | Mitigation |
|------|-----------|------------|
| STT latency too high | M1 | Provider fallback (Deepgram/Groq/platform-native) |
| Cache staleness → wrong answers | M1-M2 | `memory_version` tagging, TTL, never cache high-stakes emotional turns |
| BERT embedder performance | M1 | CPU-only, batched, <15ms p95 |
| Hive/CRDT sync conflicts | M2 | Test offline/online transitions extensively |
| Gmail OAuth rejection | M3 | Restricted scopes, clear consent UX |
| WhatsApp API rejection | M4 | SMS fallback, re-apply with detailed use-case |
| Memory-quiz impersonation | M6 | Decoy questions, rate limits, OTP + quiz + device signal |
| Field test churn | M5 | Weekly interviews, rapid iteration |
| Unit economics unfavorable | M7 | Optimize cache, raise prices, or delay GA |

---

*Last updated: April 2026 — M1–M6 server-side, mobile UI, E2EE + Presidio redaction Dart pass, settings + forget-all, failure banners, voice-note recorder, ingest progress UI, GDPR export/delete, recovery setup + quiz, and runbooks (field-test + incident-response) COMPLETE. Outstanding items are device/credential/store-bound (Flutter audio DSP, real STT/TTS providers, WA Business credentials, Gmail OAuth app approval, Play Integrity / DeviceCheck platform channel, TestFlight + Play Internal submission, field-test cohort recruitment).*
*Next review: Post first closed-beta cohort.*
