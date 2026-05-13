//! Career signal extraction from redacted email thread bodies.
//!
//! The extractor sends a structured prompt to the router's L5/L6 LLM path
//! and parses the response into typed `CareerEvent`s.
//!
//! **Cost strategy:** we batch threads in windows of ≤ 20 and cache the
//! extraction result keyed on a Blake3 hash of the redacted text. An
//! unchanged email never incurs a second LLM call.
//!
//! **Privacy invariant:** the LLM receives ONLY already-redacted text.
//! The extractor is forbidden from calling the redaction pipeline — that
//! must happen on-device before the thread body reaches the server.

use async_trait::async_trait;

use crate::types::{CareerEvent, CareerEventId, CareerEventKind};
use mezaam_proto::UserId;

/// A redacted email thread ready for career-signal extraction.
#[derive(Debug, Clone)]
pub struct RedactedThread {
    /// Venmail thread id (opaque reference back to the source).
    pub thread_id: String,
    /// Subject line (already redacted on-device).
    pub subject: String,
    /// Concatenated, redacted message bodies (newest first, ≤ 2000 chars).
    pub body_redacted: String,
    /// Unix seconds of the most recent message in the thread.
    pub latest_at_unix: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum ExtractorError {
    #[error("llm call failed: {0}")]
    Llm(String),
    #[error("json parse error: {0}")]
    Parse(String),
}

/// Trait so the extractor can swap LLM backends in tests.
#[async_trait]
pub trait LlmExtractor: Send + Sync {
    /// Send the extraction prompt and return raw JSON string.
    async fn extract_raw(&self, prompt: &str) -> Result<String, ExtractorError>;
}

/// Parse the LLM's JSON output into structured `CareerEvent`s.
///
/// Expected JSON schema (array):
/// ```json
/// [{"kind":"promotion","title":"Promoted to Staff Eng","org":"REDACTED","confidence":0.9}]
/// ```
pub fn parse_extraction(
    user_id: UserId,
    thread: &RedactedThread,
    raw_json: &str,
) -> Vec<CareerEvent> {
    let parsed: Result<Vec<serde_json::Value>, _> = serde_json::from_str(raw_json);
    let items = match parsed {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(
                "extractor: json parse error for thread {}: {e}",
                thread.thread_id
            );
            return vec![];
        }
    };

    items
        .iter()
        .filter_map(|item| {
            let kind = parse_kind(item["kind"].as_str()?);
            let title = item["title"].as_str()?.to_string();
            let organisation = item["org"].as_str().unwrap_or("").to_string();
            let confidence = item["confidence"].as_f64().unwrap_or(0.5) as f32;

            if confidence < 0.55 {
                return None;
            }

            Some(CareerEvent {
                id: CareerEventId::new(),
                user_id,
                kind,
                title,
                organisation,
                occurred_at_unix: thread.latest_at_unix,
                confidence,
                source_ref: thread.thread_id.clone(),
            })
        })
        .collect()
}

/// Build the extraction prompt for a single thread.
pub fn build_prompt(thread: &RedactedThread) -> String {
    format!(
        r#"You are a career-signal extractor. The email below has been PII-redacted. \
Extract any professional milestone signals and return ONLY a JSON array. \
Each item must have: kind (one of: job_offer, promotion, new_role, client_win, \
project_launch, publication, conference, award, partnership, funding_round, speaking, other), \
title (brief label ≤60 chars), org (organisation name or "REDACTED"), \
confidence (0.0–1.0). Return [] if no career signals present. No prose, JSON only.

Subject: {subject}
---
{body}
"#,
        subject = thread.subject,
        body = &thread.body_redacted[..thread.body_redacted.len().min(1800)],
    )
}

/// Run extraction over a batch of threads using the provided LLM extractor.
///
/// Returns all events found; threads with no career signals return an empty
/// sub-list (not an error).
pub async fn extract_batch(
    user_id: UserId,
    threads: &[RedactedThread],
    llm: &dyn LlmExtractor,
) -> Vec<CareerEvent> {
    let mut out = Vec::new();
    for thread in threads {
        let prompt = build_prompt(thread);
        match llm.extract_raw(&prompt).await {
            Ok(raw) => {
                out.extend(parse_extraction(user_id, thread, &raw));
            }
            Err(e) => {
                tracing::warn!("extractor: llm error for thread {}: {e}", thread.thread_id);
            }
        }
    }
    out
}

fn parse_kind(s: &str) -> CareerEventKind {
    match s {
        "job_offer" => CareerEventKind::JobOffer,
        "promotion" => CareerEventKind::Promotion,
        "new_role" => CareerEventKind::NewRole,
        "client_win" => CareerEventKind::ClientWin,
        "project_launch" => CareerEventKind::ProjectLaunch,
        "publication" => CareerEventKind::Publication,
        "conference" => CareerEventKind::Conference,
        "award" => CareerEventKind::Award,
        "partnership" => CareerEventKind::Partnership,
        "funding_round" => CareerEventKind::FundingRound,
        "speaking" => CareerEventKind::Speaking,
        _ => CareerEventKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(body: &str) -> RedactedThread {
        RedactedThread {
            thread_id: "t1".into(),
            subject: "Congratulations".into(),
            body_redacted: body.to_string(),
            latest_at_unix: 1_700_000_000,
        }
    }

    #[test]
    fn parses_valid_promotion_event() {
        let user = UserId::new();
        let raw = r#"[{"kind":"promotion","title":"Promoted to Staff Eng","org":"REDACTED","confidence":0.92}]"#;
        let events = parse_extraction(user, &thread("body"), raw);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0].kind, CareerEventKind::Promotion));
        assert!((events[0].confidence - 0.92).abs() < 0.01);
    }

    #[test]
    fn low_confidence_events_filtered() {
        let user = UserId::new();
        let raw = r#"[{"kind":"award","title":"Best Employee","org":"REDACTED","confidence":0.3}]"#;
        let events = parse_extraction(user, &thread("body"), raw);
        assert!(events.is_empty());
    }

    #[test]
    fn empty_json_array_produces_no_events() {
        let events = parse_extraction(UserId::new(), &thread("body"), "[]");
        assert!(events.is_empty());
    }

    #[test]
    fn malformed_json_produces_no_events() {
        let events = parse_extraction(UserId::new(), &thread("body"), "not json");
        assert!(events.is_empty());
    }
}
