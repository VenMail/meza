# 00 — Vision

## Mission

Mezaam turns everyone into an Iron Man for their relationships: a voice-first AI companion that quietly collects the memories that matter, remembers everything about the people you love, and helps you stay close to them — in a way that feels warm, human, and never mechanical.

## The six pillars (non-negotiable)

1. **Voice-first, not voice-also.** Tapping is the fallback. The default verb is "talk".
2. **Presence, not screens.** Mezaam feels like a person sitting next to you — ambient, warm, low-chrome.
3. **Snappy or silent.** If a response isn't sub-300ms, we handle it on-device/cache or we don't speak over the user.
4. **Memory is sacred.** Everything ingested is encrypted, user-owned, exportable, redactable.
5. **Cost per active user ≈ $0.** Caching, small models, and smart routing carry the load. Free tier must be sustainable.
6. **Grow the circle, don't broadcast.** Every outbound message is intentional, personal, consented.

## The feeling we are building

**First 60 seconds:** user opens the app → warm ambient gradient + soft ambient sound → a voice ("Meza") greets them by name and asks one soft question. No forms. No fields. The avatar feels present — subtle breathing animation, spatial audio, haptics mirror speech cadence. The user picks one of **two curated voice identities** (warm-feminine, warm-masculine).

**Daily loop (emergent, not scripted):** a short "check-in" that adapts — some days it's 20 seconds ("thinking of Dad, want to send a voice note?"), other days it's a 3-min reflective chat that ends with a memory surfaced from two years ago. Never the same template twice.

**Deep loop:** user talks freely about their day → Meza weaves in people, prior moments, suggested outreach, birthdays, emotional continuity. Feels like a friend who was there yesterday.

**Outbound loop:** when the user says "let Kemi know I'm thinking of her", Meza drafts a voice note in the user's voice-style, previews it, sends via WhatsApp Business API. If Kemi isn't on Mezaam, a warm personal invite is attached — never a cold CTA.

## Success signals (not vanity metrics)

- % of sessions that are voice-only.
- Median turn latency (see [`06-cost-budgets.md`](06-cost-budgets.md)).
- Weekly "meaningful outreach" per user (outbound that got a reply).
- Week-4 retention > 45%.
- Qualitative: users describe Meza as "a friend" / "knows me".

## Related

- [`10-non-goals.md`](10-non-goals.md) — what Mezaam is **not**
- [`04-psychology.md`](04-psychology.md) — behavioral design rules
- [`06-cost-budgets.md`](06-cost-budgets.md) — enforced budgets
