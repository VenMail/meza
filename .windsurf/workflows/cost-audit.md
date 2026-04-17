---
description: Run the cost harness and compare $/DAU against docs/06-cost-budgets.md
---

1. Read `docs/06-cost-budgets.md` for current $/DAU target.
// turbo
2. Run the cost harness: `cargo run -p cost-harness --release` (from `tools/`).
3. Parse the output for `projected_usd_per_dau` and layer-hit distribution.
4. Compare against the budget; highlight any path whose cost exceeds its budget.
5. If failing, propose specific mitigations (more caching, template shifts, quota tightening) — do not silently change budgets.
6. Output: a short table of path, current cost, target cost, delta.
