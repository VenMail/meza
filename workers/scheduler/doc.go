// Package scheduler is the M4 emergent-nudge background companion.
//
// Scope (docs/12-milestones.md M4, docs/04-psychology.md, ADR 0013):
//   - Runs periodic maintenance the in-process Rust scheduler can't do:
//     rolling the per-user daily cap at midnight UTC, pruning stale
//     suppressions, and emitting OTel samples for cadence drift.
//   - Does NOT emit nudges directly. Nudges are emergent: they fire
//     only in response to real user activity, inside the gateway's
//     Rust EmergentScheduler. This worker just keeps its counters
//     honest.
//
// Non-goals (explicit — docs/04-psychology.md, docs/10-non-goals.md):
//   - No cron-driven push notifications. We don't wake the user; we
//     refresh counters so that when the user wakes the app, the
//     emergent scheduler's view is correct.
//   - No leaderboards, streaks, badges, XP. Ever.
//   - No metric-cited copy. If you find yourself writing "N days" in
//     this package, stop and re-read docs/04-psychology.md.
package scheduler
