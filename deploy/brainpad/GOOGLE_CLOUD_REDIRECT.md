# One-time: add the Mezaam redirect URI to Venmail's Google project

This is a **one-time manual step** the Venmail admin (or the person
with access to Venmail's Google Cloud project) has to take before
"Continue with Google" works end-to-end in Mezaam. The Flutter client
+ gateway + TLS are all wired; the last blocker is that Google
refuses the OAuth exchange until the redirect URI is registered.

## What to do

1. Open https://console.cloud.google.com/apis/credentials
2. Switch to the project that owns Venmail's OAuth client
   (the one whose `GOOGLE_CLIENT_ID` starts with
   `434168524307-e3d2vkjin713kc92s4nbr16gghi8i530`).
3. Find the OAuth 2.0 Client ID that matches and click it.
4. Under **Authorized redirect URIs**, click **+ Add URI** and paste:
   ```
   https://api.brainpad.me/v1/oauth/google/callback
   ```
5. Click **Save**. Propagation takes a few minutes.

## Why it's needed

Google validates the `redirect_uri` on every OAuth exchange against
the list of URIs registered for that client. Since Mezaam is using
Venmail's OAuth client (see
[`venmail-oauth-setup.md`](../../docs/runbooks/venmail-oauth-setup.md))
until we get our own verified one, our callback URI has to live on
that client's allowlist.

## Verifying

Once the URI is live in Google Cloud, you can smoke-test the whole
flow by opening:

```
https://api.brainpad.me/v1/oauth/google/authorize
```

with a POST body of `{"code_challenge":"test"}`. The response's
`authorization_url` will include `redirect_uri=https%3A%2F%2Fapi.brainpad.me%2F...`
— opening that URL in a browser should land on Google's consent page
WITHOUT a `redirect_uri_mismatch` error.

## Nothing else on the Google Cloud project needs to change

- Scopes: already correct (`https://mail.google.com/`, `userinfo.email`,
  `userinfo.profile`).
- Verification status: Mezaam rides on Venmail's existing verification.
- OAuth consent screen branding: users will see "Venmail" — that's
  the tradeoff of the relay.
