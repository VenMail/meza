# 04 — Psychology & Behavioral Design

## What we optimize for

Depth of relationships, not DAU. A user who opens Mezaam twice a week and has more meaningful conversations with their people is a win. A user who opens it 20 times a day is a warning sign.

## Presence cues

- Breathing avatar, natural pause lengths tuned to the user's own speech rhythm.
- Voice prosody (warmth, pace) adapts over weeks — never changes suddenly.
- Meza remembers tiny things ("last time you mentioned your knee"). The hook is *being known*, not being entertained.

## Low-pressure nudges

**Never:**
- "You haven't called Dad in 18 days."
- "Your streak is about to break."
- "You've only reached out to 2 people this week."

**Always:**
- "Thinking of your dad today, want to say hi?"
- "Found an old photo of you and Kemi — want to see?"
- "You mentioned mom's knee — want to check in on her?"

Framing = emotion and care, never metrics.

## Variable reward, ethically

Surfaced memories are genuinely surprising (old photo, forgotten moment), drawn from the user's own memory graph. They are **not** randomized for engagement.

## Anti-patterns — forbidden in Mezaam

This list is enforced in code review and CI (`docs.yml` checks for banned strings in user-facing copy):

- **No streaks, no badges, no leaderboards.**
- **No guilt copy** ("you haven't...", "it's been X days since...").
- **No push notifications that cite metrics.**
- **No infinite scroll, no feed, no trending.**
- **No "people you may know" virality loop.**
- **No dark patterns** in consent, deletion, or account closure.
- **No default-opt-in** for any new person's data.
- **No gamification of relationships.**

## Consent-first outreach

- First contact with any `person` requires explicit user confirmation per channel.
- Every outbound template is pre-approved (WhatsApp Cloud API compliance + our own review).
- Invites attached to outbound messages are personal, short, and include an easy decline path.
- Recipients who decline or don't respond within a cool-off window are not re-invited automatically.

## "Forget" as a first-class verb

- `Meza, forget the last 5 minutes` → synchronous purge of turn transcripts + cache rows + embeddings.
- `Meza, forget everything about X` → cascades across memory graph with confirmation.
- Visible "forget" affordance in the app at every memory card.

## Success interview prompts (for field tests)

- "Does Meza feel like a friend, a tool, or something else?"
- "Has Meza ever said something that made you feel known?"
- "Has Meza ever said something that made you uncomfortable?"
- "Would you mind if Meza were gone tomorrow?"

Calibrate every release against these answers.
