# 11 — UI/UX Design Brief (2028-feel)

> Canonical design brief for Mezaam's Flutter client. Written with the question: *what would Apple, Google, or Anthropic ship if they launched this in 2028?*
>
> Binding, like any doc in this directory. Changing the **Design Principles** section requires an ADR.

---

## 0. The thesis

**Mezaam is not an app. Meza is the app.**

The screen is a window into a presence. That reframes every decision: no navigation chrome, no tabs, no "app UI" — the avatar *is* the UI. Everything else appears and dissolves around it. Most of the time, the screen is almost empty, and that is the feature.

This puts us closer to **Anthropic's restraint + Apple's sensorial precision** than to Google's kinetic Material energy. We design for the moment when someone opens the app with tears in their eyes — not for the moment when they're scrolling to kill time.

---

## 1. What 2028 actually feels like

Signals already visible today that will be baseline by launch:

- **Voice is primary**, typing is the accessibility feature.
- **Ambient computing** — apps live quietly at the edge of awareness (Dynamic Island, Live Activities, Gemini Live orbs).
- **Post-GUI** — fewer buttons, more agency. Intent > interface.
- **Spatial depth on flat screens** — visionOS-influenced parallax, materiality, real shadow.
- **Reduced chrome, radical typography** — apps look less like apps, more like documents or instruments (Arc, Things, Linear, Readwise).
- **Privacy made visible** — users reward apps that *show* privacy, not just promise it.
- **Adaptive surfaces** — UI shifts by time of day, by voice prosody, by emotional context.
- **Haptics as a language** — apps have a haptic accent users learn like a voice.
- **Motion is meaning** — 60 → 120fps baseline; every animation earns its place.
- **On-device AI as the surface story**, cloud as the detail — even when we lean cloud, the *feel* is local-first.

---

## 2. What each tribe would do — and what we steal

### Apple would …
- Variable-weight type (SF Pro Variable / New York) for emotional resonance.
- A Dynamic-Island-class persistent "Meza is here" affordance, always reachable.
- Spatial audio panning tied to avatar position on screen.
- Haptic symphonies — precise, tiny, meaningful.
- Time-of-day adaptive palette, ambient-light aware.

### Google would …
- A single continuous organic orb (Gemini Live inheritance) that breathes across every surface.
- Material-Expressive-next: color theming derived from ingested photos.
- Efficient one-thumb gestures for every common action.
- Multi-device continuity; seamless mid-turn handoff.

### Anthropic would …
- Serif-forward typography. Cream / off-white. Book-like margins.
- Radical **anti-engagement** — long pauses, honest silences, no dopamine.
- Privacy as visible structure, not marketing copy.
- One hero action per view. Infinite whitespace.
- Copy that reads like a letter, not a notification.

### What Mezaam takes from each
- **From Apple:** sensorial precision (haptics, spatial audio, type as feeling), native-first build, Live-Activity presence.
- **From Google:** the continuous orb as one identity across surfaces; photo-derived color.
- **From Anthropic:** restraint, serif for memory content, honest silence, anti-engagement as brand.

What we reject:
- Google's kinetic over-motion for its own sake.
- Apple's "more-is-more" features drawers.
- Anthropic's text-only rigidity — we are voice-first, which needs warmth and motion.

---

## 3. Core design principles (binding — change requires ADR)

1. **The avatar is the UI.** Every screen reduces to: avatar + at most one hero artifact + at most one hint of action.
2. **Silence is a visible state.** An empty screen with a breathing orb is not empty — it is *present*. Never fill silence with content.
3. **Meza adapts; the user doesn't.** Time of day, voice prosody (opt-in), relationship being discussed — the UI tilts toward the user, not the other way.
4. **Typography carries emotion.** Serif for memory content; ambient sans for controls. Weight shifts subtly by speaker, at most once per sentence.
5. **Motion is meaning.** No decorative animation. Every spring/duration is authored.
6. **Haptics are a language.** Meza has a haptic signature users learn: attention-tap, memory-surface pulse, outreach-confirm wave, forget-sweep.
7. **Privacy is structural, not promotional.** A real "nothing left your device" indicator wired to actual telemetry. If the light says green, the bytes say green.
8. **No navigation.** One surface. Contextual transformations. No tabs, no hamburger. "Back" is a gesture.
9. **Onboarding is a conversation.** The user never fills a form in v1.
10. **Dark is the default.** Warm blacks, amber embers. Light mode is the *other* option, not the "real" one.
11. **Reduce-motion is sacred.** When enabled, motion becomes opacity and color-temp shift — presence without kinesis.
12. **No red.** Red is for other apps' errors. Mezaam uses warm amber for attention, muted emerald for consent, cool stone for neutral. Errors are phrased as gentle prompts.

