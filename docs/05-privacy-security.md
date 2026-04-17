# 05 — Privacy, Security, Recovery

## Threat model (v1)

- Device loss / theft → must not yield plaintext memories.
- Backend compromise → must not yield plaintext memories of all users.
- Malicious acquaintance with social knowledge → must not pass account recovery.
- Curious Mezaam employee → must not be able to read user memories at rest.
- Subpoena → we should be able to honor lawful requests without handing over plaintext we don't have.

## E2EE model

- Master key generated on device, stored in Secure Enclave (iOS) / Android Keystore.
- All `memory`, `thread`, `outreach` content encrypted with per-user keys (XChaCha20-Poly1305 via `age` or `libsodium`).
- Server stores ciphertext + minimum metadata for graph traversal (person ids, timestamps, embedding vectors of redacted text).
- Decryption happens in a short-TTL session enclave for the duration of a turn; keys never persisted server-side.
- Embeddings are computed on-device over **redacted** text (PII stripped) before leaving the device.

## Recovery — memory quizzes (no seed phrases)

**Flow on new device:**

1. Phone OTP verifies control of the registered number.
2. Device attestation (Play Integrity / DeviceCheck) to reject emulators.
3. **Memory quiz** — 5–7 questions drawn from the user's own high-confidence memory graph:
   - "Which friend did you mention meeting in Lisbon in 2024?"
   - "What did you name the photo album from your mother's 60th?"
   - Mix of multiple-choice (with decoys drawn from the user's network) and open voice answers (STT + fuzzy match).
4. Adaptive difficulty — wrong answers add questions, not retries on the same question.
5. Rate-limited: 3 attempts per 24h per device; lockout + email alert to the user on failure.
6. On success, server releases its **Shamir shard**; device shard + server shard reconstruct the master key.
7. Social recovery fallback: user designates 2-of-3 trusted contacts at onboarding; their attestation (in-app) releases an alternate shard.

**Question generation rules:**
- Only memories above a confidence threshold (multiple corroborating sources or user-confirmed).
- Decoys drawn from the user's own contact graph so that surface-level knowledge of the user doesn't help an attacker.
- Questions rotate; no question reused within 90 days.
- No questions about sensitive topics (health, finance, relationships by default — opt-in only).

## Consent model

- Per-`person` × per-`channel` × per-data-type.
- First contact with a person requires explicit user confirmation.
- Persons who join Mezaam get a one-time disclosure of what memories about them exist and can request redaction.
- "Forget" is first-class — see [`04-psychology.md`](04-psychology.md).

## Integrations compliance

- **WhatsApp:** Business Cloud API only. Pre-approved templates. No personal chat scraping. Chat history ingest only via user-initiated export import (.zip/.txt).
- **Gmail:** Restricted OAuth scopes (`gmail.readonly` filtered by user-chosen labels). No model training on content. Full revoke flow.
- **No MTProto, no scraping, no unofficial APIs.** CI forbids related dependencies.

## GDPR / CCPA

- Full data export in machine-readable format.
- Full hard delete (memories, embeddings, cache rows, backups tombstoned).
- Data residency planning for EU users (Fly.io regions or EU-based Postgres) in M6.

## Secrets

- No secrets in code, ever (gitleaks in CI).
- Per-env secret managers (Fly.io secrets early, Vault later).
- LLM provider keys rotate quarterly.

## Incident response

- `docs/runbooks/` to be populated before beta (M6).
- Breach notification within 72h per GDPR.
