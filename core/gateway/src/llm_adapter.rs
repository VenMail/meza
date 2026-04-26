//! Adapter — `mezaam_router::LlmProvider` → `mezaam_skills::LlmProviderErased`.
//!
//! The skills crate is deliberately decoupled from `mezaam_router` so
//! individual skills can run in unit tests without a Groq dep. When the
//! gateway boots with a real provider, wrap it with [`ErasedGroq`] and
//! hand that to `SkillsState::with_llm`.

use std::sync::Arc;

use async_trait::async_trait;
use mezaam_router::{ChatMessage, LlmProvider, Role};

pub struct ErasedGroq {
    inner: Arc<dyn LlmProvider>,
}

impl ErasedGroq {
    pub fn new(inner: Arc<dyn LlmProvider>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl mezaam_skills::LlmProviderErased for ErasedGroq {
    async fn complete(&self, prompt: &str) -> Result<String, String> {
        let msgs = vec![ChatMessage {
            role: Role::User,
            content: prompt.to_owned(),
        }];
        self.inner
            .complete(&msgs)
            .await
            .map(|r| r.text)
            .map_err(|e| e.to_string())
    }
}
