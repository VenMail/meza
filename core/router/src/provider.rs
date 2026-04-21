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

// ── Groq provider (real, OpenAI-compatible chat completions) ─────────────

/// Groq LLM provider — OpenAI-compatible chat completions API at
/// `https://api.groq.com/openai/v1/chat/completions`.
///
/// Construct with an API key (`GroqProvider::new`) or via `from_env()`
/// which reads `GROQ_API_KEY` and, optionally, `GROQ_MODEL` (default
/// `llama-3.3-70b-versatile`).
///
/// JSON-mode is supported by passing a `response_format` in the raw
/// completion helper; the `LlmProvider::complete` path does not enable it.
#[derive(Debug, Clone)]
pub struct GroqProvider {
    api_key: String,
    model: String,
    endpoint: String,
    client: reqwest::Client,
}

impl GroqProvider {
    pub fn new(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            model: model.into(),
            endpoint: "https://api.groq.com/openai/v1/chat/completions".to_owned(),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(45))
                .build()
                .expect("reqwest client"),
        }
    }

    /// Build from environment — returns `None` if `GROQ_API_KEY` is unset.
    /// Default model is `llama-3.3-70b-versatile`; override with `GROQ_MODEL`.
    pub fn from_env() -> Option<Self> {
        let key = std::env::var("GROQ_API_KEY").ok()?;
        if key.trim().is_empty() {
            return None;
        }
        let model = std::env::var("GROQ_MODEL")
            .unwrap_or_else(|_| "llama-3.3-70b-versatile".to_owned());
        Some(Self::new(key, model))
    }

    /// Raw chat-completions call with optional JSON response mode.
    /// Used by callers that need structured output (e.g. briefings).
    pub async fn complete_json(
        &self,
        messages: &[ChatMessage],
        json_mode: bool,
        max_tokens: Option<u32>,
    ) -> Result<ProviderResponse, ProviderError> {
        let msgs: Vec<serde_json::Value> = messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::System => "system",
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                serde_json::json!({ "role": role, "content": m.content })
            })
            .collect();

        let mut body = serde_json::json!({
            "model": self.model,
            "messages": msgs,
            "temperature": 0.3,
        });
        if json_mode {
            body["response_format"] = serde_json::json!({ "type": "json_object" });
        }
        if let Some(mt) = max_tokens {
            body["max_tokens"] = serde_json::json!(mt);
        }

        let resp = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| ProviderError::Transport(e.to_string()))?;

        let status = resp.status();
        let raw = resp
            .text()
            .await
            .map_err(|e| ProviderError::Transport(e.to_string()))?;

        if !status.is_success() {
            return Err(ProviderError::Other(format!(
                "groq {status}: {}",
                truncate_for_log(&raw)
            )));
        }

        let parsed: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| ProviderError::Other(format!("groq parse: {e}")))?;

        let text = parsed["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_owned)
            .ok_or(ProviderError::Empty)?;

        let input = parsed["usage"]["prompt_tokens"]
            .as_u64()
            .unwrap_or(0) as u32;
        let output = parsed["usage"]["completion_tokens"]
            .as_u64()
            .unwrap_or(0) as u32;

        Ok(ProviderResponse {
            text,
            tokens: TokenCounts { input, output },
            provider: "groq".to_owned(),
        })
    }
}

fn truncate_for_log(s: &str) -> String {
    if s.len() > 400 {
        format!("{}…", &s[..400])
    } else {
        s.to_owned()
    }
}

#[async_trait]
impl LlmProvider for GroqProvider {
    fn name(&self) -> &'static str {
        "groq"
    }

    async fn complete(&self, messages: &[ChatMessage]) -> Result<ProviderResponse, ProviderError> {
        self.complete_json(messages, false, None).await
    }
}
