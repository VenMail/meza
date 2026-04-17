# 10 — Non-Goals (what Mezaam is NOT)

> **Read this before every non-trivial change.**  
> If your idea would move Mezaam toward any item on this list, stop — open a discussion first, and if it's a genuine pivot, an ADR.

## Mezaam is not…

- **Not a group messaging app.** No group chats, no channels, no rooms.
- **Not a social feed.** No timeline-of-others, no likes, no comments, no "discover".
- **Not a CRM.** No pipelines, no tags-as-metrics, no contact-enrichment-as-a-feature.
- **Not a journaling app.** Memories are *relational* — about the people in your life — not purely personal diary entries.
- **Not a productivity tool.** No tasks, no calendars-as-primary, no todo lists.
- **Not a dating / networking app.** We never suggest new people to meet.
- **Not a content platform.** No stories, no posts, no profiles.

## We will not build (in v1)

- **Streaks, badges, leaderboards, points, XP.** Ever.
- **Metric-cited nudges** ("it's been 18 days since…").
- **Push notifications that aren't emotion-framed.**
- **"People you may know" loops** or virality hooks.
- **Default-opt-in** for any data ingest or any person's data.
- **On-device LLM.** Post-v1 only, as an opt-in download.
- **Telegram integration.** Deferred.
- **iMessage integration.** Deferred.
- **Custom voice cloning.** Two curated voices only.
- **Celebrity voices.** Two curated voices only.
- **Payment / premium tier.** v1 is free; monetization is post-launch.
- **Group features of any kind.**
- **Public profiles or sharing-to-public.**
- **A web app.** Mobile-first; companion web only considered post-v1.
- **Desktop apps.** Post-v1.
- **Ads, sponsored content, referral bounties.**

## Dependencies we will not introduce

- Any unofficial WhatsApp client (`whatsmeow`, `baileys`, `whatsapp-web`, etc.).
- Any MTProto / Telegram scraper.
- Any library > 50 MB without an ADR.
- Any GPL/AGPL-licensed library in the client.
- Any analytics SDK with default-on behavioral tracking.

## Patterns we will not adopt

- Dark patterns in consent / deletion / downgrade flows.
- Retention-metric-driven feature design.
- A/B tests that trade user wellbeing for engagement.
- "Growth hacks" that outreach without explicit consent.

---

If you believe an item here should change, write an ADR proposing the change and link the discussion. Silence is not approval.
