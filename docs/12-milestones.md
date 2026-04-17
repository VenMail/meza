# Milestones & Roadmap

Aligned with original plan from [`mezaam-plan-v2-344c95.md`](.windsurf/plans/mezaam-plan-v2-344c95.md §10). 

Each milestone has exit criteria, budget targets, and explicit non-goals to prevent scope creep. Total v1 timeline: **5–6 months** with 4 people (1 Flutter, 1 Rust/backend, 1 AI/voice+cache, 1 design-eng).

---

## M0 — Foundations (2–3 weeks)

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

**Goal**: User speaks, Meza speaks back. Cache L0–L4 online from day 1.

**Deliverables**:
- [ ] Audio permissions and setup (record, just_audio)
- [ ] STT streaming pipeline — Deepgram Nova-3 or Groq Whisper, with platform fallback
- [ ] TTS streaming pipeline — ElevenLabs Turbo or Cartesia Sonic, two curated voices
- [ ] Avatar (Rive or CustomPainter) with barge-in animation, phoneme response
- [ ] Spatial audio + haptic ticks mirroring speech cadence
- [ ] Two voice identities at onboarding — user picks, can change anytime
- [ ] **Cache L0–L4 online**: Intent classifier (BERT tiny), exact-match (L1), semantic global (L2), semantic user-scoped (L3), template (L4)
- [ ] Router to Groq/Cerebras fast path (L5) with deep path (L6) fallback
- [ ] Latency budgets enforced in CI: cache hit <350ms, LLM <700ms

**Exit Criteria**:
- User speaks → STT → intent classified → cache or LLM → TTS → audio playback within p50 700ms
- Barge-in works: while Meza speaks, user can interrupt and re-speak
- Cache hit rate >40% by end of M1
- Privacy Light transitions correctly through states
- All latency budgets passing in CI

**Non-Goals**:
- No persistent memory yet (M2)
- No speculative prefetch yet (M2)
- No on-device LLM (M7)

**Budget Targets**:
- Latency p95: <1000ms
- $/DAU: <$0.10 (mostly STT/TTS, minimal LLM calls due to caching)

**Timeline**: 5 weeks
**Target Tag**: `v0.1.0-m1-voice`

---

## M2 — Memory Spine (4 weeks)

**Goal**: Meza remembers people, moments, preferences. CRDT local cache + graph.

**Deliverables**:
- [ ] Memory service: capture → redact (on-device) → embed → store → retrieve
- [ ] Hive/local storage with encryption (Secure Enclave / Android Keystore)
- [ ] Postgres + pgvector + Apache AGE for relationship graph
- [ ] CRDT local cache for offline-first memory access
- [ ] Companion service with retrieval-augmented prompts, tool use
- [ ] Memory timeline UI — scrollable, Fraunces serif, emotion cues
- [ ] **Speculative prefetch online** — predict likely turns, prefetch at low priority
- [ ] `forget` command — purge cache, embeddings, tombstone memory

**Exit Criteria**:
- User says "remember that Sarah's birthday is March 15" → stored with embedding
- User asks "when is Sarah's birthday?" → retrieved and spoken
- Memory appears in timeline with correct typography
- Offline: memories cached locally, sync on reconnect
- `forget everything about Sarah` → confirmed → fully purged

**Non-Goals**:
- No Gmail/WhatsApp import yet (M3)
- No outreach yet (M4)
- No memory-quiz recovery yet (M6)

**Budget Targets**:
- Latency p95: <1000ms
- $/DAU: <$0.08 (cache absorbing more turns)
- Cache hit rate: >50%

**Timeline**: 4 weeks
**Target Tag**: `v0.2.0-m2-memory`

---

## M3 — Ingest (3 weeks)

**Goal**: Historical data import. Gmail, WhatsApp export, photos.

**Deliverables**:
- [ ] Gmail OAuth + worker for relationship extraction
- [ ] WhatsApp chat export importer (user-initiated, compliant)
- [ ] Photo ingest — on-device EXIF + scene tags, on-device PII redaction
- [ ] Ingest progress UI — shows what's being processed, privacy-preserving
- [ ] Consent gate for each imported contact
- [ ] Background embedding generation (batched)

**Exit Criteria**:
- User connects Gmail → relevant emails parsed → people/moments extracted
- User uploads WA export → conversations parsed → relationships inferred
- User grants photo access → location-tagged moments created
- All PII redaction happens on-device before any network request
- Ingest completes without blocking main UI

**Non-Goals**:
- No real-time Gmail sync (batch only)
- No WhatsApp Cloud API message history (export only)
- No automatic contact matching without consent

**Budget Targets**:
- Ingest cost per user: <$0.50 (batch processing, spot compute)

