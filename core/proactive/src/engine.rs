//! Proactive reasoning engine.
//!
//! This is the "think for the user" core. Every hour (triggered by the Go
//! worker calling `POST /v1/proactive/tick`), the engine:
//!
//!  1. Renders the account's MMM to a compact string.
//!  2. Sends it to the LLM with the prompt: "What should this person do
//!     right now to strengthen their relationships and grow?"
//!  3. Parses the structured response into typed `ProactiveSuggestion`s.
//!  4. Stores them in Postgres; the mobile app polls or receives push.
//!
//! ## Cost discipline
//!
//! One tick per user per hour. The rendered MMM is ≤ 2 000 tokens. The LLM
//! is asked for ≤ 3 suggestions. Total: ~2 500 tokens in + ~400 out per tick
//! per user. At Groq Llama-3.3 70B rates (~$0.00059/1K in), this is
//! ~$0.0018/user/hour or $1.30/user/month — well within the cost envelope
//! defined in `docs/06-cost-budgets.md`.
//!
//! ## Prompt architecture
//!
//! The prompt is system + MMM context + task instruction. The LLM returns
//! a JSON array of suggestions. Parse failures fall back to a rule-based
//! set derived directly from the MMM (pending replies sorted by urgency).

use async_trait::async_trait;

use mezaam_mailmap::types::AccountId;

use crate::types::{ProactiveSuggestion, SuggestionId, SuggestionKind, SuggestionStatus};
use mezaam_mailmap::{render, MailMemoryMap};
use mezaam_proto::UserId;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("llm error: {0}")]
    Llm(String),
}

/// Minimal LLM interface (same contract as growth::GrowthLlm).
#[async_trait]
pub trait ProactiveLlm: Send + Sync {
    async fn complete(&self, system: &str, user: &str) -> Result<String, EngineError>;
}

const SYSTEM_PROMPT: &str = "\
You are a personal AI assistant managing someone's inbox. \
Given their Mail Memory Map below, identify the 1-3 most important actions \
they should take RIGHT NOW to strengthen their relationships and grow. \
Be specific. Be warm. Never cite metrics or time gaps coldly. \
Return ONLY a JSON array, no prose. Each item: \
{\"kind\":\"draft_reply|draft_follow_up|draft_reconnect|draft_outreach|growth_nudge\",\
\"thread_id\":\"...\",\"subject_summary\":\"...\",\"counterparty_label\":\"...\",\
\"contact_id\":\"...\",\"contact_label\":\"...\",\"days_since_sent\":0,\
\"days_since_last_contact\":0,\"suggested_topic\":\"...\",\
\"action_label\":\"...\",\"dimension\":\"...\",\
\"reason\":\"...\",\"rationale\":\"one sentence, warm\",\"confidence\":0.0}. \
Omit unused fields. Return [] if nothing is needed.";

/// Run one proactive reasoning tick for a single account.
pub async fn tick(
    user_id: UserId,
    account_id: AccountId,
    map: &MailMemoryMap,
    llm: &dyn ProactiveLlm,
    now_unix: i64,
) -> Vec<ProactiveSuggestion> {
    let mmm_text = render(map, now_unix);
    let raw = match llm.complete(SYSTEM_PROMPT, &mmm_text).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("proactive tick LLM error for user {user_id}: {e}");
            return fallback_suggestions(user_id, account_id, map, now_unix);
        }
    };

    let parsed = parse_suggestions(user_id, account_id, &raw, now_unix);
    if parsed.is_empty() {
        fallback_suggestions(user_id, account_id, map, now_unix)
    } else {
        parsed
    }
}

fn parse_suggestions(
    user_id: UserId,
    account_id: AccountId,
    raw: &str,
    now_unix: i64,
) -> Vec<ProactiveSuggestion> {
    let items: Vec<serde_json::Value> = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => return vec![],
    };

    items
        .iter()
        .take(3)
        .filter_map(|item| {
            let kind_str = item["kind"].as_str()?;
            let rationale = item["rationale"].as_str().unwrap_or("").to_string();
            let confidence = item["confidence"].as_f64().unwrap_or(0.7) as f32;

            let kind = match kind_str {
                "draft_reply" => SuggestionKind::DraftReply {
                    thread_id: item["thread_id"].as_str().unwrap_or("").into(),
                    subject_summary: item["subject_summary"].as_str().unwrap_or("").into(),
                    counterparty_label: item["counterparty_label"].as_str().unwrap_or("").into(),
                },
                "draft_follow_up" => SuggestionKind::DraftFollowUp {
                    thread_id: item["thread_id"].as_str().unwrap_or("").into(),
                    subject_summary: item["subject_summary"].as_str().unwrap_or("").into(),
                    counterparty_label: item["counterparty_label"].as_str().unwrap_or("").into(),
                    days_since_sent: item["days_since_sent"].as_u64().unwrap_or(0) as u32,
                },
                "draft_reconnect" => SuggestionKind::DraftReconnect {
                    contact_id: item["contact_id"].as_str().unwrap_or("").into(),
                    contact_label: item["contact_label"].as_str().unwrap_or("").into(),
                    days_since_last_contact: item["days_since_last_contact"]
                        .as_u64()
                        .unwrap_or(0) as u32,
                    suggested_topic: item["suggested_topic"].as_str().unwrap_or("").into(),
                },
                "draft_outreach" => SuggestionKind::DraftOutreach {
                    contact_label: item["contact_label"].as_str().unwrap_or("").into(),
                    reason: item["reason"].as_str().unwrap_or("").into(),
                },
                "growth_nudge" => SuggestionKind::GrowthNudge {
                    action_label: item["action_label"].as_str().unwrap_or("").into(),
                    dimension: item["dimension"].as_str().unwrap_or("career").into(),
                },
                _ => return None,
            };

            Some(ProactiveSuggestion {
                id: SuggestionId::new(),
                user_id,
                account_id,
                kind,
                rationale,
                confidence,
                status: SuggestionStatus::Pending,
                generated_at_unix: now_unix,
            })
        })
        .collect()
}

