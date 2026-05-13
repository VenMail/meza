# Venmail-powered Google OAuth — wiring guide

Mezaam piggy-backs on Venmail's verified Google OAuth client until it
gets its own verified one. This runbook explains exactly how it works,
what needs to be configured, and what happens on the user's phone.

## Why this setup

Mezaam does not yet have a verified Google Cloud project. Getting one
approved for sensitive scopes (`https://mail.google.com/`) takes weeks
and needs a third-party security audit. Venmail already has a verified
client. Borrowing it lets us ship the preview today and swap to a
Mezaam-owned client later with no client-side changes.

## Architecture

```
┌──────────────┐   1. authorize  ┌──────────────────────┐
│ Mezaam app   │────────────────►│ Mezaam gateway       │
│ (Android/    │                 │ api.brainpad.me      │
│  Windows)    │◄────────────────│ /v1/oauth/google/*   │
└──────────────┘   2. auth URL   └──────────┬───────────┘
        │                                   │
        │ 3. opens system browser           │
        ▼                                   │
┌──────────────┐                            │
│ accounts.    │                            │
│ google.com   │◄───── sees Venmail's      │
└──────┬───────┘       client_id + logo     │
       │                                    │
       │ 4. redirects with code             │
       ▼                                    │
┌──────────────────────────────────────────┐│
│ api.brainpad.me/v1/oauth/google/callback │◄── 5. code
└──────────────────────┬───────────────────┘
                       │ 6. exchange (uses Venmail's
                       │    client_secret)
                       ▼
              ┌──────────────────┐
              │ oauth2.googleapis│
              │ /token           │
              └──────┬───────────┘
                     │ 7. access_token + refresh_token
                     ▼
        (tokens returned to Mezaam app via deep link)
```

**User sees Venmail's name on the Google consent screen.** That's the
tradeoff of the relay. Copy in the app explains this before the OAuth
window opens.

## One-time setup (do this once per environment)

### 1. Add the Mezaam redirect URI to Venmail's Google project

Google Cloud Console → Venmail's project → APIs & Services →
Credentials → click the OAuth 2.0 Web Client ID that matches
`GOOGLE_CLIENT_ID` in `/var/www/mailer_web/.env` on
`158.220.87.109` → **Authorized redirect URIs** → **Add**:

```
https://api.brainpad.me/v1/oauth/google/callback
```

Save. Changes propagate in ~5 min. Without this, the Mezaam exchange
call returns `redirect_uri_mismatch`.

### 2. Create DNS records

In Cloudflare for `brainpad.me`:

```
api.brainpad.me   A (DNS-only)    158.220.87.109
meza.brainpad.me  A (DNS-only)    158.220.87.109
```

Set both to "DNS only" (gray cloud) during first cert issuance — Let's
Encrypt's HTTP-01 challenge must hit the origin directly. You can flip
them to "proxied" (orange cloud) after the cert is live.

### 3. Deploy the gateway binary

See [DEPLOY.md](../../deploy/brainpad/DEPLOY.md) for disk + layout
prereqs. From Windows/WSL:

```bash
# From the repo root
(cd core && wsl -e bash -c "\
    export PATH=~/.cargo/bin:\$PATH && \
    cargo build --release --bin mezaam-gateway \
        --target x86_64-unknown-linux-gnu")

# scp up
scp -i "C:/Users/Son/Pictures/Wedding/venserve.pem" -P 1145 \
    core/target/x86_64-unknown-linux-gnu/release/mezaam-gateway \
    venservant@158.220.87.109:/tmp/mezaam-gateway

# On the server
ssh -i ... -p 1145 venservant@158.220.87.109 <<'EOF'
sudo install -d -m 0755 -o venservant -g venservant /opt/mezaam
sudo install -m 0755 -o venservant -g venservant \
    /tmp/mezaam-gateway /opt/mezaam/mezaam-gateway
rm /tmp/mezaam-gateway

# Install systemd unit
sudo cp /tmp/mezaam-gateway.service /etc/systemd/system/
sudo cp /tmp/mezaam-gateway.env.example /etc/default/mezaam-gateway
# → EDIT /etc/default/mezaam-gateway NOW: fill in the Venmail creds
sudo nano /etc/default/mezaam-gateway

sudo systemctl daemon-reload
sudo systemctl enable --now mezaam-gateway
sudo systemctl status mezaam-gateway
EOF
```

### 4. Extend the nginx vhost to proxy gateway routes

Edit `/etc/nginx/conf.d/mezaam.conf` and uncomment (or add) the
`location /v1/` + `location /healthz` blocks pointing at
`127.0.0.1:9020`. `nginx -t && systemctl reload nginx`.

Or: if `api.brainpad.me` is a separate vhost from `meza.brainpad.me`,
use the [api-only config](../../deploy/brainpad/api-brainpad.conf).

### 5. Smoke test

```bash
curl -sI https://api.brainpad.me/healthz
# → 200 OK

# Start an authorize flow (replace the code_challenge)
curl -s https://api.brainpad.me/v1/oauth/google/authorize \
    -H 'content-type: application/json' \
    -d '{"code_challenge":"abc123"}' | jq
# → {"authorization_url":"https://accounts.google.com/o/oauth2/v2/auth?...client_id=...venmail..."}
```

Open that URL in a browser. Google's consent screen should load and
show **Venmail's** app name and logo — not a "this app isn't verified"
warning.

## What the Flutter client does

`app/lib/mail/oauth_google_client.dart` already handles the full PKCE
dance:

1. Generates a verifier + S256 challenge.
2. Posts `code_challenge` to `/v1/oauth/google/authorize`.
3. Opens the returned URL in a system browser
   (`flutter_web_auth_2` or platform-specific web-auth session).
4. Catches the redirect back at `mezaam://oauth-callback` (deep link
   configured in AndroidManifest.xml + Info.plist).
5. Extracts `code` from the redirect URL.
6. Posts `code + verifier` to `/v1/oauth/google/exchange`.
7. Persists the returned `access_token` + `refresh_token` in the
   device secure storage.

None of this needs rework for the Venmail-relay variant — the gateway
is doing the relay.

## Rotation / exit

When Mezaam gets its own verified Google client:

1. Add the new `client_id` + `client_secret` to
   `/etc/default/mezaam-gateway`.
2. Add `https://api.brainpad.me/v1/oauth/google/callback` to the NEW
   Google project's redirect URIs.
3. `systemctl restart mezaam-gateway`.

No client-side changes. Users continue using their current refresh
tokens (those are user-bound, not client-bound — they stay valid).
Actually wait — refresh tokens ARE client-bound. Users will need to
re-authorize. Plan a migration push notification.

## Security notes

- Venmail's `client_secret` ends up in an env file on the gateway host.
  Treat that host as a "Venmail secret zone" — anyone with root on it
  can read Venmail's OAuth creds. The host already holds all of
  Venmail's secrets in `/var/www/mailer_web/.env`; this doesn't change
  the blast radius.
- The gateway env file is `0640` root:venservant and gitignored.
- Refresh tokens live in the Flutter client's secure storage
  (Android Keystore, Windows DPAPI). They never transit the gateway
  except during the initial exchange and subsequent refresh calls.
