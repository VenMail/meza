# 0007 — Two curated voice identities

- **Status:** Accepted
- **Date:** 2026-04-17

## Context

Voice identity is core to Mezaam's "presence" feel. We must balance:

- User choice (people connect differently with different voices).
- Consistency (prosody, barge-in latency, quality) across identities.
- Cost and bundle size (free tier).
- Safety (no celebrity impersonation, no user cloning in v1).

## Decision

Ship **exactly two curated voices** at onboarding:

- **Voice A** — warm-feminine, mid-register, soft pacing.
- **Voice B** — warm-masculine, mid-register, soft pacing.

Both provided by the same TTS vendor (ElevenLabs Turbo or Cartesia Sonic) for consistent quality and interruption handling. The user picks one at onboarding and can switch anytime. The chosen voice adapts subtly to the user's speech rhythm over weeks.

Custom voice cloning, celebrity voices, and accent selection are explicit **non-goals** for v1. See [`../10-non-goals.md`](../10-non-goals.md).

## Consequences

### Positive
- Clear brand voice; easy to tune quality across two identities.
- Low decision fatigue for users at onboarding.
- Controllable cost (two pre-synthesized template clip sets possible).

### Negative / trade-offs
- Some users will want more options or their own voice; deferred.
- Gendered framing; we present them as voice tone, not gender labels, in UI copy.

### Neutral
- Final vendor pick (ElevenLabs vs Cartesia) resolves via A/B in M1; either satisfies this ADR.

## Alternatives considered

- **Single voice.** Rejected: removes a low-cost way to increase connection.
- **5+ voices.** Rejected: decision fatigue, QA cost.
- **User-cloned voice.** Rejected for v1: consent, safety, cost.

## Links

- [`../03-voice-ux.md`](../03-voice-ux.md)
- [`../10-non-goals.md`](../10-non-goals.md)
