# 00 - Vision

## Mission

Mezaam is a relationship-aware AI communications client. It starts with email
because email is where work, promises, opportunities, social debt, and quiet
relationship context already live. The product wins when a busy person connects
mail and quickly feels: "this understands what I do, who matters, what I owe,
what changed, and what can safely leave my attention."

The companion voice remains important, but it is no longer the product spine.
Meza is the interaction layer for explaining, drafting, searching, teaching, and
acting. The core product is the private command center for relationships,
communications, decisions, and action.

## The First Viral Moment

Within 10 minutes of Gmail connection, Mezaam should produce a private command
center with cited answers to:

1. Who needs me?
2. What do I owe?
3. Who am I waiting on?
4. What changed with important people or organizations?
5. Which relationships or opportunities matter right now?
6. What can be cleared safely?

Every recommendation must explain why it matters and cite the messages that
support it. No primary Gmail action may claim success until the provider
confirms it. Outbound human replies require explicit approval in beta.

## Launch Wedge

Closed beta targets high-volume Gmail users first:

1. Founders and operators who cannot let opportunities or investors slip.
2. Senior engineers and CTOs balancing recruiting, vendors, incidents, and
   internal promises.
3. Product and project leaders managing decisions across many people.
4. Investors, journalists, and tech enthusiasts whose inbox is also a network.

Outlook follows through Microsoft Graph. IMAP remains degraded read-mostly
support because it cannot match Gmail/Graph reliability for relationship-aware
actions.

## Product Principles

1. Mail-first, not inbox-skinned: group by people, projects, commitments, and
   intent rather than raw chronology.
2. Understanding before automation: learn user goals, tone, projects,
   commitments, relationship history, corrections, and deletion preferences.
3. Trust is the feature: citations, reversible low-risk actions, staged
   permissions, secure tokens, encrypted local cache, and a permanent ledger.
4. Autonomy is earned: recommend-only, one-click approval, supervised rules,
   then reversible autopilot for low-risk cleanup. Never silently send human
   replies in v1.
5. Voice is for command and intimacy: use Realtime voice for low-latency
   control and dictation, not as a substitute for a useful command center.
6. No visible mock paths in the primary Gmail flow: empty states must be honest,
   and failed provider work must remain durable and actionable.

## Core Surfaces

1. Onboarding: connect Gmail, explain scopes, sync, then ask only role, current
   goals, and preferred email style.
2. First insight screen: top people and organizations, active projects,
   unresolved commitments, ignored important threads, high-leverage replies,
   and safe cleanup.
3. Daily Command Center: who needs me, waiting on me, waiting on them,
   relationship changes, opportunities, safe clears, and action queue.
4. Email detail: full thread, participants, prior relationship context,
   commitments, attachments, sender trust, reply suggestions, alternate tones,
   and risk warnings.
5. Action Queue: approve, edit, snooze, reject, undo where available, or teach
   the assistant.
6. Relationship Memory: editable person/org facts with source citations,
   confidence, last seen, correction, export, and forget controls.
7. Universal Ask: "What do I owe Sarah?", "What changed with Acme?", "Draft
   the reply I'd actually send", "Who am I neglecting?", "Clear the safe stuff."

## Success Signals

1. Time from Gmail connect to first cited insight.
2. Percent of command-center cards with user-confirmed usefulness.
3. Approved draft rate and edit distance before send.
4. Resolved commitments per active user per week.
5. Undo/rejection rate by action type.
6. Week-4 retention for Gmail-heavy beta users.
7. Qualitative: users say it "knows my work", "knows who matters", or "handles
   email the way I would."

## Related

- [completion-plan.md](completion-plan.md) - implementation spec and remaining
  roadmap
- [01-architecture.md](01-architecture.md) - system shape
- [05-privacy-security.md](05-privacy-security.md) - trust and data handling
- [09-testing-strategy.md](09-testing-strategy.md) - acceptance gates
