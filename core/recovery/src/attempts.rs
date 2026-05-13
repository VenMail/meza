//! Rate limiting + lockout ledger for recovery attempts.
//!
//! Per ADR 0006 + `docs/05-privacy-security.md`:
//!
//!   * **3 attempts per 24h per device.** After the third failure within
//!     the window, the device is locked out for 24h.
//!   * **Lockout triggers an out-of-band alert** to the user's registered
//!     channel (email or phone). The alert is fired by the caller; this
//!     module just tracks state.
//!   * **Quiz passes reset the counter.** A successful recovery clears
//!     any outstanding locks for that device.
//!   * **Per-device, not per-user.** A stolen-device attacker can't burn
//!     through a user's whole attempt budget across devices.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use mezaam_proto::UserId;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Default window — 24 hours in seconds.
pub const ATTEMPT_WINDOW_SECS: i64 = 24 * 60 * 60;

/// Default attempts cap per window.
pub const MAX_ATTEMPTS_PER_WINDOW: u32 = 3;

/// Opaque device identifier. Minted on-device during attestation, signed
/// by the platform integrity provider. The server treats it as an opaque
/// string — the signature was verified before the attempt was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceId(pub Uuid);

impl DeviceId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for DeviceId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptOutcome {
    Pass,
    Fail,
}

/// Why the ledger says "no more attempts". Surfaced so the UI can show
/// a useful message — but never so the caller learns anything about
/// *which* factor failed (that would leak attacker-useful signal).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockoutReason {
    /// Attempt cap reached in the current window.
    WindowCap,
    /// An explicit cooling lock is active (e.g. admin-set).
    ManualLock,
}

/// The rate-limit decision returned by [`AttemptLedger::check`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitDecision {
    /// Caller may attempt.
    Allowed { remaining: u32 },
    /// Caller is locked out; `until_unix` gives when the lock ends.
    Locked {
        reason: LockoutReason,
        until_unix: i64,
    },
}

#[derive(Debug, Error)]
pub enum AttemptsError {
    #[error("attempts ledger: {0}")]
    Other(String),
}

#[async_trait]
pub trait AttemptLedger: Send + Sync {
    /// Check whether `device` may attempt right now. Does NOT record
    /// anything — callers record separately after the full factor check.
    async fn check(
        &self,
        user: UserId,
        device: DeviceId,
        now_unix: i64,
    ) -> Result<RateLimitDecision, AttemptsError>;

    /// Record an outcome. Pass resets the window counter; fail
    /// increments and may trip a lockout.
    async fn record(
        &self,
        user: UserId,
        device: DeviceId,
        outcome: AttemptOutcome,
        now_unix: i64,
    ) -> Result<(), AttemptsError>;
}

/// In-memory reference ledger. Production swaps to Postgres behind the
/// trait. Feature-complete for tests.
#[derive(Default, Clone)]
pub struct InMemoryAttemptLedger {
    state: Arc<RwLock<State>>,
    max_per_window: u32,
    window_secs: i64,
}

#[derive(Default)]
struct State {
    // (user, device) → list of unix-second attempt timestamps (fail only).
    // Pass clears the list.
    fails: HashMap<(UserId, DeviceId), Vec<i64>>,
    manual_locks: HashMap<(UserId, DeviceId), i64>, // until_unix
}

impl InMemoryAttemptLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::with(MAX_ATTEMPTS_PER_WINDOW, ATTEMPT_WINDOW_SECS)
    }

    #[must_use]
    pub fn with(max_per_window: u32, window_secs: i64) -> Self {
        Self {
            state: Arc::new(RwLock::new(State::default())),
            max_per_window,
            window_secs,
        }
    }

    /// Administratively lock a device until `until_unix`. Useful for
    /// manual incident response — stolen-device reports.
    pub fn manual_lock(&self, user: UserId, device: DeviceId, until_unix: i64) {
        self.state
            .write()
            .manual_locks
            .insert((user, device), until_unix);
    }

    /// Drop the manual lock.
    pub fn clear_manual_lock(&self, user: UserId, device: DeviceId) {
        self.state.write().manual_locks.remove(&(user, device));
    }
}

