# 09 — Testing Strategy

## Test pyramid

- **Unit** (lots): Rust `cargo test`, Go `go test`, Flutter `flutter test`.
- **Integration** (some): Docker-compose stacks (Postgres + Redis) running Rust API against fakes for LLM/STT/TTS.
- **Fitness functions** (few, high-signal): latency, cost, cache-hit-rate, architectural constraints.
- **Field tests** (real): 20-user closed tests with interview prompts from [`04-psychology.md`](04-psychology.md).

## Fitness functions (CI gates)

### Latency harness (`tools/latency-harness`)
- Replays a fixed set of recorded voice turns (text prompts, no real audio) through the router.
- Mocks LLM/STT/TTS providers with pre-recorded latencies.
- Asserts p95 per path against [`06-cost-budgets.md`](06-cost-budgets.md).

### Cost harness (`tools/cost-harness`)
- Simulates a synthetic user-day (15 turns, mix of intents).
- Uses `tools/provider-pricing.toml` for unit cost.
- Asserts $/DAU < $0.03.

### Cache harness (`tools/cache-harness`)
- Fixed 1,000-turn replay trace with known expected layer distribution.
- Asserts layer-hit-rate ≥ milestone floor (see [`06-cost-budgets.md`](06-cost-budgets.md)).
- Golden-file diff on which turns hit which layer (detects routing regressions).

### Architectural fitness (`tools/arch-check`)
- Grep-based assertions:
  - `openai|anthropic|groq|cerebras|gemini|google-genai` imported **only** under `core/router/`.
  - `reqwest|hyper|http` used for outbound messaging **only** under `core/outreach/` (which goes through the consent gate).
  - Banned dependency strings from [`07-integrations.md`](07-integrations.md) absent.
  - Banned UI copy strings (streaks/guilt words from [`04-psychology.md`](04-psychology.md)) absent from `app/lib/**`.

## Unit-test discipline

- Every new public function in Rust/Go ships with at least one test.
- Flutter widget tests for every new screen/component.
- Tests do not mock the thing they are testing — if you need heavy mocks, refactor.
- **No test may be deleted or weakened** without explicit approval (see user rules).

## Integration tests

- Minimum coverage: auth flow, memory write/read round-trip, outreach consent gate, cache invalidation on `forget`.
- Realtime path tested via a synthetic WebRTC client in Rust.

## Privacy tests

- Assertion: no plaintext content ever appears in server logs (log scraper test).
- Assertion: `forget` command purges cache, embeddings, and tombstones memory.
- Assertion: deleted-user export is empty after full-delete.

## Field-test protocol (M5, M6)

- 20 users, 4 weeks each.
- Weekly 15-min interviews using prompts from [`04-psychology.md`](04-psychology.md).
- OTel traces reviewed per user; anomalies become test cases.
- Success = users describe Meza as "a friend" / "knows me" unprompted.

## What we do not test via automation (by design)

- Meza's "feel" — measured qualitatively through interviews.
- Voice identity preference — measured via A/B at onboarding.
- Emotional-framing quality of nudges — reviewed manually per template.
