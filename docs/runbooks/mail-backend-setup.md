# Mail Backend Setup

Everything that the mail backend needs is auto-detected at runtime *except*
one thing: **Google OAuth client credentials**. This runbook is a single-page
checklist for a fresh environment — once the env vars below are set, the
gateway + venmail worker boot into a fully functional mail ingest + delta
sync pipeline with no placeholders.

## What is and isn't auto-configured

| Concern | Source | Action required |
| --- | --- | --- |
| IMAP/SMTP server for any email domain | `mezaam-mailconfig` (provider DB → Mozilla ISPDB → DNS SRV → heuristic) | None |
| Auth method (OAuth vs password) per domain | Same resolver | None |
| Sync cursor / idempotency | Postgres migration 0010 + sqflite | Run migration |
| Offline search & attachment cache | sqflite FTS5, 20 MB LRU (client) | None |
| Venmail API endpoint | Worker default (`https://api.venmail.io/v1`) | None |
| Google OAuth for Gmail accounts | **Environment** | **Set env vars below** |
| Venmail API access | **Environment** | **Set bearer token** |

## Required environment variables

Set these on the gateway host (and the venmail worker host, if deployed
separately). Everything else in the mail stack has a working default.

```bash
# Google OAuth (needed when a user connects a @gmail.com or Google Workspace account)
GOOGLE_OAUTH_CLIENT_ID=<from Google Cloud console → OAuth 2.0 Client ID>
GOOGLE_OAUTH_CLIENT_SECRET=<same screen>
GOOGLE_OAUTH_REDIRECT_URI=https://<your-gateway-host>/v1/imap/oauth/google/callback

# Venmail API (needed for the career-signal ingest worker)
#   Token format: ma-vm_<prefix>_<secret>
#   Required scopes: inbox:read, thread:read
VENMAIL_BEARER_TOKEN=<from Venmail admin panel>

# (Optional) Postgres connection — if unset, falls back to dev in-memory stubs
DATABASE_URL=postgres://mezaam:<pw>@<host>:5432/mezaam
```

### Obtaining Google OAuth credentials

1. Google Cloud Console → **APIs & Services** → **Credentials**.
2. Create a new **OAuth 2.0 Client ID** (type: *Web application*).
3. Under **Authorized redirect URIs**, add the exact `GOOGLE_OAUTH_REDIRECT_URI`
   value above. The gateway rejects mismatches.
4. Enable the **Gmail API** for the project (**APIs & Services → Library**).
5. For production, submit the app for OAuth verification with the scopes
   `https://mail.google.com/`, `email`, and `profile`.

### How the OAuth proxy works

The mobile client never sees the `client_secret`. Flow:

1. Client generates a PKCE verifier + SHA256 challenge.
2. `POST /v1/oauth/google/authorize {code_challenge}` → gateway returns
   the Google consent URL with `mezaam.com`'s `client_id` baked in.
3. Client opens the URL in a system browser (required by Google's
   mobile OAuth policy).
4. Google redirects to `GOOGLE_OAUTH_REDIRECT_URI` with `code=...`. The
   gateway's redirect handler forwards the code back to the app (deep
   link or polling — client's choice).
5. `POST /v1/oauth/google/exchange {code, code_verifier}` → gateway
   exchanges with Google (using the client_secret) and returns
   `access_token` + `refresh_token` + `email`.
6. Client stores both in its secure keystore. The gateway persists
   nothing.
7. On expiry: `POST /v1/oauth/google/refresh {refresh_token}` →
   gateway refreshes with Google and returns a new access token.

This is the **transitional contract**: when mezaam.com eventually ships
its own first-party mobile OAuth client (requires full Google
verification + sensitive-scope audit), the same endpoints keep working
and the client-side code doesn't change.

## How auto-detection works

When a user types their email address in the connect-account screen:

1. **Provider DB lookup** (`core/mailconfig/src/providers.rs`) — covers
   Gmail, Microsoft 365/Outlook.com, Yahoo, iCloud, Fastmail, AOL, Zoho,
   Yandex, GMX, and Proton Mail (Bridge). Returns in <1 ms with no network.
