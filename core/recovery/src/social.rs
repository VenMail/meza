//! Social recovery — 2-of-3 trusted contacts.
//!
//! User designates up to 3 trusted contacts at onboarding. On a new
//! device, the user requests a recovery; the trusted contacts receive
//! an out-of-band attestation prompt ("Yes, this is really me"). When
//! 2 of the 3 have attested within the window, an alternate shard is
//! released.
//!
//! Per ADR 0006 + `docs/05-privacy-security.md`:
//!
//!   * Trusted contact records hold only the contact's opaque id +
//!     channel. No names. (The client shows names locally using the
//!     user's own address book.)
//!   * Attestations expire after 7 days of inactivity.
//!   * If fewer than 2 contacts are set, social recovery is unavailable
//!     — the quiz path is the only recovery and this is surfaced in
//!     onboarding.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use mezaam_proto::UserId;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const ATTESTATION_WINDOW_SECS: i64 = 7 * 24 * 60 * 60;
pub const THRESHOLD_ATTESTATIONS: usize = 2;

/// Opaque trustee handle. The actual identity (phone hash, email hash)
/// is opaque to this crate — the caller establishes identity through
/// the platform's out-of-band channel (SMS / push) before invoking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrusteeId(pub Uuid);

impl TrusteeId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for TrusteeId {
    fn default() -> Self {
        Self::new()
    }
}

/// A trusted contact registration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trustee {
    pub id: TrusteeId,
    pub user: UserId,
    /// Coarse channel tag the out-of-band transport uses: `sms`,
    /// `whatsapp`, `email`. No addresses stored.
    pub channel: String,
    /// Unix seconds of designation.
    pub designated_at_unix: i64,
}

/// In-progress attestation flow. Keyed on a recovery request id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryAttestation {
    /// Unique id for this recovery request.
    pub id: Uuid,
    pub user: UserId,
    /// When the user requested recovery, unix seconds.
    pub opened_at_unix: i64,
    /// Trustees that have attested so far.
    pub attesters: Vec<TrusteeId>,
}

impl RecoveryAttestation {
    #[must_use]
    pub fn is_expired(&self, now_unix: i64) -> bool {
        now_unix - self.opened_at_unix >= ATTESTATION_WINDOW_SECS
    }

    #[must_use]
    pub fn threshold_reached(&self) -> bool {
        self.attesters.len() >= THRESHOLD_ATTESTATIONS
    }
}

#[derive(Debug, Error)]
pub enum SocialRecoveryError {
    #[error("social recovery: user has too few trustees ({0}/{})", THRESHOLD_ATTESTATIONS + 1)]
    TooFewTrustees(usize),
    #[error("social recovery: attestation expired")]
    Expired,
    #[error("social recovery: trustee {0:?} is not designated for this user")]
    NotATrustee(TrusteeId),
    #[error("social recovery: trustee {0:?} already attested")]
    AlreadyAttested(TrusteeId),
    #[error("social recovery: attestation not found")]
    NotFound,
}

/// Trustee persistence.
#[async_trait]
pub trait TrusteeStore: Send + Sync {
    async fn designate(&self, trustee: Trustee);
    async fn list(&self, user: UserId) -> Vec<Trustee>;
    async fn revoke(&self, user: UserId, id: TrusteeId);
}

/// In-memory trustee store. Production swaps to Postgres.
#[derive(Default, Clone)]
pub struct InMemoryTrustees {
    inner: Arc<RwLock<HashMap<UserId, Vec<Trustee>>>>,
}

