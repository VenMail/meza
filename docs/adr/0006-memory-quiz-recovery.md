# 0006 — Memory-quiz recovery (no seed phrases)

- **Status:** Accepted
- **Date:** 2026-04-17

## Context

Mezaam is E2EE; the master key lives in the device's Secure Enclave / Keystore. On device loss, we must let legitimate users recover without:

- Asking users to write down a 12-word seed phrase (bad UX for our audience).
- Holding the master key server-side (defeats E2EE).
- Relying on a single trusted contact (coercion/availability risk).

An attacker model to beat: a person who knows the user superficially (name, birthday, hometown) — social-knowledge-based recovery is not enough.

## Decision

Recovery flow on a new device combines four factors:

1. **Phone OTP** (proves control of the registered number).
2. **Device attestation** (Play Integrity / DeviceCheck; rejects emulators).
3. **Memory quiz** drawn from the user's own high-confidence memory graph, with **decoys sampled from the user's own contact graph** (so surface-level social knowledge does not help).
4. **Shamir shard combination**: device shard + server shard released on quiz pass reconstruct the master key.

**Social recovery fallback:** user designates 2-of-3 trusted contacts at onboarding; their in-app attestation releases an alternate shard.

Questions are rotated, rate-limited (3 per 24h), never reused within 90 days, and avoid sensitive topics unless opted in.

## Consequences

### Positive
- No seed phrases for users.
- Hard to pass for a superficial attacker because decoys come from the user's network.
- Server never holds a usable copy of the master key.

### Negative / trade-offs
- Requires enough memories to generate quality questions — new users have a cold-start period with social recovery only.
- Question quality depends on memory graph richness — needs tuning.
- Accessibility: users with memory impairments may struggle; social recovery is the primary path for them.

### Neutral
- Question generation runs on redacted/metadata-only prompts — no plaintext content leaves the device's session enclave.

## Alternatives considered

- **Seed phrase.** Rejected: UX incompatible with our audience.
- **Server-held key escrow.** Rejected: breaks E2EE.
- **Single-contact social recovery.** Rejected: single point of failure and coercion risk.
- **Biometric-only recovery.** Rejected: device loss means no biometric to compare against; useful only as unlock, not recovery.

## Links

- [`../05-privacy-security.md`](../05-privacy-security.md)
