# Milestones & Roadmap

Milestone-driven delivery for Mezaam v1. Each milestone has a singular goal, exit criteria, and explicit non-goals to prevent scope creep.

---

## M1: Presence (COMPLETE)

**Goal**: The avatar exists and breathes. User can pick a voice identity.

**Deliverables**:
- [x] Flutter project scaffold with pubspec, analysis options
- [x] Design tokens: colors, typography (Hanken Grotesk + Fraunces), motion, haptics
- [x] `AvatarField` widget — breathing orb with Voice A/B palettes, shader-ready architecture
- [x] `CompanionView` — single surface with listening/speaking/quiet moods
- [x] `VoicePicker` — two orbs side by side, "warmer" vs "cooler"
- [x] `PrivacyLight` — user-centric presence indicator with human phrasing
- [x] Text input fallback on long-press orb
- [x] CI updated to build/test Flutter

**Exit Criteria**:
- App launches to voice picker → transitions to companion view
- Orb animates continuously with 12/18/8 bpm breathing rates
- Privacy Light shows correct state with tap-to-expand detail
- All CI checks pass (format, analyze, test placeholders)

**Non-Goals**:
- No actual audio capture or playback
- No backend connection
- No persistent storage

**Timeline**: 2 weeks (COMPLETE: `v0.1.0-m1-flutter`)

---

## M2: Voice

**Goal**: User speaks, Meza speaks back. Audio pipeline end-to-end.

**Deliverables**:
- [ ] Audio permissions and setup (record, just_audio)
- [ ] Push-to-talk gesture on avatar (tap-hold to speak, release to send)
- [ ] VAD (Voice Activity Detection) with configurable timeout
- [ ] STT integration — streaming to gateway, interim results
- [ ] TTS integration — receiving audio chunks, playback with queue
- [ ] Phoneme animation — orb responds to speech audio
- [ ] Interruption handling — user can barge-in while Meza speaks
- [ ] HTTP client to Rust gateway (`/v1/turn` endpoint)
- [ ] Basic error handling — offline fallback, retry with exponential backoff

**Exit Criteria**:
- User can hold avatar, speak a sentence, release, hear Meza respond within 800ms p50
- Interruption works: while Meza speaks, user can tap-hold and speak again
- Orb animates to speech (phoneme-mapped) and breathing (idle)
- Privacy Light transitions: green (local) → amber (cloud STT/TTS) → green

**Non-Goals**:
- No memories yet (M3)
- No outreach (M4)
- No on-device LLM (post-v1)

**Timeline**: 3 weeks
**Target Tag**: `v0.2.0-m2-voice`

---

## M3: Memory

**Goal**: Meza remembers people, moments, preferences. CRUD for entities.

**Deliverables**:
- [ ] Hive/local storage setup with encryption
- [ ] Person entity CRUD — name, relationship, important dates, preferences
- [ ] Moment entity CRUD — what happened, when, emotional valence
- [ ] Memory timeline UI — scrollable vertical feed, Fraunces serif for memories
- [ ] Memory search — local-only, fuzzy text search
- [ ] Memory creation from voice — "remember that..." parses to structured entity
- [ ] L1 cache integration (exact match) in gateway
- [ ] Memory quiz recovery flow — secure, no seed phrases
- [ ] `forget` command — full purge with haptic feedback

**Exit Criteria**:
- User can say "remember that Sarah's birthday is March 15" → stored
- Memory appears in timeline with correct typography (Fraunces SOFT axis)
- User can scroll timeline, tap to expand
- `forget everything about Sarah` → confirmed via quiz → purged
- Privacy Light shows green during local memory operations

**Non-Goals**:
- No semantic search yet (L2/L3 cache in M4)
- No cross-user learning
- No integrations (WhatsApp, Gmail import in M5)

**Timeline**: 4 weeks
**Target Tag**: `v0.3.0-m3-memory`

---

## M4: Reach

**Goal**: Meza drafts messages for the user to review and send. Outreach with consent.

**Deliverables**:
- [ ] Outreach intent detection — "remind Sarah about..."
- [ ] Draft generation flow — user review before send, never auto-send
- [ ] Consent gate UI — explicit approval with preview
- [ ] Channel selection (WhatsApp Business API, SMS fallback)
- [ ] Send confirmation with haptic (`outreachConfirm`)
- [ ] Outreach history — sent, pending, failed with retry
- [ ] L2/L3 semantic cache — embeddings for cross-user pattern matching (PII-scrubbed)
- [ ] PII classifier for L2 cache writes — allowlist approach
- [ ] Cost attribution logging per outreach

**Exit Criteria**:
- User says "remind Sarah about the dinner Saturday"
- Meza drafts: "Hey Sarah, just a heads up — dinner is Saturday at 7pm. Looking forward to it!"
- User reviews, taps approve → message sent via configured channel
- Privacy Light shows amber during draft generation (cloud LLM)
- Cache hit rate >60% for common outreach patterns

**Non-Goals**:
- No WhatsApp chat import (M5)
- No group messaging (post-v1)
- No scheduling (post-v1)

**Timeline**: 4 weeks
**Target Tag**: `v0.4.0-m4-reach`

