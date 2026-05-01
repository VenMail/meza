# Deploying Mezaam to brainpad.me

This runbook is the exact sequence to deploy the Mezaam landing page
and downloads to the production server at `158.220.87.109`. It is
idempotent — running it a second time after fixing a step just
reapplies.

## 0 · Assumptions baked into this runbook

| Assumption | Source |
|---|---|
| Server is multi-tenant; we're **additive only** | Server survey 2026-04-20 |
| nginx 1.20 is the shared reverse proxy; drop vhosts in `/etc/nginx/conf.d/` | Survey §2 |
| certbot 2.11 issues per-host Let's Encrypt certs | Survey §4 |
| `venservant` has passwordless sudo | Survey §"Other findings" |
| Disk was at 100% on 2026-04-20 — confirm headroom before copying | Survey §1 |
| Mezaam-gateway **not** deploying this pass (Android/Windows apps ship first; gateway uses in-memory stubs on-device) | User direction 2026-04-20 |

## 1 · DNS — user must do this first

Point `meza.brainpad.me` at the server via an `A` record:

```
meza.brainpad.me   A   158.220.87.109
```

Without this, certbot can't issue the cert and the vhost won't serve.
Wait for propagation (check with `dig +short meza.brainpad.me` — it
should return `158.220.87.109`).

## 2 · Verify disk headroom

```bash
ssh -i "C:/Users/Son/Pictures/Wedding/venserve.pem" -p 1145 venservant@158.220.87.109 \
    "df -h / && du -sh /var/lib/docker 2>/dev/null"
```

If free space is under 2 GB, reclaim before proceeding:

```bash
# safest — just prune stopped containers + dangling images
sudo docker system prune -f

# more aggressive — reclaim unused build caches
sudo docker builder prune -af
```

The Mezaam landing + downloads bundle is ~65 MB (APK 51 MB, zip 9 MB,
HTML+CSS+SVG under 200 KB). Budget **500 MB headroom** before copying.

## 3 · Push the bundle

From the repo root on Windows:

```powershell
# Sync everything the landing page needs into a single staging dir
$staging = "$env:TEMP\mezaam-site"
if (Test-Path $staging) { Remove-Item -Recurse -Force $staging }
Copy-Item -Recurse site $staging

# scp the staging tree up
$key = "C:\Users\Son\Pictures\Wedding\venserve.pem"
scp -i $key -P 1145 -r "$staging\*" venservant@158.220.87.109:/tmp/mezaam-site/
```

On the server:

```bash
ssh -i "$key" -p 1145 venservant@158.220.87.109

sudo mkdir -p /var/www/mezaam
sudo rsync -a --delete /tmp/mezaam-site/ /var/www/mezaam/
sudo chown -R nginx:nginx /var/www/mezaam
sudo chmod -R 755 /var/www/mezaam
rm -rf /tmp/mezaam-site
```

## 4 · Install the nginx vhost

```bash
# Copy the vhost from your repo to /tmp first (via scp), then:
sudo cp /tmp/mezaam.conf /etc/nginx/conf.d/mezaam.conf
sudo nginx -t         # syntax check — MUST pass before reload
sudo systemctl reload nginx
```

## 5 · Issue the TLS cert

```bash
sudo certbot --nginx -d meza.brainpad.me \
    --redirect \
    --agree-tos \
    --no-eff-email \
    --email hello@brainpad.me
```

certbot edits the vhost in place to wire the cert. It reloads nginx
itself; no extra step required. Verify:

```bash
curl -sI https://meza.brainpad.me | head -5
```

Expect `HTTP/2 200` and a working cert.

## 6 · Smoke test

```bash
# Landing page
curl -s https://meza.brainpad.me/ | head -c 200

# Favicon
curl -sI https://meza.brainpad.me/assets/favicon.svg

# APK download headers
curl -sI https://meza.brainpad.me/download/mezaam-android.apk
# → should be Content-Disposition: attachment

# Windows bundle
curl -sI https://meza.brainpad.me/download/mezaam-windows.zip
```

All should return 200 with correct content types.

## 7 · Rollback

Everything we touched:

- `/var/www/mezaam/` (newly created)
- `/etc/nginx/conf.d/mezaam.conf` (newly created)
- `/etc/letsencrypt/live/meza.brainpad.me/` (newly created by certbot)

To remove completely:

```bash
sudo rm -rf /var/www/mezaam
sudo rm /etc/nginx/conf.d/mezaam.conf
sudo certbot delete --cert-name meza.brainpad.me
sudo systemctl reload nginx
```

No other vhost depends on these; rollback is clean.

## 8 · Deferred — gateway deploy

The Rust gateway (`mezaam-gateway`) is **not** part of this deploy.
The Android + Windows clients run against the gateway's in-memory
stubs bundled with the app itself for the preview release; they don't
need the server-side gateway until the live LLM pipeline ships.

When we are ready:

1. Cross-compile on WSL (`cargo build --release --target x86_64-unknown-linux-gnu`)
2. scp the binary to `/opt/mezaam/mezaam-gateway`
3. Install `deploy/brainpad/mezaam-gateway.service` as a systemd unit
4. Extend `/etc/nginx/conf.d/mezaam.conf` to proxy `/v1/` and `/healthz`
   to `127.0.0.1:9020` (the vhost in this repo already has this block
   commented in).
