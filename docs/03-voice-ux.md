# 03 — Voice UX

## Principles

- **No press-to-talk by default.** Continuous low-power VAD with a visible "Meza is listening" breathing orb.
- **Barge-in always on.** User can interrupt mid-sentence; TTS ducks in <80ms.
- **Silence is a feature.** Meza doesn't fill air. Pauses are respected.
- **Spatial audio + haptics.** Voice panned subtly; haptic ticks for attention cues, never for notifications.
- **One-glance screens.** Any visual is ambient info (timeline, person card), never a form.
- **No typing unless the user wants to.** Keyboard is a power-user tool.
- **Voice style adapts.** Meza adjusts tone/pace/warmth to the user over weeks.

## Two voice identities

At onboarding, the user picks one of two curated voices:

- **Voice A** — warm-feminine, mid-register, soft pacing.
- **Voice B** — warm-masculine, mid-register, soft pacing.

Both are provided by the same TTS vendor (ElevenLabs Turbo or Cartesia Sonic) for consistent prosody and barge-in responsiveness. The user can switch anytime.

**Not in v1:** custom voice cloning, celebrity voices, accent selection. See [`10-non-goals.md`](10-non-goals.md) and [ADR 0007](adr/0007-two-voice-identities.md).

## Latency budgets

Inherit from [`02-cache-architecture.md`](02-cache-architecture.md):

| Path | Target (first audio) |
|---|---|
| Cache hit (L1–L4) | < 350ms |
| Fast LLM (L5) | < 700ms |
| Deep LLM (L6) | < 1.4s |
| TTS barge-in duck | < 80ms |

If a path cannot meet its budget, the router **must** fail down to a cached or template response rather than make the user wait.

## VAD & interruption

- Continuous VAD on-device (low-power DSP where available).
- Endpoint detection tuned per-user over time (some users pause mid-sentence).
- Interruption model: user audio detected → TTS ducks to 0 in 80ms, LLM stream cancelled, new turn starts.
- Meza never "talks over" the user — if simultaneous speech detected, Meza yields.

## Avatar & presence cues

- Rive-driven avatar, subtle breathing animation at rest (~12 breaths/min).
- Speaking animation cadence matched to TTS phoneme timing.
- Listening state: orb gently pulses with user's voice amplitude.
- Thinking state: soft shimmer for up to 400ms, then either speak or yield silently.
- Spatial audio panned to match avatar position on screen.
- Haptics: short tick when Meza starts listening, gentle pulse for memory-surface moments. Never for marketing/notifications.

## Failure modes

- No network → Meza says one short apology, offers to remember the thought locally (note-to-self).
- STT low confidence → Meza asks once to repeat, then offers a soft-keyboard fallback.
- TTS provider down → platform-native TTS as fallback (voice identity note: sounds different, user is told once).
- Long LLM latency → Meza says one bridging phrase ("give me a moment") exactly once, never twice.