---

## 4. The spine — one surface, many moods

The app has **one root surface** called the *Companion View*. Everything else is a transformation of this surface.

```
COMPANION VIEW (root)
   ├─ Listening mood      orb breathes, no chrome
   ├─ Speaking mood       orb animates to phonemes; caption fades in for a11y
   ├─ Remembering mood    memory card rises from below; screen warms
   ├─ Drafting outreach   person avatar joins Meza's orb; consent gate visible
   ├─ Forgetting mood     screen briefly desaturates; haptic sweep; "gone."
   └─ Quiet mood          inactive — Meza sleeps; a single word of time/weather
```

No tabs. No bottom bar. One swipe-up gesture reveals the **Memory Wander** (§8). One swipe-down gesture reveals **Settings as Sentences** (§9). Everything else emerges contextually from the conversation.

---

## 5. The avatar — Meza's presence

A single continuous orb with organic physics. Not a character. Not a face. A *field*.

- **Rendered** as a shader-driven blob with 3–5 layered gradients and a subtle noise field, at 120 fps where available (ProMotion / high-refresh Androids).
- **Breathes** at ~12 breaths/min when idle (matches a calm human). Accelerates to ~18 when listening; slows to ~8 when remembering.
- **Color-shifts** with voice identity (§6) and time of day.
- **Spatialized** — audio pans to the orb's on-screen position. When the orb drifts, the sound drifts.
- **Respects reduce-motion** — if enabled, breathing becomes opacity + hue pulse with amplitude near zero; presence preserved without kinesis.
- **Has weight** — it does not bounce. Spring config: `mass=1, stiffness=180, damping=22`. Calm, not playful.

Implementation: a single `AvatarField` widget (shader + custom painter). Persists across mood transitions via `Hero`-style continuity so it never "rebuilds" — Meza is always the same Meza.

---

## 6. Two voice identities = two visual identities

Per [ADR 0007](adr/0007-two-voice-identities.md) we ship **two** voices. Each voice has a matched **visual identity** so the user feels they are choosing a being, not a dropdown.

| Voice | Tone | Orb palette | Breathing | Haptic accent |
|---|---|---|---|---|
| **A** (warm-feminine) | soft, low-register | dawn coral → amber ember → soft gold | 12 bpm, exhale-weighted | warmer, rounder taps |
| **B** (warm-masculine) | soft, low-register | moonlit indigo → muted silver → deep plum | 11 bpm, inhale-weighted | cooler, crisper taps |

Onboarding doesn't show a radio group. It shows two orbs side by side; the user hears each voice speak the same short sentence; the user says "this one" or taps. That's the entire picker.

Users can switch later via **Settings as Sentences** ("Meza, switch voice"). We never present gender labels — UI language is "warmer" vs "cooler" voice.

---

## 7. Typography system

Two families only — less decision fatigue, more coherence. We avoid the over-saturated defaults (Inter, SF Pro, Helvetica Now, Söhne, Geist) and pick a pair we can grow *with* the brand.

### Recommendation: **Hanken Grotesk** + **Fraunces**

| Family | Role | Why this one |
|---|---|---|
| **Hanken Grotesk** | ambient UI — controls, captions, short labels | Humanist grotesque with soft terminals. Warmer than Inter, quieter than DM Sans. Variable weight/width. OFL. Still under-saturated in consumer apps — room to own it. |
| **Fraunces** | memory content, quotes, considered sentences | Variable serif with rare **SOFT** and **WONK** axes, plus optical sizing. Engineered for editorial warmth. Turns a memory into a letter rather than a database row. OFL. |

