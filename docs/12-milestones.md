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

## M1 — Voice Core & Cache Spine (5 weeks)

**Goal**: User speaks, Meza speaks back. L0-L4 cache online. Continuous VAD, no press-to-talk.

**Deliverables**:
- [ ] Audio permissions, record, just_audio setup
- [ ] **Continuous VAD** (low-power DSP) — no press-to-talk by default per `03-voice-ux.md`
- [ ] STT streaming — Deepgram Nova-3 or Groq Whisper, platform-native fallback
- [ ] TTS streaming — ElevenLabs Turbo or Cartesia Sonic, two curated voices (A: warm-feminine, B: warm-masculine) per `03-voice-ux.md` and ADR-0007
- [ ] Avatar breathing ~12bpm, phoneme-mapped speaking animation
- [ ] **Barge-in** — TTS ducks to 0 in <80ms, user interrupts mid-sentence per `03-voice-ux.md`
- [ ] Spatial audio + haptics (attention.tap, never for notifications)
- [ ] **L0 Intent classifier** — BERT-tiny, 7 classes (<10ms p95): wake, command, smalltalk, memory_query, emotional, outreach, meta per `02-cache-architecture.md`
- [ ] **L1 Exact-match** — Redis, key = hash(user_id + normalized_text + context_window_hash)
- [ ] **L2 Semantic global** — bge-small + pgvector, threshold >=0.93, **allowlisted generic non-personal only** per `02-cache-architecture.md`
- [ ] **L3 Semantic user-scoped** — per-user namespace, threshold >=0.90, memory_version validation
- [ ] **L4 Templates** — slot-filled outreach/nudge, deterministic
- [ ] Router — L5 (Groq/Cerebras fast) with L6 (deep) fallback
- [ ] Privacy Light — green (local) / amber (cloud) / stone (resting) per `11-ui-ux-brief.md`
- [ ] Failure modes: no network apology, STT low-confidence repeat, TTS fallback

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

## M2 — Memory Spine (4 weeks)

**Goal**: Meza remembers. E2EE + CRDT + speculative prefetch. Privacy by design.

**Deliverables**:
- [ ] **E2EE implementation**: Master key in Secure Enclave/Keystore, XChaCha20-Poly1305 per `05-privacy-security.md`
- [ ] Memory pipeline: capture -> on-device PII redaction (Presidio + BERT NER) -> embed (on redacted text) -> encrypt -> store
- [ ] Hive/local storage with encryption, CRDT for offline-first sync per `08-data-model.md`
- [ ] Postgres + pgvector (384-dim bge-small) + Apache AGE for relationship graph
- [ ] Data model: `user`, `person`, `relationship` (edge: closeness 0-1, cadence), `memory`, `moment` per `08-data-model.md`
- [ ] Companion service with retrieval-augmented prompts, tool use
- [ ] Memory timeline UI — Fraunces serif SOFT axis, emotion cues, scrollable
- [ ] **Speculative prefetch**: predict from L3 neighbors during user pause (400-900ms), prefetch at low priority per `02-cache-architecture.md`
  - Caps: max 2 prefetches/turn, 60/day/user, cancelled immediately if user speaks
  - Expected hit rate: ~20-35% of otherwise uncached turns
- [ ] **Cache invalidation**: Redis pub/sub tag-based, `memory_version` validation at read per `02-cache-architecture.md`
- [ ] `forget` command: synchronous purge — cache rows, embeddings, tombstone memory per `05-privacy-security.md`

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

## M3 — Ingest (3 weeks)

**Goal**: Historical data import. Gmail, WhatsApp export, photos. On-device PII redaction.

**Deliverables**:
- [ ] **Gmail OAuth**: restricted scope `gmail.readonly` + user-chosen label filters per `07-integrations.md`
- [ ] Go worker for relationship extraction from Gmail (batch, not real-time)
- [ ] **WhatsApp chat export importer**: user-initiated .zip/.txt upload, **no MTProto** per `07-integrations.md` and `10-non-goals.md`
- [ ] **Photo ingest**: on-device EXIF + scene tags, on-device PII redaction (Presidio + BERT NER)
- [ ] Ingest progress UI — privacy-preserving progress indicators
- [ ] **Consent gate**: per-person × per-channel × per-data-type consent per `05-privacy-security.md`
- [ ] Background embedding generation (batched, spot compute)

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

