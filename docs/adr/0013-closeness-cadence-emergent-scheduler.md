# 0013 — M4 Relationships & Outreach: closeness, cadence, emergent scheduler

- **Status:** Accepted
- **Date:** 2026-04-17
- **Deciders:** core

## Context

M4 (`docs/12-milestones.md`) commits Meza to four interlocking behaviors:

- A closeness score in [0, 1] per (user, person) that reflects **depth**, not frequency.
- A cadence model that learns each relationship's "healthy" contact interval without the user specifying one.
- An **emergent** scheduler that surfaces nudges when a cadence gap grows past healthy, **not** via cron or fixed schedules.
- A consent-first outreach flow that drafts messages in the user's voice, routes through WhatsApp Cloud API, and never sends without an explicit user confirmation.

The psychology brief (`docs/04-psychology.md`) and the non-goals doc (`docs/10-non-goals.md`) constrain us hard:

- No streaks, badges, leaderboards, or metric-cited nudges. The nudge may say "Thinking of your dad today?" but not "18 days since you messaged him."
- No scheduled-at-exact-time features in v1.
- No automatic sending. Every outbound message is drafted → reviewed → sent by the user.
- Success is depth, not DAU. The scoring algorithm must not reward frequency for its own sake.
- Consent grain is per-person × per-channel × per-data-type (docs/05-privacy-security.md).

Several algorithms were considered (exponential-decay-only, frequency-only, emotional-valence-only). The chosen approach combines four signals into a single bounded score and derives cadence as a **learned target**, not a user setting.

## Decision

### 1. Closeness scoring

`closeness(user, person) ∈ [0, 1]` is a weighted blend of four normalized signals:

- **Recency (R):** how recently the last interaction happened, decayed over time. `R = exp(-t / τ_R)` where `t` is days since last contact and `τ_R = 30` days. Saturates to 1.0 on the day of contact, halves every ~21 days.
- **Depth (D):** mean emotional valence + self-disclosure markers across recent interactions, in [0, 1]. Derived from per-interaction `EmotionalValence` values produced by the on-device classifier; the server holds only the running mean.
- **Reciprocity (P):** 1.0 when both sides have initiated at least once in the trailing window; 0.5 when only one side has; 0 when neither side has. Keeps the score honest about one-sided relationships.
- **Consistency (C):** `exp(-var(gaps) / τ_C²)` — lower variance in inter-contact gaps means a steadier relationship. τ_C = 30 days.

Final score:

```
closeness = 0.35·R + 0.35·D + 0.20·P + 0.10·C
```

Weights chosen to dominate on depth + recency, keep reciprocity as a meaningful secondary, and treat consistency as a small tiebreaker. Weights are compile-time constants in `core/relationships/`; changes require a new ADR.

### 2. Cadence learning

Cadence is **not** a user input. For each (user, person) we compute the median of recent inter-contact gap durations and round to a friendly integer (in days). A "healthy cadence" is this median. A "gap grew past healthy" check is `current_gap > 1.5 × median_gap`, clamped to a floor of 7 days (so a previously-intense relationship that's been quiet a week doesn't immediately nudge).

We keep the window at the last 12 interactions — enough for median stability, short enough to track genuine rhythm changes.

### 3. Emergent scheduler

The scheduler runs when the user is already in the app (e.g. at end-of-turn or on open), not on a cron. It walks the user's closeness-sorted person list, scores each one's `gap_ratio = current_gap / median_gap`, and emits a nudge only when:

