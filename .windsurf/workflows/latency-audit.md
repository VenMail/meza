---
description: Run the latency harness and compare p50/p95 against docs/06-cost-budgets.md
---

1. Read `docs/06-cost-budgets.md` for latency budgets per path.
// turbo
2. Run the latency harness: `cargo run -p latency-harness --release` (from `tools/`).
3. Parse output for p50, p95 per path (L1–L4 cache, L5 fast LLM, L6 deep LLM, TTS duck).
4. Compare p95 against budget for each path.
5. Output a short table of path, p50, p95, budget, delta, status (PASS/FAIL).
6. If failing, propose specific fixes (prefetch, smaller prompt, faster provider) — do not relax the budget.
