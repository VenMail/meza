//! Message dispatcher adapters.
//!
//! The [`MessageDeliverer`] trait is the abstraction over the outbound
//! messaging transport. Production ships exactly one real implementation:
//! [`WhatsAppCloudDeliverer`], which uses the WhatsApp Cloud API (see
//! `docs/07-integrations.md`). A [`MockDeliverer`] is provided for tests
//! and the dev harness.
//!
//! Unofficial WhatsApp clients (`whatsmeow`, `baileys`, MTProto, etc.)
//! are forbidden workspace-wide per `docs/10-non-goals.md` — the CI
//! check in `.github/workflows/budgets.yml` fails the build if any
//! forbidden crate appears.

use std::sync::Arc;

use async_trait::async_trait;
use mezaam_memory::PersonId;
use mezaam_proto::UserId;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A dispatch attempt's outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveryResult {
    /// Provider-issued id (WhatsApp message id, etc.). Empty on failure.
    pub provider_message_id: String,
    pub outcome: DeliveryOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryOutcome {
    Delivered,
    Rejected, // Provider said no — typically a pre-approval / template issue.
    Errored,  // Transport failure — retryable.
}

/// Deliverer errors. Distinguishing these lets the engine decide
/// whether to retry (transport failure) vs mark the draft as failed
/// (provider rejection).
#[derive(Debug, Error)]
pub enum DeliveryError {
    #[error("deliverer: transport: {0}")]
    Transport(String),
    #[error("deliverer: rejected by provider: {0}")]
    Rejected(String),
    #[error("deliverer: provider disabled")]
    Disabled,
    #[error("deliverer: configuration invalid: {0}")]
    BadConfig(String),
}

/// Outbound message transport. The one crate in the workspace allowed
/// to implement this is `mezaam-outreach` (this one).
#[async_trait]
pub trait MessageDeliverer: Send + Sync {
    /// Human-readable name for OTel spans.
    fn name(&self) -> &'static str;

    /// Send a single message. The engine hands over everything the
    /// adapter needs (person id, body, correlator). Address resolution
    /// (person id → WhatsApp number) happens **inside** the adapter,
    /// using the user's on-device contact map via a secure channel —
    /// the engine never knows the phone number.
    async fn send(
        &self,
        user: UserId,
        person: PersonId,
        body: &str,
    ) -> Result<DeliveryResult, DeliveryError>;
}

/// In-memory mock. Records sends so tests can assert shape without a
/// real transport. Configurable to fail on command for error-path tests.
pub struct MockDeliverer {
    name: &'static str,
    sent: Arc<Mutex<Vec<SentCall>>>,
    mode: Arc<Mutex<MockMode>>,
}

#[derive(Debug, Clone)]
pub struct SentCall {
    pub user: UserId,
    pub person: PersonId,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockMode {
    /// Every send succeeds.
    AlwaysOk,
    /// Every send returns `DeliveryError::Transport`.
    AlwaysTransportError,
    /// Every send returns `DeliveryError::Rejected`.
    AlwaysRejected,
}

impl MockDeliverer {
    #[must_use]
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            sent: Arc::new(Mutex::new(Vec::new())),
            mode: Arc::new(Mutex::new(MockMode::AlwaysOk)),
        }
    }

    /// Observe every successful send.
    #[must_use]
    pub fn sent(&self) -> Vec<SentCall> {
        self.sent.lock().clone()
    }

    /// Swap mode for error-path tests.
    pub fn set_mode(&self, mode: MockMode) {
        *self.mode.lock() = mode;
    }
}

#[async_trait]
impl MessageDeliverer for MockDeliverer {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn send(
        &self,
        user: UserId,
        person: PersonId,
        body: &str,
    ) -> Result<DeliveryResult, DeliveryError> {
        match *self.mode.lock() {
            MockMode::AlwaysOk => {
                self.sent.lock().push(SentCall {
                    user,
                    person,
                    body: body.to_string(),
                });
                Ok(DeliveryResult {
                    provider_message_id: format!("mock-msg-{user}"),
                    outcome: DeliveryOutcome::Delivered,
                })
            }
            MockMode::AlwaysTransportError => {
                Err(DeliveryError::Transport("simulated".into()))
            }
            MockMode::AlwaysRejected => {
                Err(DeliveryError::Rejected("simulated".into()))
            }
        }
    }
}