2. **Mozilla ISPDB** (`ispdb.rs`) — fetches
   `https://autoconfig.<domain>/mail/config-v1.1.xml`, then
   `https://<domain>/.well-known/autoconfig/mail/config-v1.1.xml`, then
   `https://autoconfig.thunderbird.net/v1.1/<domain>`. Covers most
   university + corporate webmail hosts.
3. **DNS SRV** (`srv.rs`) — RFC 6186 lookup for `_imaps._tcp.<domain>` and
   `_submissions._tcp.<domain>`, with STARTTLS fallbacks. Handles
   self-hosted admins who published SRV records.
4. **Heuristic fallback** — `mail.<domain>:993 TLS` + `mail.<domain>:587
   STARTTLS`, flagged `requires_verification: true` so the client shows a
   "confirm these look right" step before saving.

No hardcoded vendor list beyond the provider DB above. New webmail hosts
light up automatically through steps 2–3.

## Smoke test

```bash
# 1. Boot the gateway (it will log which env vars were picked up).
cargo run -p mezaam-gateway

# 2. Verify autoconfig end-to-end.
curl -s http://127.0.0.1:8080/v1/imap/autoconfig \
  -H 'content-type: application/json' \
  -d '{"email":"you@gmail.com"}' | jq

# Expected: {"imap":{"host":"imap.gmail.com","port":993,"security":"Tls",...},
#            "smtp":{"host":"smtp.gmail.com","port":587,"security":"StartTls",...},
#            "source":"ProviderDatabase","requires_verification":false,...}

# 3. Apply the mail migration.
psql "$DATABASE_URL" -f infra/migrations/0010_mail_backend.sql
```

If the autoconfig smoke test returns data and the migration applies
cleanly, the backend is ready. The Flutter client will sync against
`/v1/mail/delta` and drain its outbound queue via `/v1/mail/apply` with
no additional configuration.

## Voice-first triage

The gateway classifies every ingested message through `mezaam-triage`
before it reaches the UI. Three layers:

1. **Rules** (offline, free) — RFC 2369 `List-Unsubscribe`, `Precedence:
   bulk`, known commerce/newsletter domains, DMARC verdict, promo
   subject markers. Handles ~60 % of typical inbox traffic.
2. **Relationship override** (offline, free) — sender address resolved
   against the people graph. Closeness ≥ 0.75 → LovedOnes. ≥ 0.55 →
   Personal. Beats all content heuristics — a heartfelt email from Mom
   with an unsubscribe footer is still LovedOnes.
3. **LLM fallback** (paid, bounded) — anything the first two layers
   marked `Confidence::NeedsLlm`. Batched (cap 40 per tick) so the cost
   envelope is predictable.

Endpoints:

```bash
# Classify a batch
curl -s http://127.0.0.1:8080/v1/triage/classify \
  -H 'content-type: application/json' \
  -d '{"messages":[{"subject":"Urgent: review tonight","from_address":"boss@work.example","dmarc_pass":true}]}'

# Produce a voice digest from verdicts
curl -s http://127.0.0.1:8080/v1/triage/digest \
  -H 'content-type: application/json' \
  -d '{"verdicts":[{...}]}'
# → {"line":"2 notes from Mira. 1 important. 5 low-signal items."}
```

The digest is one speakable line capped at four beats. It intentionally
omits Noise unless the inbox is *only* noise — we refuse to anxiety-ify
the check-in.

## Offline guarantees

The Flutter client (`app/lib/mail/`) is offline-first by construction:

- **Reads** go to sqflite first — inbox, thread view, and FTS5 search all
  work with the gateway down.
- **Writes** (mark-read, archive, send-draft) land in `outbound_queue`
  with an idempotency key and are replayed on reconnect.
- **Attachments** up to 20 MB total are cached on disk under the app
  support directory. LRU eviction keys off `last_accessed`, so the files
  a user actually opens survive the longest.
- **Delta sync** pulls from `/v1/mail/delta?since=<last_server_seq>` —
  network failures bump `failure_streak` and retry; they never block the
  UI.

No additional client config is required. The cache and queue are created
on first launch.
