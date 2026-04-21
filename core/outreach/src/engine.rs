//! Outreach engine.
//!
//! Composes draft creation, consent checks, first-contact handshake,
//! and dispatch through a [`MessageDeliverer`]. Stateful only in the
//! sense that it owns a draft-queue store; the delivery transport and
//! the consent store are injected.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use mezaam_memory::PersonId;
use mezaam_proto::{ConsentGrant, ConsentGrantId, UserId};
use parking_lot::RwLock;
use tracing::instrument;

use crate::deliverer::{DeliveryError, DeliveryOutcome, MessageDeliverer};
use crate::draft::{Draft, DraftId, DraftStatus, OutreachError};
use crate::templates::{render_handle, OutreachTemplate};

/// Source of consent grants. Decouples the engine from the consent
/// storage so tests can inject. Production uses the workers' consent
/// store; gateway uses an in-memory cache warmed from the DB.
#[async_trait]
pub trait ConsentSource: Send + Sync {
    async fn grant(&self, id: ConsentGrantId) -> Option<ConsentGrant>;
}

/// Source of "has the user ever successfully delivered to this person?"
/// information. Lets the engine decide whether a draft is first-contact.
#[async_trait]
pub trait ContactHistory: Send + Sync {
    async fn has_ever_sent(&self, user: UserId, person: PersonId) -> bool;
    async fn mark_sent(&self, user: UserId, person: PersonId);
}

/// In-memory contact history for the dev harness and tests.
#[derive(Default, Clone)]
pub struct InMemoryContactHistory {
    inner: Arc<RwLock<HashMap<(UserId, PersonId), bool>>>,
}

