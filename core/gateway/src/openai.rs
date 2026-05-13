//! OpenAI adapters used by the gateway planner and semantic search.
//!
//! The rest of the gateway stays provider-neutral: if these env vars are
//! absent, callers fall back explicitly instead of pretending a model ran.

use mezaam_proto::TokenCounts;
use mezaam_router::{ChatMessage, ProviderError, ProviderResponse, Role};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct OpenAiResponsesPlanner {
    api_key: String,
    model: String,
    endpoint: String,
    client: reqwest::Client,
}

impl OpenAiResponsesPlanner {
    pub fn from_env() -> Option<Self> {
        let api_key = std::env::var("OPENAI_API_KEY").ok()?;
        if api_key.trim().is_empty() {
            return None;
        }
        let model =
            std::env::var("OPENAI_RESPONSES_MODEL").unwrap_or_else(|_| "gpt-5-chat-latest".into());
        Some(Self {
            api_key,
            model,
            endpoint: std::env::var("OPENAI_RESPONSES_ENDPOINT")
                .unwrap_or_else(|_| "https://api.openai.com/v1/responses".into()),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .expect("reqwest client"),
        })
    }

    pub fn model_version(&self) -> String {
        format!("openai-responses:{}", self.model)
    }

    pub async fn complete_json(
        &self,
        messages: &[ChatMessage],
        schema_name: &str,
        schema: Value,
        max_output_tokens: u32,
    ) -> Result<ProviderResponse, ProviderError> {
        let instructions = messages
            .iter()
            .filter(|m| m.role == Role::System)
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let input = messages
            .iter()
            .filter(|m| m.role != Role::System)
            .map(|m| match m.role {
                Role::User => format!("User: {}", m.content),
                Role::Assistant => format!("Assistant: {}", m.content),
                Role::System => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n\n");

        let body = serde_json::json!({
            "model": self.model,
            "instructions": instructions,
            "input": input,
            "store": false,
            "max_output_tokens": max_output_tokens,
            "text": {
                "format": {
                    "type": "json_schema",
                    "name": schema_name,
                    "strict": true,
                    "schema": schema
                }
            }
        });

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
                "openai responses {status}: {}",
                truncate_for_log(&raw)
            )));
        }
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| ProviderError::Other(format!("openai responses parse: {e}")))?;
        let text = response_text(&parsed).ok_or(ProviderError::Empty)?;
        let input_tokens = parsed["usage"]["input_tokens"].as_u64().unwrap_or(0) as u32;
        let output_tokens = parsed["usage"]["output_tokens"].as_u64().unwrap_or(0) as u32;
        Ok(ProviderResponse {
            text,
            tokens: TokenCounts {
                input: input_tokens,
                output: output_tokens,
            },
            provider: self.model_version(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct OpenAiEmbeddingProvider {
    api_key: String,
    model: String,
    endpoint: String,
    dimensions: Option<u32>,
    client: reqwest::Client,
}

#[derive(Debug, Clone)]
pub struct EmbeddingOutput {
    pub provider: String,
    pub model: String,
    pub values: Vec<f32>,
}

impl OpenAiEmbeddingProvider {
    pub fn from_env() -> Option<Self> {
        let api_key = std::env::var("OPENAI_API_KEY").ok()?;
        if api_key.trim().is_empty() {
            return None;
        }
        let model = std::env::var("OPENAI_EMBEDDING_MODEL")
            .unwrap_or_else(|_| "text-embedding-3-small".into());
        let dimensions = std::env::var("OPENAI_EMBEDDING_DIMENSIONS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v > 0);
        Some(Self {
            api_key,
            model,
            endpoint: std::env::var("OPENAI_EMBEDDINGS_ENDPOINT")
                .unwrap_or_else(|_| "https://api.openai.com/v1/embeddings".into()),
            dimensions,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(45))
                .build()
                .expect("reqwest client"),
        })
    }

    pub fn provider_name(&self) -> &'static str {
        "openai"
    }

    pub fn model_name(&self) -> &str {
        &self.model
    }

    pub async fn embed(&self, input: &str) -> Result<EmbeddingOutput, ProviderError> {
        let mut body = serde_json::json!({
            "model": self.model,
            "input": input,
        });
        if let Some(dim) = self.dimensions {
            body["dimensions"] = serde_json::json!(dim);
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
                "openai embeddings {status}: {}",
                truncate_for_log(&raw)
            )));
        }
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| ProviderError::Other(format!("openai embeddings parse: {e}")))?;
        let values = parsed["data"][0]["embedding"]
            .as_array()
            .ok_or(ProviderError::Empty)?
            .iter()
            .map(|v| v.as_f64().unwrap_or(0.0) as f32)
            .collect::<Vec<_>>();
        if values.is_empty() {
            return Err(ProviderError::Empty);
        }
        Ok(EmbeddingOutput {
            provider: "openai".into(),
            model: self.model.clone(),
            values: normalize(values),
        })
    }
}