1. `gap_ratio > 1.5` AND `current_gap >= 7 days`, AND
2. `closeness >= 0.4` (we don't nudge about weak ties), AND
3. The person has at least one *emotionally-framed* prompt available (copy matrix below), AND
4. The user has not suppressed nudges for this person in the last 24h.

Nudges are capped at **1 per user per session** and **3 per user per day** to respect the silence-is-a-feature brief.

Copy is **emotion-framed**:

- "Thinking of {handle}?" (depth/recency trigger)
- "Want to tell {handle} something?" (reciprocity trigger)
- "{handle}'s been on my mind too." (consistency drop trigger)

**Forbidden copy** (grep-checked in CI already via budgets.yml):

- "{handle} hasn't heard from you in N days"
- "Your streak with {handle} will end"
- "You're falling behind"

### 4. Outreach flow

Drafts land in a consent-gated send queue keyed on the person's consent grant + the user's active outreach session. The flow:

1. User (or scheduler) requests a draft → `OutreachEngine::draft`.
2. The engine pulls memory snippets about the person (via `Companion`), pulls the person's closeness + cadence, and composes a short message in the user's voice.
3. The draft is stored with status `pending_review`. The user reviews it in the client.
4. On user confirm → status goes to `approved`, then dispatched through the `MessageDeliverer` trait.
5. The *only* backend production implements is the **WhatsApp Cloud API** — no unofficial clients, no scraping. The dispatcher enforces the consent grant at send time (defense-in-depth; the draft already required it).
6. A `MockDeliverer` ships in-crate for tests and the dev harness.

First-contact handshake (docs/05-privacy-security.md): before any message goes to a person we haven't sent to before, the user sees an explicit "First message to {handle}" confirmation that also offers the contact a disclosure that Meza holds memories about them, with a redaction-request path.

## Consequences

### Positive
- Closeness score is bounded, interpretable, and respects the "depth over frequency" brief.
- Scheduler being **emergent** rather than cron-driven keeps Meza from being a notification nagger.
- Consent + first-contact handshake + mock deliverer means we can land M4 end-to-end and gate the real WhatsApp path on Cloud API approval.
- Reciprocity signal catches the "Meza nudges me to message someone who never messages me back" failure mode.

### Negative / trade-offs
- Four-signal blend needs per-interaction emotional-valence input, which depends on on-device classification quality. A bad classifier degrades D and therefore closeness.
- Cadence median stabilizes slowly — a new relationship gets flaky cadence for the first few contacts.
- Consistency signal requires at least 3 interactions; before that C = 0 so the score is dominated by R + D + P.
- "Healthy cadence" is a rolling target; a user who deliberately reduces contact with someone (grief, boundary-setting) will be nudged until the window rolls past the previous cadence. The suppression knob (24h snooze per person) is the escape hatch; we revisit field-test data in M5.

### Neutral
- The outreach engine lives in `core/outreach/` — the one crate (beyond `core/router/`) allowed to reach outward to a messaging endpoint, enforced by `.github/workflows/budgets.yml`.
- Closeness weights and τ values are compile-time constants; changes require an ADR so the behavior of "what Meza thinks about your relationships" can't drift silently.

## Alternatives considered

- **Frequency-only scoring.** Rejected: rewards broadcast contact over depth, directly contradicts `docs/04-psychology.md`.
- **Cron scheduler with a user-set cadence.** Rejected: dark-patterns territory ("you set 7 days, you missed it") and explicit non-goal.
- **Learned model for nudge timing.** Rejected for v1 — not enough data, and a learned model makes the "why did Meza nudge me?" question opaque. A rule-based emergent scheduler is explainable.
- **Sending without explicit review.** Rejected: violates consent-first invariant (docs/05-privacy-security.md).
- **WhatsApp unofficial clients.** Rejected: `docs/10-non-goals.md` forbids `whatsmeow`, `baileys`, etc. CI enforces.

## Links

- Spec: [`../12-milestones.md`](../12-milestones.md) M4
- Psychology: [`../04-psychology.md`](../04-psychology.md)
- Consent: [`../05-privacy-security.md`](../05-privacy-security.md)
- Integrations: [`../07-integrations.md`](../07-integrations.md)
- Non-goals: [`../10-non-goals.md`](../10-non-goals.md)
- Related ADRs: [0008](0008-pgvector-age.md), [0011](0011-automerge-crdt.md)