impl InMemoryContactHistory {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl ContactHistory for InMemoryContactHistory {
    async fn has_ever_sent(&self, user: UserId, person: PersonId) -> bool {
        self.inner.read().get(&(user, person)).copied().unwrap_or(false)
    }
    async fn mark_sent(&self, user: UserId, person: PersonId) {
        self.inner.write().insert((user, person), true);
    }
}

/// What the caller wants drafted. `body` is supplied pre-rendered by
/// the client (which alone knows the person's display handle). The
/// server-side engine does not render handles — it accepts the
/// already-rendered body and records it.
#[derive(Debug, Clone)]
pub struct DraftRequest {
    pub user: UserId,
    pub person: PersonId,
    pub consent_grant: ConsentGrantId,
    pub body: String,
    /// Must be `true` when the client has shown the first-contact
    /// handshake to the user and received acknowledgement. `false` is
    /// legal on re-contact; the engine checks `ContactHistory` to tell
    /// whether first-contact applies.
    pub acknowledge_first_contact: bool,
}

/// The engine. Cheap to clone; shared draft store lives behind an `Arc`.
#[derive(Clone)]
pub struct OutreachEngine {
    consent: Arc<dyn ConsentSource>,
    history: Arc<dyn ContactHistory>,
    deliverer: Arc<dyn MessageDeliverer>,
    drafts: Arc<RwLock<HashMap<DraftId, Draft>>>,
}

impl OutreachEngine {
    #[must_use]
    pub fn new(
        consent: Arc<dyn ConsentSource>,
        history: Arc<dyn ContactHistory>,
        deliverer: Arc<dyn MessageDeliverer>,
    ) -> Self {
        Self {
            consent,
            history,
            deliverer,
            drafts: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Create a draft. Fails closed if:
    ///
    ///   * the consent grant is missing or revoked,
    ///   * the body is empty,
    ///   * this is a first-contact and `acknowledge_first_contact` is false.
    ///
    /// The draft lands in `PendingReview`. No dispatch happens here.
    #[instrument(skip(self, req), fields(user = %req.user))]
    pub async fn draft(&self, req: &DraftRequest) -> Result<Draft, OutreachError> {
        if req.body.trim().is_empty() {
            return Err(OutreachError::EmptyBody);
        }
        let grant = self
            .consent
            .grant(req.consent_grant)
            .await
            .ok_or(OutreachError::GrantNotActive(req.consent_grant))?;
        if !grant.is_active() {
            return Err(OutreachError::GrantNotActive(req.consent_grant));
        }

        let first_contact = !self.history.has_ever_sent(req.user, req.person).await;
        if first_contact && !req.acknowledge_first_contact {
            return Err(OutreachError::FirstContactHandshakeRequired);
        }

        let now = now_unix();
        let draft = Draft {
            id: DraftId::new(),
            user: req.user,
            person: req.person,
            consent_grant: req.consent_grant,
            status: DraftStatus::PendingReview,
            body: req.body.clone(),
            first_contact,
            created_at_unix: now,
            finished_at_unix: None,
            error: None,
        };
        self.drafts.write().insert(draft.id, draft.clone());
        Ok(draft)
    }

    /// Draft a default-rendered message given a template + handle. This
    /// helper is used by the dev harness; production clients compose the
    /// body themselves using their local handle table.
    pub async fn draft_with_template(
        &self,
        user: UserId,
        person: PersonId,
        consent_grant: ConsentGrantId,
        template: OutreachTemplate,
        handle: &str,
        topic: Option<&str>,
        acknowledge_first_contact: bool,
    ) -> Result<Draft, OutreachError> {
        let body = render_handle(template, handle, topic);
        self.draft(&DraftRequest {
            user,
            person,
            consent_grant,
            body,
            acknowledge_first_contact,
        })
        .await
    }

    /// Fetch a draft by id.
    pub async fn get(&self, id: DraftId) -> Result<Draft, OutreachError> {
        self.drafts
            .read()
            .get(&id)
            .cloned()
            .ok_or(OutreachError::NotFound(id))
    }

    /// All drafts pending the user's review. Ordered by `created_at_unix`
    /// ascending.
    pub async fn pending(&self, user: UserId) -> Vec<Draft> {
        let mut out: Vec<Draft> = self
            .drafts
            .read()
            .values()
            .filter(|d| d.user == user && d.status == DraftStatus::PendingReview)
            .cloned()
            .collect();
        out.sort_by_key(|d| d.created_at_unix);
        out
    }

    /// User approves a draft. Transitions `PendingReview` → `Approved`.
    pub async fn approve(&self, id: DraftId) -> Result<Draft, OutreachError> {
        let mut g = self.drafts.write();
        let d = g.get_mut(&id).ok_or(OutreachError::NotFound(id))?;
        if !d.can_approve() {
            return Err(OutreachError::InvalidTransition {
                state: d.status,
                op: "approve",
            });
        }
        d.status = DraftStatus::Approved;
        Ok(d.clone())
    }

    /// User discards a draft. Terminal.
    pub async fn discard(&self, id: DraftId) -> Result<Draft, OutreachError> {
        let mut g = self.drafts.write();
        let d = g.get_mut(&id).ok_or(OutreachError::NotFound(id))?;
        if d.status.is_terminal() {
            return Err(OutreachError::InvalidTransition {
                state: d.status,
                op: "discard",
            });
        }
        d.status = DraftStatus::Discarded;
        d.finished_at_unix = Some(now_unix());
        Ok(d.clone())
    }

    /// Dispatch an approved draft. Idempotent on terminal states: calling
    /// on a `Sent` draft is a no-op that returns the current state. Re-
    /// dispatching a `Failed` draft is refused — the user must re-draft.
    ///
    /// Implementation note: we never hold the drafts lock across an `.await`.
    /// `parking_lot` guards are `!Send`, and holding one across an await
    /// makes the entire future `!Send`, which Axum's router rejects.
    /// Every `.await` here happens with all locks released.
    pub async fn dispatch(&self, id: DraftId) -> Result<Draft, OutreachError> {
        // Pull everything we need from the draft under a short-lived
        // lock, then release and do all async work outside it.
        let (user, person, body, grant_id) = {
            let g = self.drafts.read();
            let d = g.get(&id).ok_or(OutreachError::NotFound(id))?;
            if d.status == DraftStatus::Sent {
                return Ok(d.clone());
            }
            if !d.can_dispatch() {
                return Err(OutreachError::InvalidTransition {
                    state: d.status,
                    op: "dispatch",
                });
            }
            (d.user, d.person, d.body.clone(), d.consent_grant)
        };

        // Re-verify the grant at dispatch time (defense in depth against
        // revocation between draft and send). No locks held here.
        let grant = self
            .consent
            .grant(grant_id)
            .await
            .ok_or(OutreachError::GrantNotActive(grant_id))?;
        if !grant.is_active() {
            return Err(OutreachError::GrantNotActive(grant_id));
        }

        let send_result = self.deliverer.send(user, person, &body).await;
        let now = now_unix();

        // Compute the desired outcome (and any state mutation) WITHOUT
        // touching the lock. Then apply it under a short-lived lock.
        // This keeps the full dispatch future `Send`, which Axum requires.
        enum Outcome {
            Sent,
            FailedWith(String),
        }
        let (outcome, reply) = match send_result {
            Ok(res) if res.outcome == DeliveryOutcome::Delivered => (Outcome::Sent, Ok(())),
            Ok(other) => {
                let msg = format!("delivered but unexpected outcome: {:?}", other.outcome);
                (
                    Outcome::FailedWith(msg.clone()),
                    Err(OutreachError::Delivery(format!("{:?}", other.outcome))),
                )
            }
            Err(e) => {
                let msg = format!("{e}");
                let api_err = match &e {
                    DeliveryError::Transport(_) => OutreachError::Delivery(
                        "transport error — please re-draft".into(),
                    ),
                    _ => OutreachError::Delivery(msg.clone()),
                };
                (Outcome::FailedWith(msg), Err(api_err))
            }
        };

        // Short-lived write lock — no awaits inside.
        let draft_clone = {
            let mut g = self.drafts.write();
            let d = g.get_mut(&id).ok_or(OutreachError::NotFound(id))?;
            match &outcome {
                Outcome::Sent => {
                    d.status = DraftStatus::Sent;
                    d.finished_at_unix = Some(now);
                    d.error = None;
                }
                Outcome::FailedWith(msg) => {
                    d.status = DraftStatus::Failed;
                    d.finished_at_unix = Some(now);
                    d.error = Some(msg.clone());
                }
            }
            d.clone()
        };

        match outcome {
            Outcome::Sent => {
                // Lock released; safe to await.
                self.history.mark_sent(user, person).await;
                Ok(draft_clone)
            }
            Outcome::FailedWith(_) => reply.map(|()| draft_clone),
        }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliverer::{MockDeliverer, MockMode};
    use mezaam_proto::{Channel, DataType};

    struct StaticConsent(HashMap<ConsentGrantId, ConsentGrant>);

    #[async_trait]
    impl ConsentSource for StaticConsent {
        async fn grant(&self, id: ConsentGrantId) -> Option<ConsentGrant> {
            self.0.get(&id).cloned()
        }
    }

    fn active_grant(user: UserId) -> ConsentGrant {
        ConsentGrant {
            id: ConsentGrantId::new(),
            user_id: user,
            person_id: None,
            channel: Channel::WaExport,
            data_types: vec![DataType::ThreadSummary],
            granted_at_unix: 0,
            revoked_at_unix: None,
        }
    }

    fn revoked_grant(user: UserId) -> ConsentGrant {
        let mut g = active_grant(user);
        g.revoked_at_unix = Some(1);
        g
    }

    fn engine_with_grants(
        grants: Vec<ConsentGrant>,
        deliverer: Arc<dyn MessageDeliverer>,
    ) -> (OutreachEngine, Arc<InMemoryContactHistory>) {
        let map: HashMap<_, _> = grants.into_iter().map(|g| (g.id, g)).collect();
        let history = Arc::new(InMemoryContactHistory::new());
        (
            OutreachEngine::new(
                Arc::new(StaticConsent(map)),
                history.clone(),
                deliverer,
            ),
            history,
        )
    }

    #[tokio::test]
    async fn draft_refuses_empty_body() {
        let user = UserId::new();
        let grant = active_grant(user);
        let (e, _) = engine_with_grants(
            vec![grant.clone()],
            Arc::new(MockDeliverer::new("mock")),
        );
        let err = e
            .draft(&DraftRequest {
                user,
                person: PersonId::new(),
                consent_grant: grant.id,
                body: "   ".into(),
                acknowledge_first_contact: true,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, OutreachError::EmptyBody));
    }

    #[tokio::test]
    async fn draft_refuses_revoked_grant() {
        let user = UserId::new();
        let grant = revoked_grant(user);
        let (e, _) = engine_with_grants(
            vec![grant.clone()],
            Arc::new(MockDeliverer::new("mock")),
        );
        let err = e
            .draft(&DraftRequest {
                user,
                person: PersonId::new(),
                consent_grant: grant.id,
                body: "hi".into(),
                acknowledge_first_contact: true,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, OutreachError::GrantNotActive(_)));
    }

    #[tokio::test]
    async fn draft_refuses_first_contact_without_ack() {
        let user = UserId::new();
        let grant = active_grant(user);
        let (e, _) = engine_with_grants(
            vec![grant.clone()],
            Arc::new(MockDeliverer::new("mock")),
        );
        let err = e
            .draft(&DraftRequest {
                user,
                person: PersonId::new(),
                consent_grant: grant.id,
                body: "hi".into(),
                acknowledge_first_contact: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, OutreachError::FirstContactHandshakeRequired));
    }

    #[tokio::test]
    async fn draft_then_approve_then_dispatch_happy_path() {
        let user = UserId::new();
        let grant = active_grant(user);
        let person = PersonId::new();
        let mock: Arc<MockDeliverer> = Arc::new(MockDeliverer::new("mock"));
        let (e, history) = engine_with_grants(vec![grant.clone()], mock.clone());

        let d = e
            .draft(&DraftRequest {
                user,
                person,
                consent_grant: grant.id,
                body: "hi".into(),
                acknowledge_first_contact: true,
            })
            .await
            .unwrap();
        assert_eq!(d.status, DraftStatus::PendingReview);

        let d = e.approve(d.id).await.unwrap();
        assert_eq!(d.status, DraftStatus::Approved);

        let d = e.dispatch(d.id).await.unwrap();
        assert_eq!(d.status, DraftStatus::Sent);
        assert_eq!(mock.sent().len(), 1);
        assert!(history.has_ever_sent(user, person).await);

        // Re-dispatch is idempotent on terminal Sent.
        let d2 = e.dispatch(d.id).await.unwrap();
        assert_eq!(d2.status, DraftStatus::Sent);
    }

    #[tokio::test]
    async fn second_message_to_same_person_is_not_first_contact() {
        let user = UserId::new();
        let grant = active_grant(user);
        let person = PersonId::new();
        let (e, history) = engine_with_grants(
            vec![grant.clone()],
            Arc::new(MockDeliverer::new("mock")),
        );
        // Pretend we already sent once.
        history.mark_sent(user, person).await;
        let d = e
            .draft(&DraftRequest {
                user,
                person,
                consent_grant: grant.id,
                body: "hey again".into(),
                acknowledge_first_contact: false, // should be fine now
            })
            .await
            .unwrap();
        assert!(!d.first_contact);
    }

    #[tokio::test]
    async fn dispatch_fails_on_transport_error_and_draft_goes_to_failed() {
        let user = UserId::new();
        let grant = active_grant(user);
        let mock: Arc<MockDeliverer> = Arc::new(MockDeliverer::new("mock"));
        let (e, _) = engine_with_grants(vec![grant.clone()], mock.clone());
        mock.set_mode(MockMode::AlwaysTransportError);
        let d = e
            .draft(&DraftRequest {
                user,
                person: PersonId::new(),
                consent_grant: grant.id,
                body: "hi".into(),
                acknowledge_first_contact: true,
            })
            .await
            .unwrap();
        let d = e.approve(d.id).await.unwrap();
        let err = e.dispatch(d.id).await.unwrap_err();
        assert!(matches!(err, OutreachError::Delivery(_)));
        let d_after = e.get(d.id).await.unwrap();
        assert_eq!(d_after.status, DraftStatus::Failed);
        assert!(d_after.error.is_some());
    }

    #[tokio::test]
    async fn approve_refuses_wrong_state() {
        let user = UserId::new();
        let grant = active_grant(user);
        let (e, _) = engine_with_grants(
            vec![grant.clone()],
            Arc::new(MockDeliverer::new("mock")),
        );
        let d = e
            .draft(&DraftRequest {
                user,
                person: PersonId::new(),
                consent_grant: grant.id,
                body: "hi".into(),
                acknowledge_first_contact: true,
            })
            .await
            .unwrap();
        let d = e.discard(d.id).await.unwrap();
        assert_eq!(d.status, DraftStatus::Discarded);
        let err = e.approve(d.id).await.unwrap_err();
        assert!(matches!(err, OutreachError::InvalidTransition { .. }));
    }

    #[tokio::test]
    async fn pending_lists_only_this_user_in_pending_review() {
        let alice = UserId::new();
        let bob = UserId::new();
        let g_a = active_grant(alice);
        let g_b = active_grant(bob);
        let (e, _) = engine_with_grants(
            vec![g_a.clone(), g_b.clone()],
            Arc::new(MockDeliverer::new("mock")),
        );
        let da = e
            .draft(&DraftRequest {
                user: alice,
                person: PersonId::new(),
                consent_grant: g_a.id,
                body: "a".into(),
                acknowledge_first_contact: true,
            })
            .await
            .unwrap();
        let _db = e
            .draft(&DraftRequest {
                user: bob,
                person: PersonId::new(),
                consent_grant: g_b.id,
                body: "b".into(),
                acknowledge_first_contact: true,
            })
            .await
            .unwrap();
        let pending = e.pending(alice).await;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, da.id);
    }
}