#[derive(Debug, Clone)]
pub struct DeepSeekPlanner {
    api_key: String,
    model: String,
    endpoint: String,
    client: reqwest::Client,
}

impl DeepSeekPlanner {
    pub fn from_env() -> Option<Self> {
        let api_key = std::env::var("DEEPSEEK_API_KEY").ok()?;
        if api_key.trim().is_empty() {
            return None;
        }
        let model = std::env::var("DEEPSEEK_MODEL").unwrap_or_else(|_| "deepseek-chat".into());
        Some(Self {
            api_key,
            model,
            endpoint: std::env::var("DEEPSEEK_CHAT_ENDPOINT")
                .unwrap_or_else(|_| "https://api.deepseek.com/chat/completions".into()),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .expect("reqwest client"),
        })
    }

    pub fn model_version(&self) -> String {
        format!("deepseek:{}", self.model)
    }

    pub async fn complete_json(
        &self,
        messages: &[ChatMessage],
        max_tokens: u32,
    ) -> Result<ProviderResponse, ProviderError> {
        let msgs = messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    Role::System => "system",
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                serde_json::json!({ "role": role, "content": m.content })
            })
            .collect::<Vec<_>>();
        let body = serde_json::json!({
            "model": self.model,
            "messages": msgs,
            "temperature": 0.2,
            "max_tokens": max_tokens,
            "response_format": { "type": "json_object" }
        });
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
                "deepseek {status}: {}",
                truncate_for_log(&raw)
            )));
        }
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| ProviderError::Other(format!("deepseek parse: {e}")))?;
        let text = parsed["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_owned)
            .ok_or(ProviderError::Empty)?;
        let input = parsed["usage"]["prompt_tokens"].as_u64().unwrap_or(0) as u32;
        let output = parsed["usage"]["completion_tokens"].as_u64().unwrap_or(0) as u32;
        Ok(ProviderResponse {
            text,
            tokens: TokenCounts { input, output },
            provider: self.model_version(),
        })
    }
}

pub fn deterministic_local_embedding(input: &str, dim: usize) -> Vec<f32> {
    let mut v = vec![0.0_f32; dim.max(1)];
    for token in input
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        let mut h = 1469598103934665603_u64;
        for b in token.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(1099511628211);
        }
        let idx = (h as usize) % v.len();
        v[idx] += 1.0;
    }
    normalize(v)
}

fn normalize(mut values: Vec<f32>) -> Vec<f32> {
    let norm = values.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut values {
            *v /= norm;
        }
    }
    values
}

fn response_text(parsed: &Value) -> Option<String> {
    if let Some(s) = parsed.get("output_text").and_then(Value::as_str) {
        if !s.trim().is_empty() {
            return Some(s.to_owned());
        }
    }
    let output = parsed.get("output")?.as_array()?;
    for item in output {
        let Some(content) = item.get("content").and_then(Value::as_array) else {
            continue;
        };
        for part in content {
            if let Some(s) = part.get("text").and_then(Value::as_str) {
                if !s.trim().is_empty() {
                    return Some(s.to_owned());
                }
            }
        }
    }
    None
}

fn truncate_for_log(s: &str) -> String {
    const MAX: usize = 400;
    if s.chars().count() > MAX {
        s.chars().take(MAX).collect::<String>() + "..."
    } else {
        s.to_owned()
    }
}
