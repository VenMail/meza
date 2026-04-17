# tools/

Dev tooling & fitness harnesses.

- `budgets.toml` — CI-enforced cost, latency, cache hit-rate, and quota budgets. Changing requires an ADR.
- `provider-pricing.toml` — reference unit costs for LLM/STT/TTS. Used by cost harness. Changing requires an ADR.
- `latency-harness/` — replays recorded turns, asserts p95 per path. (stub — implement in M1)
- `cost-harness/` — simulates a synthetic user-day, asserts $/DAU. (stub — implement in M1)
- `cache-harness/` — replays 1,000-turn trace, asserts layer-hit-rate floor. (stub — implement in M2)
- `arch-check/` — architectural fitness (ripgrep-based). Stub; the CI job in `.github/workflows/budgets.yml` runs inline checks today.

Harnesses are Rust binaries under their own `Cargo.toml`, invoked by CI. See `.github/workflows/budgets.yml`.
