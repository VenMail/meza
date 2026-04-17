# 07 — Integrations

## Scope v1

Only three integrations ship in v1:

1. **WhatsApp Business Cloud API** — outbound invites & user-initiated outreach drafts.
2. **Gmail OAuth ingest** — optional, user-controlled label filters.
3. **WhatsApp chat export importer** — user uploads a `.zip`/`.txt` from WhatsApp's "Export chat" feature.

Anything else is post-v1. See [`10-non-goals.md`](10-non-goals.md).

## WhatsApp Business Cloud API

### Allowed
- Send template messages (pre-approved by Meta) for invites and notifications.
- Send freeform messages within the 24-hour customer service window initiated by the user.
- Receive inbound messages via webhook.

### Forbidden (CI-enforced via dependency allowlist)
- MTProto / WhatsApp Web / whatsmeow / unofficial clients.
- Any form of personal chat scraping.
- Bulk/broadcast messaging.
- Automated follow-ups without user consent.

### Templates (pre-approved at M4)

- `invite_warm_v1` — "Hey {name}, {user} wanted you to see this — <personal note>. Want to say hi? <link>"
- `checkin_draft_v1` — voice-note preview template (user confirms before send).

### Throttling

- Max 3 outbound messages per recipient per 24h.
- Cool-off: 7 days after a non-response before re-invite.
- Global per-user cap: 20 outbound/day (abuse guard).

## Gmail OAuth ingest

### Scopes
- `gmail.readonly` only.
- Label filters: user selects labels/threads to ingest (default: none).

### Pipeline
- Go worker pulls messages in batches, streams to on-device (via user's signed-in client) for PII redaction and embedding.
- Server stores only redacted embeddings + minimal metadata (sender, date, label). Plaintext never leaves the device except into user-encrypted storage.
- No model training on content.

### Revoke
- In-app toggle + server-side revocation flow; hard-deletes derived embeddings.

## WhatsApp chat export importer

### Input
- `.zip` or `.txt` from WhatsApp "Export chat" (with or without media).
- User uploads via Flutter file picker.

### Pipeline
- Parser runs fully on-device (Rust).
- Extracts messages, timestamps, participants; assigns to `person` entities.
- PII-redacts, embeds, stores to memory graph.
- Media (if included) processed on-device for EXIF/scene tags before ciphertext upload to S3.

### Compliance
- We never store the raw export server-side.
- We warn the user that export contains other participants' messages; first-import flow requires an explicit consent step.

## Dependency allowlist (CI-enforced)

Allowed:
- `reqwest` / `tokio` / `axum` (Rust)
- Official Meta Graph API HTTP calls (no SDK required)
- `google-api-go-client` for Gmail (Go workers only)

Forbidden substrings in any `Cargo.toml` / `go.mod` / `pubspec.yaml`:
- `whatsmeow`, `mtproto`, `telethon`, `pyrogram`, `baileys`, `whatsapp-web`

CI job `budgets.yml` greps for these and fails the PR.