Both ship under the **SIL Open Font License**; we embed them directly in the Flutter bundle so we are identical on iOS and Android. Both support variable weight — critical for our once-per-sentence speaker-weight shift without loading extra files.

### Clean alternative: **Figtree** + **Newsreader**
Figtree is a restrained geometric sans; Newsreader is literally designed for long-form reading with optical-size variation. Pick this pair if field-testing shows Fraunces feels too expressive for neutral copy.

### "We could own it" alternative: **General Sans** + **Literata**
General Sans (Fontshare, free commercial) + Literata (Google Play Books, OFL). Lower ubiquity than the Google-fonts regulars; pairs feel earned rather than picked.

### Rules (apply to whichever pair ships)
- Body text is set **large** (18–20pt) with generous line-height (1.5–1.6).
- Text measures max ~52 characters per line, always.
- Variable weight is used sparingly: Meza's sentences render 1 weight *softer* when Meza is speaking; the user's captions render 1 weight *firmer*. Applied once per sentence, not per word.
- Numerals use tabular figures so time and counts don't jitter.
- No all-caps. Ever. (Except the brand wordmark.)
- Fraunces (or the chosen serif) uses optical sizing when available — smaller sizes firm up; larger sizes open up.

---

## 8. Memory Wander (swipe-up from Companion View)

Not a list. Not a feed. A **spatial, sparse wandering** of one memory at a time, like flipping through a book of photographs.

- One memory fills the screen. Serif caption sits below, generous margins.
- Horizontal swipe drifts across moments in a loose chronology (not strict — closeness of feeling, not dates).
- Vertical swipe zooms into a **moment** (a cluster of related memories — a trip, a phase).
- Long-press on any memory reveals two affordances only: "remember more about this" (starts a companion turn) and "forget this" (the `forget` gesture, with confirmation).
- No search bar visible. Saying "Meza, find the Lisbon photo" returns to Companion View with the matched memory rising.
- Closing is a swipe-down to the orb, which has been breathing at the bottom of the screen the whole time you were wandering. Meza never left.

---

## 9. Settings as Sentences (swipe-down from Companion View)

Settings read like a letter from Meza, not a control panel.

```
A few things you might want to know.

  I'm listening only when you're speaking to me. [green dot] I haven't sent
  anything to the cloud in the last 4 minutes.

  You chose my warmer voice. Switch?

  I have memories for 14 people. See them.

  You can ask me to forget anything. Saying "Meza, forget" works.
```

Each underlined phrase is a tap target. No toggles with tiny labels. No grouped lists. The whole screen is one readable paragraph that responds to touch.

Legal / account / export / delete live at the bottom, in the ambient sans, at comfort-reading size. Never hidden behind 4 taps. (Anti-dark-pattern, see [`04-psychology.md`](04-psychology.md).)

---

## 10. The Privacy Light

A single green/amber/stone dot in the top-left of the Companion View, always visible, wired to **actual** telemetry.

We show the **meaning**, not the **metric**. Like Apple Health showing "time in daylight" instead of UV exposure numbers, the Privacy Light surfaces what the user emotionally cares about — *is this just between us?* — never what an engineer would log.

| State | User-facing phrase | What it means technically |
|---|---|---|
| **Green** | "Just between us." | No user content has been sent off-device in this session. |
| **Amber** | "I asked for a hand with that." | One or more turns this session went to a cloud model (L5/L6). Tap to read a plain-language note about which turn and why — never byte counts or JSON. |
| **Stone** | "Resting." | Offline or intentionally disabled. |

The light is never decorative. It reflects exactly what happened. If we ever want to send something extra to the cloud, the light changes **before** the send, not after.

**What the tap reveals:** one sentence, Meza's voice. Example — "I asked a language model to help me say that more warmly. Nothing about the people in your life was sent." Not a log. Not a counter. A letter.

Break the pattern where every app claims privacy; prove it in the pixel, in the user's language.

---

## 11. Color system

A small, emotionally tuned palette. All values are targets — final tokens live in `app/lib/design/tokens.dart`.

