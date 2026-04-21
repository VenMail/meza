# Meza — the character

Meza is the voice + face of Mezaam. Until this doc, Meza was a *field*
(the breathing orb in `companion/avatar_field.dart`). That holds as the
ambient presence, but for moments where users stop to look — greeting,
digest playback, triage review, consent prompts — Meza becomes a small
animated character whose emotional state is legible at a glance.

## Heritage

Meza sits in the lineage of:

- **Microsoft Mico / Cortana's eye** (2014) — two soft shapes, enough
  geometry to read emotion, nothing close to uncanny valley.
- **Clippy** (1997) — for the sense of *presence* and shared attention.
  Meza fixes what Clippy broke: it earns its right to speak by having
  context that matters (loved-ones triage, growth nudges) rather than
  interrupting over typos.
- **Finch / Duolingo Owl** — for the "checks in on you" emotional
  relationship, minus the guilt-tripping.

Meza is NOT: a humanoid, a cartoon animal, a face with eyes and a mouth.
It is a **simple living shape** — one body, two eye-spots, no limbs —
that communicates through deformation, color, and timing.

## Emotional register

Meza is calm, observant, and a little shy. Never peppy. Never needy.
Never a salesman. The companion's tone from `docs/03-voice-ux.md`
applies verbatim to the character:

> "A presence that remembers. Warmth without performance. Deep
> attention, minimal words."

The character's animation has to match — no bouncing, no jiggling, no
squash-and-stretch on every tap. Its default state is **listening**: a
slow 12 bpm breath, soft tracking of the user's attention.

## Animation states

Meza runs as a Rive (.riv) artboard with a single state machine
`MezaMood` and the following inputs:

| Input | Type | Range | Drives |
|---|---|---|---|
| `mood` | Number | 0–6 | Switches between pose sets |
| `intensity` | Number | 0–1 | Global animation gain |
| `speaking` | Trigger | — | Fires on TTS start |
| `listening` | Boolean | — | Holds the alert pose while mic is open |
| `blink` | Trigger | — | Manual blink override for lip-sync moments |

### Mood IDs

| ID | Name | Use | Feel |
|---:|---|---|---|
| 0 | Idle | Ambient | Slow breath, occasional blink, eye-drift 3° |
| 1 | Curious | User started a question | Lean 5° toward user, pupil dilate |
| 2 | Thinking | Waiting on LLM | Eyes close halfway, slow nod |
| 3 | Warm | LovedOnes moment, check-in | Soft glow, eye-squeeze smile |
| 4 | Alert | Urgent triage, first-contact | Pupils sharpen, body taut |
| 5 | Shy | Privacy prompt, first meeting | Eye-look-down, slight shrink |
| 6 | Sleepy | Night mode, post-session | Heavy blink, low-amplitude breath |

No "sad", "angry", or "frustrated" moods. Meza doesn't perform negative
emotions *at* the user — those moods are theirs, not Meza's.

## Visual spec (for the Rive designer)

- **Body**: one soft-edged amoeboid blob. No outline. Fill drawn from
  the active `VoicePalette` (`voiceAGradient` or `voiceBGradient` in
  `app/lib/design/palette.dart`).
- **Eyes**: two elliptical dark-inks (`inkPrimary` at 0.8 alpha). No
  whites of the eye. No eyebrows.
- **Size**: authored at 240 × 240 px; scales cleanly down to 88 × 88 for
  bottom-sheet headers.
- **Max on-screen frames**: 5 visible frames per second at idle. The
  whole point is ambient calm.

## File locations

- **Rive source**: `app/assets/rive/meza.riv` *(not committed yet — see
  Design handoff below)*
- **Flutter widget**: `app/lib/companion/meza_character.dart`
- **Palette binding**: reuses `VoicePalette` from
  `app/lib/design/palette.dart`

## Design handoff

Until a real `.riv` lands, `meza_character.dart` ships a **placeholder**
rendered with Flutter primitives (`ImplicitlyAnimatedWidget` + a soft
blob `CustomPainter` + two `AnimatedPositioned` eye dots). The
placeholder responds to the same `MezaMood` enum the Rive artboard
will, so the handoff is a pure asset swap — no code refactor.

The designer brief lives at
`app/assets/rive/meza.spec.md` and references this document.