**Timeline**: 3 weeks
**Target Tag**: `v0.3.0-m3-ingest`

---

## M4 — Relationships & Outreach (3 weeks)

**Goal**: Person/relationship graph, closeness scoring, WhatsApp outreach with consent.

**Deliverables**:
- [ ] Person/relationship graph in AGE — edges with closeness + cadence
- [ ] Closeness scoring algorithm from interaction patterns
- [ ] Cadence tracking — when did we last talk, when should we next?
- [ ] WhatsApp Cloud API integration — invites + personal draft
- [ ] Outreach draft flow — Meza drafts, user reviews, explicit send consent
- [ ] Emergent scheduler — nudges based on cadence gaps, not cron
- [ ] Outreach history — pending, sent, failed, replied

**Exit Criteria**:
- User says "I should check in on Kemi"
- Meza: "It's been 3 weeks — want to send a voice note?"
- Draft generated → user reviews → taps send → WhatsApp message delivered
- First contact requires explicit confirmation (consent gate)
- Privacy Light shows amber during draft generation

**Non-Goals**:
- No group messaging
- No scheduling exact times (post-v1)
- No automatic sending without review

**Budget Targets**:
- Latency p95: <800ms
- $/DAU: <$0.12
- Cache hit rate: >60%

**Timeline**: 3 weeks
**Target Tag**: `v0.4.0-m4-outreach`

---

## M5 — Immersive Loop Polish (3 weeks)

**Goal**: Daily ambient check-in, memory resurfacing, 60-sec onboarding wow, field test.

**Deliverables**:
- [ ] Daily adaptive check-in — 20 seconds to 3 minutes based on context
- [ ] Memory resurfacing — surprising, emotionally relevant moments
- [ ] Voice-note drafting in user's style
- [ ] 60-second onboarding wow — voice pick → first memory → first conversation
- [ ] Performance pass — startup <2s, smooth 60fps animations
- [ ] **20-user field test** — 4 weeks, weekly interviews
- [ ] OTel trace review per user; anomalies become test cases

**Exit Criteria**:
- New user completes onboarding in <60 seconds, describes as "magic"
- Daily check-ins feel natural, not scripted
- Memory resurfacing produces "I can't believe you remembered that" moments
- 20 users complete field test with week-4 retention >45%
- Qualitative: users describe Meza as "a friend" / "knows me" unprompted

**Non-Goals**:
- No TestFlight public link yet (M6)
- No pricing yet (M6)
- No support system yet (M6)

**Budget Targets**:
- Latency p95: <800ms
- $/DAU: <$0.15
- Cache hit rate: >65%

**Timeline**: 3 weeks (overlaps with 4-week field test)
**Target Tag**: `v0.5.0-m5-immersive`

---

## M6 — Memory-Quiz Recovery + Closed Beta (2 weeks)

**Goal**: Secure recovery without passwords, TestFlight + Play Internal distribution.

**Deliverables**:
- [ ] Memory-quiz generator — questions drawn from user's high-confidence memories
- [ ] Decoy questions from user's network to resist impersonation
- [ ] Rate-limited quiz attempts with backoff
- [ ] Shamir secret sharing — server shard + device shard = master key
- [ ] Trusted-contact social recovery (2 of 3 contacts)
- [ ] iOS TestFlight distribution — internal + external testing
- [ ] Android Play Internal testing track
- [ ] Beta onboarding — crash reporting (Sentry), feedback channel

**Exit Criteria**:
- User loses device → new device → phone OTP + passes memory quiz → full recovery
- Quiz questions are genuinely hard for outsiders, easy for user
- Social recovery works with 2 of 3 designated contacts
- TestFlight external link ready for M7
- Zero critical bugs in beta

**Non-Goals**:
- No app store public release yet
- No pricing page yet
- No marketing yet

**Budget Targets**:
- Latency p95: <800ms
- $/DAU: <$0.15
- Cache hit rate: >70%

**Timeline**: 2 weeks
**Target Tag**: `v0.6.0-m6-beta`

---

## M7 — v1.0 General Availability (post-M6)

**Goal**: Public release. Sustainable, private, delightful.

**Deliverables**:
- [ ] App Store submission (iOS)
- [ ] Google Play submission (Android)
- [ ] Landing page with privacy-first messaging
- [ ] Pricing: free tier + premium subscription
- [ ] Support system (in-app feedback, email)
- [ ] Documentation: user guide, privacy whitepaper
- [ ] Incident response plan tested
- [ ] Founder-led marketing, no paid acquisition

**Exit Criteria**:
- Live on App Store and Google Play
- First 1000 organic signups
- Unit economics positive (LTV/CAC > 3)
- NPS > 40
- No critical security incidents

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