---

## M5: Alpha

**Goal**: Internal dogfood + closed alpha (20 users). Hardening for real use.

**Deliverables**:
- [ ] iOS TestFlight distribution
- [ ] Android internal testing track
- [ ] Onboarding flow completion — voice pick → memory quiz setup → first conversation
- [ ] WhatsApp Business API production approval
- [ ] Sentry integration for crash reporting (no behavioral analytics)
- [ ] Rate limiting and abuse prevention
- [ ] Data export (GDPR/CCPA compliance)
- [ ] Full delete account flow
- [ ] Field test protocol — weekly interviews, OTel trace review
- [ ] Bug bash + latency/cost budget validation

**Exit Criteria**:
- 20 users using app daily for 4 weeks
- p50 latency <800ms for common queries
- $/DAU <$0.15
- Zero critical bugs
- Users describe Meza as "a friend" in unprompted interviews (see `09-testing-strategy.md`)

**Non-Goals**:
- No app store release
- No marketing
- No integrations beyond WhatsApp/SMS

**Timeline**: 4 weeks (parallel with alpha period)
**Target Tag**: `v0.5.0-m5-alpha`

---

## M6: v1.0 General Availability

**Goal**: Public release. Sustainable, private, delightful.

**Deliverables**:
- [ ] App Store submission (iOS)
- [ ] Google Play submission (Android)
- [ ] Landing page with privacy-first messaging
- [ ] Pricing: free tier + premium subscription
- [ ] Support system (in-app feedback, email)
- [ ] Documentation: user guide, privacy whitepaper
- [ ] Incident response plan tested
- [ ] Marketing: founder-led, no paid acquisition
- [ ] M6 post-mortem and v1.1 planning

**Exit Criteria**:
- Live on App Store and Google Play
- First 1000 organic signups
- Unit economics positive (LTV/CAC > 3)
- NPS > 40
- No critical security incidents

**Non-Goals**:
- No viral growth features
- No enterprise/teams (post-v1)
- No new major integrations (deferred to v1.1+)

**Timeline**: 3 weeks
**Target Tag**: `v1.0.0`

---

## Post-v1 (Backlog)

Ordered by priority, not committed:

1. **On-device LLM** (optional download, privacy mode)
2. **WhatsApp chat import** — historical message ingestion
3. **Gmail OAuth ingest** — for relationship extraction
4. **Group context** — family dynamics, not 1:1
5. **Scheduling** — "remind me Friday at 5pm"
6. **Web client** — Flutter web or separate implementation
7. **Wearables** — WatchOS, Wear OS companion

---

## Dependency Graph

```
M1 (Presence)
  ↓
M2 (Voice) ←→ HTTP gateway (exists)
  ↓
M3 (Memory) ←→ Hive/CRDT, L1 cache
  ↓
M4 (Reach) ←→ L2/L3 cache, WhatsApp API
  ↓
M5 (Alpha) ←→ TestFlight, Play Internal
  ↓
M6 (GA)
```

**Critical Path**: M2 voice pipeline latency → M3 memory local storage → M4 semantic cache → M5 distribution hardening.

---

## Budget Enforcement per Milestone

| Milestone | Latency p95 Target | $/DAU Target | Cache Hit Rate |
|-----------|-------------------|--------------|----------------|
| M2 | <1200ms | <$0.05 (STT/TTS only) | N/A |
| M3 | <1000ms | <$0.08 | >40% (L1) |
| M4 | <800ms | <$0.12 | >60% (L1+L2+L3) |
| M5 | <800ms | <$0.15 | >65% |
| M6 | <800ms | <$0.15 | >70% |

CI fails if budgets exceeded. See `06-cost-budgets.md` and `.github/workflows/budgets.yml`.

---

## ADR Requirements per Milestone

| Milestone | Likely ADRs |
|-----------|-------------|
| M2 | Audio pipeline architecture, VAD provider selection |
| M3 | On-device encryption, CRDT sync strategy, PII classification |
| M4 | L2/L3 cache invalidation, outreach consent model |
| M5 | Distribution strategy, crash reporting (privacy-preserving) |
| M6 | Pricing model, support scaling, incident response |

Use `/new-adr` workflow when decisions arise.

---

## Success Signals (from `00-vision.md`)

- **M3**: User says "Meza remembered my mom's birthday before I did"
- **M4**: User describes sending outreach as "Meza nudged me to be thoughtful"
- **M5**: User unprompted: "feels like a friend"
- **M6**: Organic growth through word-of-mouth

---

## Risk Register

| Risk | Milestone | Mitigation |
|------|-----------|------------|
| STT latency too high | M2 | Provider fallback (Groq/Cerebras/Deepgram) |
| Hive encryption performance | M3 | Benchmark early, consider SQLCipher |
| WhatsApp API rejection | M4 | SMS fallback, re-apply with better use-case description |
| Alpha users churn | M5 | Weekly interviews, rapid iteration |
| Unit economics unfavorable | M6 | Optimize cache, raise prices, or delay GA |

---

*Last updated: April 2026*
*Next review: Post M2 completion*