## M4 — Relationships & Outreach (3 weeks)

**Goal**: Graph + closeness + WhatsApp outreach. **Consent-first, never automatic.**

**Deliverables**:
- [ ] Relationship graph in AGE: nodes (persons), edges (closeness 0-1, cadence, emotional valence)
- [ ] **Closeness scoring**: depth + emotional valence, not just frequency per `04-psychology.md`
- [ ] **Cadence tracking**: last contact -> optimal next contact prediction
- [ ] WhatsApp Cloud API: invites + personal draft messages
- [ ] **Consent-first outreach flow**: Meza drafts -> user reviews -> explicit send confirmation per `05-privacy-security.md`
- [ ] **Emergent scheduler**: nudges based on cadence gaps, never cron-based per `04-psychology.md`
- [ ] Outreach history: pending, sent, failed, replied
- [ ] Voice-note drafting in user's style
- [ ] L4 templates for common nudges (slot-filled from memory graph)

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

## M5 — Immersive Loop Polish (3 weeks + 4 week field test)

**Goal**: Daily check-in, memory resurfacing, 60-sec onboarding wow. **20-user field test per `09-testing-strategy.md`.**

**Deliverables**:
- [ ] **Daily adaptive check-in**: 20 seconds to 3 minutes based on context, never scripted per `04-psychology.md`
- [ ] **Memory resurfacing**: surprising, emotionally relevant moments (ethical variable reward, not gamified) per `04-psychology.md`
- [ ] Voice-note drafting in user's style
- [ ] **60-second onboarding wow**: voice pick -> first memory -> first conversation = "magic"
- [ ] **Performance**: startup <2s, 60fps, warm blacks (#0B0705), no pure white per `11-ui-ux-brief.md`
- [ ] **20-user field test**: 4 weeks, weekly 15-min interviews per `09-testing-strategy.md`
- [ ] Interview prompts from `04-psychology.md` — qualitative depth over metrics
- [ ] OTel trace review per user; anomalies become test cases
- [ ] **Success signal**: user **unprompted** describes Meza as "a friend" / "knows me"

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

## M6 — Memory-Quiz Recovery + Closed Beta (2 weeks)

**Goal**: Secure recovery without passwords. TestFlight + Play Internal. **GDPR/CCPA compliant.**

**Deliverables**:
- [ ] **Memory-quiz generator**: 5-7 questions from high-confidence memories per `05-privacy-security.md`
- [ ] **Decoy questions**: drawn from user's contact graph to resist social-knowledge attackers
- [ ] Question types: multiple-choice (decoys from network) + open voice (STT + fuzzy match)
- [ ] **Adaptive difficulty**: wrong answers add questions, not retries per `05-privacy-security.md`
- [ ] **Rate limiting**: 3 attempts per 24h per device; lockout + email alert on failure
- [ ] **Shamir secret sharing**: server shard + device shard reconstruct master key per `05-privacy-security.md`
- [ ] **Social recovery**: 2-of-3 trusted contacts designated at onboarding per `05-privacy-security.md`
- [ ] **Device attestation**: Play Integrity / DeviceCheck to reject emulators
- [ ] iOS TestFlight: internal + external testing tracks
- [ ] Android Play Internal testing track
- [ ] Beta onboarding: Sentry crash reporting (no behavioral analytics), feedback channel
- [ ] **`docs/runbooks/`** incident response docs per `05-privacy-security.md`
- [ ] **GDPR/CCPA compliance**: full data export, full hard delete (memories, embeddings, cache, backups tombstoned) per `05-privacy-security.md`
- [ ] EU data residency planning (Fly.io regions / EU Postgres)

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

| Milestone | Likely ADRs |
|-----------|-------------|
| M1 | STT/TTS provider selection, VAD implementation, audio pipeline arch |
| M2 | On-device encryption, CRDT sync strategy, embedding storage |
| M3 | Gmail OAuth scope, PII redaction pipeline, ingest batching |
| M4 | WhatsApp Cloud API integration, closeness scoring algo, consent model |
| M5 | Performance optimization targets, field test protocol |
| M6 | Memory-quiz UX, Shamir secret sharing implementation, beta distribution |
| M7 | Pricing model, incident response, support scaling |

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

*Last updated: April 2026*
*Next review: Post M1 completion*