#[async_trait]
impl AttemptLedger for InMemoryAttemptLedger {
    async fn check(
        &self,
        user: UserId,
        device: DeviceId,
        now_unix: i64,
    ) -> Result<RateLimitDecision, AttemptsError> {
        {
            let s = self.state.read();
            if let Some(until) = s.manual_locks.get(&(user, device)) {
                if *until > now_unix {
                    return Ok(RateLimitDecision::Locked {
                        reason: LockoutReason::ManualLock,
                        until_unix: *until,
                    });
                }
            }
            let fails_in_window = s
                .fails
                .get(&(user, device))
                .map(|v| {
                    v.iter()
                        .filter(|t| now_unix - **t < self.window_secs)
                        .count() as u32
                })
                .unwrap_or(0);
            if fails_in_window >= self.max_per_window {
                // Window lock: ends at (earliest fail in window) + window.
                let lock_end = s
                    .fails
                    .get(&(user, device))
                    .and_then(|v| {
                        v.iter()
                            .filter(|t| now_unix - **t < self.window_secs)
                            .min()
                            .copied()
                    })
                    .map(|t| t + self.window_secs)
                    .unwrap_or(now_unix + self.window_secs);
                return Ok(RateLimitDecision::Locked {
                    reason: LockoutReason::WindowCap,
                    until_unix: lock_end,
                });
            }
            return Ok(RateLimitDecision::Allowed {
                remaining: self.max_per_window - fails_in_window,
            });
        }
    }

    async fn record(
        &self,
        user: UserId,
        device: DeviceId,
        outcome: AttemptOutcome,
        now_unix: i64,
    ) -> Result<(), AttemptsError> {
        let mut s = self.state.write();
        match outcome {
            AttemptOutcome::Pass => {
                s.fails.remove(&(user, device));
                s.manual_locks.remove(&(user, device));
            }
            AttemptOutcome::Fail => {
                let v = s.fails.entry((user, device)).or_default();
                // Prune outside-window entries while we're here.
                v.retain(|t| now_unix - *t < self.window_secs);
                v.push(now_unix);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn allows_first_attempt() {
        let l = InMemoryAttemptLedger::new();
        let u = UserId::new();
        let d = DeviceId::new();
        let out = l.check(u, d, 1_000).await.unwrap();
        assert_eq!(out, RateLimitDecision::Allowed { remaining: 3 });
    }

    #[tokio::test]
    async fn locks_after_three_fails() {
        let l = InMemoryAttemptLedger::new();
        let u = UserId::new();
        let d = DeviceId::new();
        for i in 0..3 {
            l.record(u, d, AttemptOutcome::Fail, 100 + i).await.unwrap();
        }
        let out = l.check(u, d, 103).await.unwrap();
        match out {
            RateLimitDecision::Locked { reason, until_unix } => {
                assert_eq!(reason, LockoutReason::WindowCap);
                assert!(until_unix > 103);
            }
            _ => panic!("should be locked"),
        }
    }

    #[tokio::test]
    async fn pass_resets_fail_counter() {
        let l = InMemoryAttemptLedger::new();
        let u = UserId::new();
        let d = DeviceId::new();
        for i in 0..2 {
            l.record(u, d, AttemptOutcome::Fail, 100 + i).await.unwrap();
        }
        l.record(u, d, AttemptOutcome::Pass, 200).await.unwrap();
        let out = l.check(u, d, 201).await.unwrap();
        assert_eq!(out, RateLimitDecision::Allowed { remaining: 3 });
    }

    #[tokio::test]
    async fn window_expires_and_attempts_restore() {
        let l = InMemoryAttemptLedger::with(3, 100);
        let u = UserId::new();
        let d = DeviceId::new();
        for i in 0..3 {
            l.record(u, d, AttemptOutcome::Fail, 100 + i).await.unwrap();
        }
        // Just past the window — window cap should be lifted.
        let out = l.check(u, d, 102 + 100).await.unwrap();
        assert!(matches!(out, RateLimitDecision::Allowed { .. }));
    }

    #[tokio::test]
    async fn manual_lock_overrides_window_allow() {
        let l = InMemoryAttemptLedger::new();
        let u = UserId::new();
        let d = DeviceId::new();
        l.manual_lock(u, d, 999_999);
        let out = l.check(u, d, 100).await.unwrap();
        match out {
            RateLimitDecision::Locked { reason, .. } => {
                assert_eq!(reason, LockoutReason::ManualLock);
            }
            _ => panic!("should be manually locked"),
        }
    }

    #[tokio::test]
    async fn manual_lock_is_clearable() {
        let l = InMemoryAttemptLedger::new();
        let u = UserId::new();
        let d = DeviceId::new();
        l.manual_lock(u, d, 999_999);
        l.clear_manual_lock(u, d);
        let out = l.check(u, d, 100).await.unwrap();
        assert!(matches!(out, RateLimitDecision::Allowed { .. }));
    }

    #[tokio::test]
    async fn per_device_scoping_isolates_attackers() {
        let l = InMemoryAttemptLedger::new();
        let u = UserId::new();
        let attacker = DeviceId::new();
        let me = DeviceId::new();
        // Attacker burns their three.
        for i in 0..3 {
            l.record(u, attacker, AttemptOutcome::Fail, 100 + i)
                .await
                .unwrap();
        }
        // My device still has a full budget.
        let out = l.check(u, me, 110).await.unwrap();
        assert_eq!(out, RateLimitDecision::Allowed { remaining: 3 });
    }
}
