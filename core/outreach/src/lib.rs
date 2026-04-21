//! M4 outreach engine.
//!
//! See [ADR 0013](../../docs/adr/0013-closeness-cadence-emergent-scheduler.md)
//! for the design. The engine:
//!
//!   * Drafts short messages in the user's voice from memory snippets
//!     + nudge copy.
//!   * Stores drafts in a **consent-gated** queue with explicit states
//!     (`pending_review` → `approved` → `sent`).
//!   * Dispatches approved drafts through a [`deliverer::MessageDeliverer`]
//!     adapter. The production impl is the WhatsApp Cloud API; a
//!     [`deliverer::MockDeliverer`] ships in-crate for tests and the
//!     dev harness.
//!   * Enforces first-contact handshake on the first draft to any person.
//!   * Never sends without an explicit user-side `approve` call.
//!
//! The crate is the **only** place in the workspace allowed to reach an
//! outbound messaging endpoint. CI enforces this.

pub mod deliverer;
pub mod draft;
pub mod engine;
pub mod templates;

pub use deliverer::{
    DeliveryError, DeliveryOutcome, DeliveryResult, MessageDeliverer, MockDeliverer, MockMode,
    SentCall, WhatsAppCloudDeliverer,
};
pub use draft::{Draft, DraftId, DraftStatus, OutreachError};
pub use engine::{
    ConsentSource, ContactHistory, DraftRequest, InMemoryContactHistory, OutreachEngine,
};
pub use templates::{nudge_to_draft_copy, render_handle, OutreachTemplate};