/// Rule-based fallback: if the LLM fails, derive suggestions directly from
/// the MMM — highest-urgency pending reply, oldest follow-up, coldest contact.
fn fallback_suggestions(
    user_id: UserId,
    account_id: AccountId,
    map: &MailMemoryMap,
    now_unix: i64,
) -> Vec<ProactiveSuggestion> {
    let mut out = Vec::new();

    // Most urgent pending reply.
    if let Some(t) = map.pending_replies.first() {
        out.push(ProactiveSuggestion {
            id: SuggestionId::new(),
            user_id,
            account_id,
            kind: SuggestionKind::DraftReply {
                thread_id: t.thread_id.clone(),
                subject_summary: t.subject_summary.clone(),
                counterparty_label: t
                    .counterparty_label
                    .clone()
                    .unwrap_or_else(|| t.from_domain.clone()),
            },
            rationale: format!(
                "{} is waiting to hear from you.",
                t.counterparty_label
                    .as_deref()
                    .unwrap_or(&t.from_domain)
            ),
            confidence: 0.9,
            status: SuggestionStatus::Pending,
            generated_at_unix: now_unix,
        });
    }

    // Oldest follow-up.
    if let Some(f) = map.follow_ups.first() {
        out.push(ProactiveSuggestion {
            id: SuggestionId::new(),
            user_id,
            account_id,
            kind: SuggestionKind::DraftFollowUp {
                thread_id: f.thread_id.clone(),
                subject_summary: f.subject_summary.clone(),
                counterparty_label: f
                    .counterparty_label
                    .clone()
                    .unwrap_or_else(|| f.from_domain.clone()),
                days_since_sent: f.days_since_sent,
            },
            rationale: format!(
                "It might be a good time to check back in with {}.",
                f.counterparty_label
                    .as_deref()
                    .unwrap_or(&f.from_domain)
            ),
            confidence: 0.75,
            status: SuggestionStatus::Pending,
            generated_at_unix: now_unix,
        });
    }

    // Coldest dormant contact.
    if let Some(c) = map.cold_contacts.first() {
        out.push(ProactiveSuggestion {
            id: SuggestionId::new(),
            user_id,
            account_id,
            kind: SuggestionKind::DraftReconnect {
                contact_id: c.contact_id.clone(),
                contact_label: c.label.clone(),
                days_since_last_contact: c.days_since_last_contact,
                suggested_topic: c
                    .last_topic
                    .clone()
                    .unwrap_or_else(|| "catching up".into()),
            },
            rationale: format!("It's been a while since you've connected with {}.", c.label),
            confidence: 0.6,
            status: SuggestionStatus::Pending,
            generated_at_unix: now_unix,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_mailmap::{
        types::{InboxHealth, MailMemoryMap, PendingThread, Urgency},
        AccountId,
    };

    struct EchoLlm;

    #[async_trait]
    impl ProactiveLlm for EchoLlm {
        async fn complete(&self, _sys: &str, _user: &str) -> Result<String, EngineError> {
            Ok(r#"[{"kind":"draft_reply","thread_id":"t1","subject_summary":"Q2 proposal","counterparty_label":"Acme Corp","rationale":"Acme Corp is waiting to hear from you.","confidence":0.92}]"#.into())
        }
    }

    struct FailingLlm;

    #[async_trait]
    impl ProactiveLlm for FailingLlm {
        async fn complete(&self, _sys: &str, _user: &str) -> Result<String, EngineError> {
            Err(EngineError::Llm("network error".into()))
        }
    }

    fn map_with_pending(user_id: UserId, account_id: AccountId) -> MailMemoryMap {
        MailMemoryMap {
            user_id,
            account_id,
            account_label: "work".into(),
            pending_replies: vec![PendingThread {
                thread_id: "t1".into(),
                subject_summary: "Q2 proposal".into(),
                from_domain: "acme.com".into(),
                counterparty_label: Some("Acme Corp".into()),
                days_waiting: 3,
                urgency: Urgency::Medium,
            }],
            follow_ups: vec![],
            warm_contacts: vec![],
            cold_contacts: vec![],
            career_signals: vec![],
            health: InboxHealth {
                pending_reply_count: 1,
                follow_up_count: 0,
                cold_relationship_count: 0,
                reply_rate_pct: None,
            },
            refreshed_at_unix: 0,
        }
    }

    #[tokio::test]
    async fn llm_suggestion_parsed() {
        let uid = UserId::new();
        let aid = AccountId::new();
        let map = map_with_pending(uid, aid);
        let suggestions = tick(uid, aid, &map, &EchoLlm, 0).await;
        assert_eq!(suggestions.len(), 1);
        assert!(matches!(suggestions[0].kind, SuggestionKind::DraftReply { .. }));
        assert!((suggestions[0].confidence - 0.92).abs() < 0.01);
    }

    #[tokio::test]
    async fn fallback_on_llm_error() {
        let uid = UserId::new();
        let aid = AccountId::new();
        let map = map_with_pending(uid, aid);
        let suggestions = tick(uid, aid, &map, &FailingLlm, 0).await;
        assert!(!suggestions.is_empty(), "fallback should still produce a suggestion");
        assert!(matches!(suggestions[0].kind, SuggestionKind::DraftReply { .. }));
    }
}