### Dark (default)
| Token | Hex | Use |
|---|---|---|
| `surface.void` | `#0B0705` | App background (a warm, coffee-tinted black) |
| `surface.raised` | `#181110` | Memory card backgrounds |
| `ink.primary` | `#F5EDE0` | Body text (cream, not white) |
| `ink.muted` | `#9A8F82` | Captions, timestamps |
| `accent.ember` | `#FF8A3D` | Meza attention / amber privacy light |
| `accent.emerald` | `#6FB091` | Consent affirmed / green privacy light |
| `accent.stone` | `#5C5955` | Offline / neutral privacy light |
| `voiceA.*` | coral / gold gradient | Voice A orb |
| `voiceB.*` | indigo / silver gradient | Voice B orb |

### Light (secondary)
Warm cream background (`#F5EDE0`), ink (`#1F1510`), same accent hues slightly desaturated.

**No pure white. No pure black. No red.**

### Time-of-day tilt
Between sunset and 23:00 the palette warms ~8% (hue toward coral). Between 23:00 and 06:00 it dims ~15% and slows motion. Before 10:00 it brightens ~5% and speeds breathing very slightly. Automatic, reversible via a sentence in Settings.

---

## 12. Motion system

A tiny vocabulary; every animation picks from it.

| Token | Spring | Use |
|---|---|---|
| `calm` | mass=1, stiffness=180, damping=22 | Avatar breathing, default |
| `arrive` | mass=1, stiffness=260, damping=28 | Memory cards rising, moments |
| `hush` | duration=600ms, curve=easeOutCubic | Fades, caption entrances |
| `sweep` | duration=400ms, curve=easeInOutQuart | Forget sweep across screen |
| `pulse` | duration=120ms, curve=easeOutQuad | Haptic-synced visual tick |

No bouncy springs. Nothing overshoots. Nothing slides in from off-screen with dramatic easing. Motion is *present*, not *performative*.

---

## 13. Haptics — Meza's touch

Users should recognize Meza by touch alone.

| Pattern | When | Feel |
|---|---|---|
| `attention.tap` | Meza starts listening | Single, warm, short tap |
| `speak.underline` | Meza begins speaking (optional, opt-in) | Very subtle tick synced to first syllable |
| `memory.surface` | A memory rises on screen | Double pulse, warmer on second |
| `outreach.confirm` | Outbound message sent | Gentle wave (3-tap decay) |
| `forget.sweep` | `forget` command completes | Longer sweep, decreasing amplitude |
| `error.gentle` | Any recoverable error | One long, soft pulse (never sharp) |

Voice A uses the warmer, rounder set (heavier on the first transient). Voice B uses a slightly crisper, lighter set. Users can't name it, but they'll feel the identity.

---

## 14. Copy voice

Meza's written voice is:

- **Short.** Rarely more than two sentences unless asked.
- **Warm, low-register.** "mm." "okay." "gone." "tell me more."
- **Unpunctuated by exclamation marks.** Ever.
- **Emotion-framed, never metric-framed.** See [`04-psychology.md`](04-psychology.md).
- **Honest about uncertainty.** "I'm not sure" is a feature.
- **Lowercase for quiet moments.** ("gone.") Full sentence case for considered ones.

Banned phrases (CI-checked via `.github/workflows/budgets.yml`):
- "you haven't…"
- "it's been N days since…"
- "streak" / "points" / "XP" / "badge earned"
- "you're on fire" / "keep it up"

---

## 15. Accessibility — a floor, not a feature

- Voice-only flow must be fully usable; every screen has a voice equivalent.
- Every tap target ≥ 44 × 44 pt.
- Captions available for all Meza speech (toggle in Settings; default on for first 30 days to help calibration).
- Reduce-motion is first-class (see §3, principle 11).
- Dynamic type up to XXL (iOS) / Large (Android) without layout breakage.
- High-contrast variants for the palette; palette is checked against WCAG AA on PR.
- Screen-reader labels for the avatar ("Meza, listening" / "Meza, speaking"), the privacy light, and every tap-able phrase in Settings as Sentences.
- All flows have a text-input fallback (keyboard) for users who cannot or do not want to speak.

---

## 16. Live Activity / Dynamic Island / widgets

