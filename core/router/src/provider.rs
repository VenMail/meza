//! LLM provider abstraction.
//!
//! All cloud LLM calls in Mezaam go through this trait. The router holds a
//! fast-path provider (Groq) and a deep-path provider (Cerebras or the same
//! family with longer context). Real provider clients land as the M1 slice
//! stabilizes; until then we ship a [`MockProvider`] so the full ladder can
//! be tested deterministically.
//!
//! See ADR 0003.

use async_trait::async_trait;
use mezaam_proto::TokenCounts;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct ProviderResponse {
    pub text: String,
    pub tokens: TokenCounts,
    pub provider: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("provider transport error: {0}")]
    Transport(String),
    #[error("provider returned no content")]
    Empty,
    #[error("provider error: {0}")]
    Other(String),
}

/// An LLM provider. Implementations MUST be Send + Sync and cheap to clone.
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// Human-readable provider name, emitted as an OTel span attribute.
    fn name(&self) -> &'static str;

    async fn complete(&self, messages: &[ChatMessage]) -> Result<ProviderResponse, ProviderError>;
}

/// Deterministic provider for tests and the latency harness.
///
/// Returns a canned response with controllable token counts so that cost
/// and latency tests don't need network access.
#[derive(Debug, Clone)]
pub struct MockProvider {
    pub name: &'static str,
    pub canned: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
}

impl MockProvider {
    #[must_use]
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            canned: "mock response".into(),
            input_tokens: 20,
            output_tokens: 10,
        }
    }

    #[must_use]
    pub fn with_canned(mut self, text: impl Into<String>) -> Self {
        self.canned = text.into();
        self
    }
}

#[async_trait]
impl LlmProvider for MockProvider {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn complete(&self, _messages: &[ChatMessage]) -> Result<ProviderResponse, ProviderError> {
        Ok(ProviderResponse {
            text: self.canned.clone(),
            tokens: TokenCounts {
                input: self.input_tokens,
                output: self.output_tokens,
            },
            provider: self.name.to_string(),
        })
    }
}

// Real provider clients (Groq, Cerebras) will live alongside this file as
// they come online. They all implement LlmProvider and use the shared
// pricing table in `tools/provider-pricing.toml` to estimate cost.
