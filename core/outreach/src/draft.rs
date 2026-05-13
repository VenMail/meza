//! Draft types + errors.
//!
//! Drafts are the unit of outreach. A draft is created by
//! [`crate::OutreachEngine::draft`], reviewed by the user, and either
//! approved (→ dispatched) or discarded.
//!
//! Invariants:
//!
//!   * A draft references the [`ConsentGrantId`] it runs under. Sending
//!     under a revoked grant is refused at dispatch time.
//!   * A draft is in exactly one [`DraftStatus`] at a time; transitions
//!     are explicit and monotonic (no going back to `pending_review`
//!     from `approved`; if the user wants to edit, they discard + redraft).

use mezaam_memory::PersonId;
use mezaam_proto::{ConsentGrantId, UserId};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Opaque draft identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DraftId(pub Uuid);

impl DraftId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for DraftId {
    fn default() -> Self {
        Self::new()
    }
}

/// Draft lifecycle states. Ordering is meaningful: no state transitions
/// backward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
    /// Created by the engine; awaiting user review.
    PendingReview,
    /// User confirmed; the dispatcher will pick it up.
    Approved,
    /// Successfully delivered. Terminal.
    Sent,
    /// User discarded the draft. Terminal.
    Discarded,
    /// Delivery failed. Terminal. (`error` is set on the draft.)
    Failed,
}

impl DraftStatus {
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Sent | Self::Discarded | Self::Failed)
    }
}

/// A single outreach draft.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub id: DraftId,
    pub user: UserId,
    pub person: PersonId,
    pub consent_grant: ConsentGrantId,
    pub status: DraftStatus,
    /// The composed message body, already rendered into the user's voice
    /// with `{handle}` replaced by the person's display handle. The
    /// server receives this already-rendered from the client — the
    /// server NEVER knows the handle.
    pub body: String,
    /// Whether this is the user's first outbound to this person. If
    /// true, the UI must show the first-contact handshake before
    /// [`crate::OutreachEngine::approve`] is allowed.
    pub first_contact: bool,
    /// Unix seconds.
    pub created_at_unix: i64,
    /// Unix seconds; None until state reaches a terminal.
    pub finished_at_unix: Option<i64>,
    /// Error string when `status == Failed`.
    pub error: Option<String>,
}

impl Draft {
    /// Whether the draft may be approved right now.
    #[must_use]
    pub fn can_approve(&self) -> bool {
        self.status == DraftStatus::PendingReview
    }

    /// Whether the draft may be dispatched right now.
    #[must_use]
    pub fn can_dispatch(&self) -> bool {
        self.status == DraftStatus::Approved
    }
}

#[derive(Debug, Error)]
pub enum OutreachError {
    #[error("outreach: draft not found: {0:?}")]
    NotFound(DraftId),
    #[error("outreach: draft is in state {state:?}, cannot {op}")]
    InvalidTransition {
        state: DraftStatus,
        op: &'static str,
    },
    #[error("outreach: draft body is empty")]
    EmptyBody,
    #[error(
        "outreach: first-contact handshake required — call with acknowledge_first_contact=true"
    )]
    FirstContactHandshakeRequired,
    #[error("outreach: grant {0:?} is not active (revoked or missing)")]
    GrantNotActive(ConsentGrantId),
    #[error("outreach: delivery failed: {0}")]
    Delivery(String),
    #[error("outreach: {0}")]
    Other(String),
}