impl InMemoryTrustees {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl TrusteeStore for InMemoryTrustees {
    async fn designate(&self, trustee: Trustee) {
        let mut g = self.inner.write();
        let v = g.entry(trustee.user).or_default();
        // Idempotent on trustee id.
        if !v.iter().any(|t| t.id == trustee.id) {
            v.push(trustee);
        }
    }
    async fn list(&self, user: UserId) -> Vec<Trustee> {
        self.inner.read().get(&user).cloned().unwrap_or_default()
    }
    async fn revoke(&self, user: UserId, id: TrusteeId) {
        if let Some(v) = self.inner.write().get_mut(&user) {
            v.retain(|t| t.id != id);
        }
    }
}

/// The social-recovery flow. Stateless over a per-process attestation
/// map. Clone-cheap.
#[derive(Clone)]
pub struct SocialRecoveryFlow {
    trustees: Arc<dyn TrusteeStore>,
    attestations: Arc<RwLock<HashMap<Uuid, RecoveryAttestation>>>,
}

impl SocialRecoveryFlow {
    #[must_use]
    pub fn new(trustees: Arc<dyn TrusteeStore>) -> Self {
        Self {
            trustees,
            attestations: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Open a new recovery attestation. Fails closed if the user has
    /// fewer than the minimum number of trustees.
    pub async fn open(
        &self,
        user: UserId,
        now_unix: i64,
    ) -> Result<RecoveryAttestation, SocialRecoveryError> {
        let n = self.trustees.list(user).await.len();
        if n < THRESHOLD_ATTESTATIONS + 1 {
            return Err(SocialRecoveryError::TooFewTrustees(n));
        }
        let id = Uuid::new_v4();
        let att = RecoveryAttestation {
            id,
            user,
            opened_at_unix: now_unix,
            attesters: Vec::new(),
        };
        self.attestations.write().insert(id, att.clone());
        Ok(att)
    }

    /// Record a trustee attestation. Returns the current state
    /// (including whether the threshold has been reached).
    pub async fn attest(
        &self,
        attestation_id: Uuid,
        trustee: TrusteeId,
        now_unix: i64,
    ) -> Result<RecoveryAttestation, SocialRecoveryError> {
        // Snapshot state we need BEFORE acquiring the write lock, to
        // stay Send-friendly across awaits.
        let (user, still_valid) = {
            let g = self.attestations.read();
            let a = g
                .get(&attestation_id)
                .ok_or(SocialRecoveryError::NotFound)?;
            (a.user, !a.is_expired(now_unix))
        };
        if !still_valid {
            return Err(SocialRecoveryError::Expired);
        }
        // Validate trustee is designated.
        let ok = self
            .trustees
            .list(user)
            .await
            .iter()
            .any(|t| t.id == trustee);
        if !ok {
            return Err(SocialRecoveryError::NotATrustee(trustee));
        }

        let mut g = self.attestations.write();
        let a = g
            .get_mut(&attestation_id)
            .ok_or(SocialRecoveryError::NotFound)?;
        if a.attesters.contains(&trustee) {
            return Err(SocialRecoveryError::AlreadyAttested(trustee));
        }
        a.attesters.push(trustee);
        Ok(a.clone())
    }

    /// Snapshot the attestation state for a given id. Useful for tests
    /// and for the gateway polling endpoint.
    pub fn peek(&self, attestation_id: Uuid) -> Option<RecoveryAttestation> {
        self.attestations.read().get(&attestation_id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup_user_with_n(n: usize) -> (SocialRecoveryFlow, UserId, Vec<TrusteeId>) {
        let store = Arc::new(InMemoryTrustees::new());
        let user = UserId::new();
        let mut ids = Vec::new();
        for _ in 0..n {
            let t = Trustee {
                id: TrusteeId::new(),
                user,
                channel: "sms".into(),
                designated_at_unix: 0,
            };
            ids.push(t.id);
            store.designate(t).await;
        }
        (SocialRecoveryFlow::new(store), user, ids)
    }

    #[tokio::test]
    async fn open_fails_below_three_trustees() {
        let (flow, user, _) = setup_user_with_n(2).await;
        let err = flow.open(user, 100).await.unwrap_err();
        assert!(matches!(err, SocialRecoveryError::TooFewTrustees(2)));
    }

    #[tokio::test]
    async fn two_of_three_reaches_threshold() {
        let (flow, user, ts) = setup_user_with_n(3).await;
        let att = flow.open(user, 100).await.unwrap();
        let after1 = flow.attest(att.id, ts[0], 200).await.unwrap();
        assert!(!after1.threshold_reached());
        let after2 = flow.attest(att.id, ts[1], 300).await.unwrap();
        assert!(after2.threshold_reached());
    }

    #[tokio::test]
    async fn double_attest_from_same_trustee_rejected() {
        let (flow, user, ts) = setup_user_with_n(3).await;
        let att = flow.open(user, 100).await.unwrap();
        flow.attest(att.id, ts[0], 200).await.unwrap();
        let err = flow.attest(att.id, ts[0], 300).await.unwrap_err();
        assert!(matches!(err, SocialRecoveryError::AlreadyAttested(_)));
    }

    #[tokio::test]
    async fn outside_trustee_rejected() {
        let (flow, user, _) = setup_user_with_n(3).await;
        let att = flow.open(user, 100).await.unwrap();
        let stranger = TrusteeId::new();
        let err = flow.attest(att.id, stranger, 200).await.unwrap_err();
        assert!(matches!(err, SocialRecoveryError::NotATrustee(_)));
    }

    #[tokio::test]
    async fn expired_attestation_rejects_further_attestations() {
        let (flow, user, ts) = setup_user_with_n(3).await;
        let att = flow.open(user, 0).await.unwrap();
        let past_window = ATTESTATION_WINDOW_SECS + 1;
        let err = flow.attest(att.id, ts[0], past_window).await.unwrap_err();
        assert!(matches!(err, SocialRecoveryError::Expired));
    }

    #[tokio::test]
    async fn unknown_attestation_id_rejected() {
        let (flow, _, _) = setup_user_with_n(3).await;
        let fake = Uuid::new_v4();
        let err = flow.attest(fake, TrusteeId::new(), 10).await.unwrap_err();
        assert!(matches!(err, SocialRecoveryError::NotFound));
    }
}
