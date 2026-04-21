// Package proactive is the hourly "think for the user" Go worker.
//
// Every hour it iterates all users with at least one connected email account
// and calls POST /v1/proactive/tick on the gateway for each account. The
// gateway runs the reasoning loop (MMM render → LLM → suggestion parse) and
// stores the results in Postgres. The mobile app then polls or receives a
// push notification.
//
// # Schedule
//
// The worker runs on a 60-minute cron. In dev it can be invoked manually
// via:
//
//	go run ./proactive --once --user_id=<uuid>
//
// # Cost model
//
// One LLM call per active account per hour. Budget: ~2 500 tokens/call.
// At Groq Llama-3.3 70B rates (~$0.59/1M tokens) ≈ $0.0015/account/hour.
// With 1 000 active users this is ~$1.50/hour = ~$36/day.
// The MEZAAM_PROACTIVE_MAX_ACCOUNTS env var caps the hourly batch to stay
// within the budget configured in docs/06-cost-budgets.md.
//
// # Gateway dependency
//
// This worker is intentionally thin — all reasoning lives in the Rust gateway.
// The worker only drives scheduling and iteration; it holds no LLM SDK or
// business logic.
package proactive