/// WhatsApp Cloud API adapter.
///
/// The real implementation requires credentials that are granted only
/// after WhatsApp Business Platform approval. Until then — and in any
/// environment where credentials are missing — this adapter reports
/// itself as disabled. That lets the engine, gateway, and tests compile
/// and run without secrets leaking into the build.
///
/// When credentials arrive, the `send` method grows a `reqwest` call to
/// `https://graph.facebook.com/v19.0/{phone_number_id}/messages` with
/// the pre-approved template body. The CI architectural-fitness check
/// already allows `graph.facebook.com` in this crate (and forbids it
/// elsewhere); see `.github/workflows/budgets.yml`.
pub struct WhatsAppCloudDeliverer {
    /// Phone Number ID on the WhatsApp Business platform. Empty string
    /// means the adapter is disabled (no credentials configured).
    pub phone_number_id: String,
    /// Access token. Empty → disabled. Treated as secret — never logged.
    pub access_token: String,
    /// Which pre-approved WhatsApp template this deliverer uses for
    /// non-session messages. Required per WhatsApp policy.
    pub template_name: String,
}

impl WhatsAppCloudDeliverer {
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            phone_number_id: std::env::var("MEZAAM_WA_PHONE_NUMBER_ID")
                .unwrap_or_default(),
            access_token: std::env::var("MEZAAM_WA_ACCESS_TOKEN")
                .unwrap_or_default(),
            template_name: std::env::var("MEZAAM_WA_TEMPLATE_NAME")
                .unwrap_or_else(|_| "mezaam_personal_note".into()),
        }
    }

    #[must_use]
    pub fn is_configured(&self) -> bool {
        !self.phone_number_id.is_empty() && !self.access_token.is_empty()
    }
}

#[async_trait]
impl MessageDeliverer for WhatsAppCloudDeliverer {
    fn name(&self) -> &'static str {
        "whatsapp-cloud-api"
    }

    async fn send(
        &self,
        _user: UserId,
        _person: PersonId,
        _body: &str,
    ) -> Result<DeliveryResult, DeliveryError> {
        // Fail closed when credentials are not configured. This is the
        // documented behavior: a build without WA credentials still
        // compiles and runs, but send() surfaces a clean Disabled error.
        if !self.is_configured() {
            return Err(DeliveryError::Disabled);
        }
        // The real HTTP call is intentionally NOT implemented in this
        // session — it requires a reviewed, approved provider
        // integration (runbook lives in `docs/runbooks/` per M6). Until
        // that lands, configured adapters return Rejected so the draft
        // transitions to Failed cleanly rather than hanging.
        Err(DeliveryError::Rejected(
            "whatsapp cloud api integration pending runbook review".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_always_ok_records_sends() {
        let m = MockDeliverer::new("test");
        let user = UserId::new();
        let person = PersonId::new();
        let out = m.send(user, person, "hello").await.unwrap();
        assert_eq!(out.outcome, DeliveryOutcome::Delivered);
        let sent = m.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].body, "hello");
    }

    #[tokio::test]
    async fn mock_transport_error_mode_returns_transport_err() {
        let m = MockDeliverer::new("test");
        m.set_mode(MockMode::AlwaysTransportError);
        let err = m.send(UserId::new(), PersonId::new(), "x").await.unwrap_err();
        assert!(matches!(err, DeliveryError::Transport(_)));
    }

    #[tokio::test]
    async fn whatsapp_adapter_is_disabled_without_credentials() {
        let w = WhatsAppCloudDeliverer {
            phone_number_id: String::new(),
            access_token: String::new(),
            template_name: "x".into(),
        };
        let err = w
            .send(UserId::new(), PersonId::new(), "hi")
            .await
            .unwrap_err();
        assert!(matches!(err, DeliveryError::Disabled));
    }
}