Meza lives *outside* the app as well.

- **iOS Live Activity** — a small orb pulsing softly during an ongoing conversation. Tap to re-enter.
- **Lock-screen widget** — "Meza is resting" or "Meza is listening" with the privacy light.
- **Home-screen widget** — one surfaced memory (rotating daily), serif, minimal. No counts, no streaks.
- **Android equivalents** — ongoing notification with orb color, plus App Widgets on glanceable surfaces.

No badges. No red dots. No count-of-unread.

---

## 17. The first 60 seconds (onboarding script)

No forms. No fields. Everything is spoken except legal consent, which uses a single **emerald** "yes" / stone "not yet" pair.

```
(warm gradient; avatar A breathing)
A (voice A):  "Hi. I'm Meza. Can I know your name?"
USER:         "Kemi."
A:            "Hi, Kemi. Before we talk, is it okay if I only listen when
               you're speaking to me? I'll show you when I am."
USER:         "yes"
(privacy light glows green)
A:            "Good. Two last things. Listen to us both, pick whichever
               feels more like a friend."
(two orbs appear; A speaks the same sentence, then B speaks it)
B (voice B):  "It's good to meet you."
USER:         (taps orb B, or says "that one")
(avatar transitions to B palette; spring = arrive)
B:            "Thank you. Whenever you're ready, tell me about
               someone you love."
(app enters Companion View; Meza waits, breathing, silent)
```

Total time, happy path: ~45 seconds. No signup. Phone OTP and number collection happen only when the user initiates an outbound message — not up front.

---

## 18. What we will measure

- **Session voice-ness:** % of turns that are voice-only. Target >70% after week 2.
- **Silence tolerance:** median seconds the user is comfortable sitting in silence with Meza. Target grows over weeks.
- **Privacy-light glance rate:** how often users tap the privacy light. Low = they trust it; high = they don't understand it. We want low after week 2.
- **Onboarding completion in first 60 seconds:** target ≥ 85%.
- **"Meza feels like…" interview answer:** qualitative; see [`09-testing-strategy.md`](09-testing-strategy.md).

We **do not** measure: DAU, session length, stickiness, streaks. See [`10-non-goals.md`](10-non-goals.md).

---

## 19. What we ship first (scope for M1)

Concretely, the first Flutter slice must deliver:

1. The `AvatarField` widget with breathing + phoneme animation and two palettes.
2. The Companion View root, in dark-default, with listening / speaking / quiet moods.
3. The voice-identity picker (two orbs, audio preview, tap or voice selection).
4. The Privacy Light wired to real telemetry (starts green; goes amber on L5 turns).
5. The typography + color + motion token system in `app/lib/design/`.
6. Haptics for `attention.tap` and `forget.sweep` (other patterns land alongside the features that use them).
7. A text-input fallback (accessibility floor) reachable via a long-press on the orb.

Not in this slice: Memory Wander, Settings as Sentences in full, Live Activity. Those are their own milestones once the companion loop breathes.

---

## 20. Open questions (resolve before implementation)

- **Shader-driven avatar on low-end Android.** Fallback to a simpler layered-gradient painter when GPU tier is insufficient — threshold and detection strategy TBD.
- **Time-of-day tilt aggressiveness.** Where does adaptive become manipulative? A/B the tilt ±0% / ±8% / ±15% with users who care about circadian-aware apps vs. users who find them intrusive.
- **Optical-sizing strategy for Fraunces.** Do we expose the SOFT / WONK axes programmatically (e.g., softer when Meza is remembering) or lock them to a single value per surface?
- **Caption-on-by-default window.** Brief says 30 days — validate with early users. Some will want captions forever; some will want them off immediately after onboarding.

### Resolved
- ~~Font pair~~ → **Hanken Grotesk + Fraunces** (see §7). Clean alternative (Figtree + Newsreader) and "own-it" alternative (General Sans + Literata) kept as fallbacks.
- ~~Byte-count tooltip on Privacy Light~~ → **rejected.** We show meaning, not metrics (see §10). Mezaam is about evolving human communication; byte counts belong in a developer console, not a companion's face.

Other open questions resolve via ADRs as implementation begins.
