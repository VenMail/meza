//! LLM-powered soul inference from email patterns.
//!
//! The builder analyses a batch of thread signals — both outbound and inbound
//! — and asks the LLM to construct a `SoulProfile`. It runs once on first
//! scan (≥ 30 threads) and again every 14 days or 200 new threads.
//!
//! ## Prompt design
//!
//! The LLM receives a structured summary of email patterns (NOT raw bodies):
//! - Outbound subjects and recipient domains, grouped by theme
//! - Inbound subjects and sender domains, grouped by theme
//! - Contact frequency table (domain → count, direction)
//!
//! The output is a structured JSON `SoulProfile` that the caller persists.
//!
//! ## Cost
//!
//! One soul inference call per user per 14 days, using ~3 000 tokens in
//! + ~800 out. At Groq Llama-3.3 70B rates: ~$0.002/refresh. Negligible.

use async_trait::async_trait;

use crate::soul::{
    CommunicationStyle, CommunicationTheme, ContactDirection, IdentitySummary, RelationshipSummary,
    RelationshipType, ResponseSpeed, SoulProfile,
};
use crate::types::AccountId;
use mezaam_proto::UserId;

#[derive(Debug, thiserror::Error)]
pub enum SoulBuilderError {
    #[error("llm error: {0}")]
    Llm(String),
    #[error("parse error: {0}")]
    Parse(String),
}

/// Minimal LLM interface for soul inference.
#[async_trait]
pub trait SoulLlm: Send + Sync {
    async fn infer(&self, prompt: &str) -> Result<String, SoulBuilderError>;
}

/// A thread's signals for soul inference (no raw bodies).
#[derive(Debug, Clone)]
pub struct ThreadSignal {
    /// Subject line (already redacted).
    pub subject: String,
    /// Primary counterparty domain.
    pub counterparty_domain: String,
    /// Direction from the user's perspective.
    pub is_outbound: bool,
    /// Unix seconds.
    pub sent_at_unix: i64,
    /// Seconds until the user (or counterparty) replied. None if no reply.
    pub reply_latency_secs: Option<u64>,
}

/// A contact's aggregate signals for soul inference.
#[derive(Debug, Clone)]
pub struct ContactSignal {
    pub contact_id: String,
    pub label: String,
    pub outbound_count: u32,
    pub inbound_count: u32,
    pub subject_samples: Vec<String>, // ≤ 5 de-identified subjects
    pub closeness: f32,
}

/// Build the LLM prompt from thread + contact signals.
pub fn build_prompt(signals: &[ThreadSignal], contacts: &[ContactSignal]) -> String {
    let outbound: Vec<_> = signals.iter().filter(|s| s.is_outbound).collect();
    let inbound: Vec<_> = signals.iter().filter(|s| !s.is_outbound).collect();

    // Compute median reply latency for response speed inference.
    let mut latencies: Vec<u64> = signals
        .iter()
        .filter_map(|s| s.reply_latency_secs)
        .collect();
    latencies.sort_unstable();
    let median_reply_hrs = if latencies.is_empty() {
        None
    } else {
        Some(latencies[latencies.len() / 2] / 3600)
    };

    let outbound_subjects: Vec<_> = outbound
        .iter()
        .take(30)
        .map(|s| format!("  - [{}] {}", s.counterparty_domain, s.subject))
        .collect();

    let inbound_subjects: Vec<_> = inbound
        .iter()
        .take(30)
        .map(|s| format!("  - [{}] {}", s.counterparty_domain, s.subject))
        .collect();

    let contact_table: Vec<_> = contacts
        .iter()
        .take(20)
        .map(|c| {
            let dir = if c.outbound_count > c.inbound_count * 2 {
                "mostly-outbound"
            } else if c.inbound_count > c.outbound_count * 2 {
                "mostly-inbound"
            } else {
                "mutual"
            };
            format!(
                "  - {} | out:{} in:{} | {} | samples: {}",
                c.label,
                c.outbound_count,
                c.inbound_count,
                dir,
                c.subject_samples.join("; ")
            )
        })
        .collect();

    let latency_line = median_reply_hrs
        .map(|h| format!("Median reply latency: {}h", h))
        .unwrap_or_else(|| "Median reply latency: unknown".into());

    format!(
        r#"You are analysing someone's email patterns to build their professional soul profile.
All subjects are PII-redacted. Do not invent specifics not supported by the data.
Return ONLY valid JSON matching the schema below. No prose.

--- DATA ---
{latency_line}
Total outbound: {out_count} | Total inbound: {in_count}

OUTBOUND subjects (emails they initiated):
{outbound_subjects}

INBOUND subjects (emails they received):
{inbound_subjects}

CONTACT FREQUENCY TABLE:
{contact_table}

--- SCHEMA ---
{{
  "identity": {{
    "role_hint": "one sentence, e.g. 'Founder at a B2B SaaS startup'",
    "industry_hint": "e.g. 'Enterprise software'",
    "communication_style": "terse|conversational|formal|unknown",
    "response_speed": "quick|moderate|deliberate|unknown",
    "signature_phrase": null
  }},
  "outreach_patterns": [
    {{"label": "...", "fraction": 0.0, "examples": ["subject1", "subject2"]}}
  ],
  "inbound_patterns": [
    {{"label": "...", "fraction": 0.0, "examples": ["subject1"]}}
  ],
  "relationships": [
    {{
      "contact_id": "...",
      "contact_label": "...",
      "relationship_type": "client|investor|mentor|mentee|collaborator|colleague|vendor|recruiter|community|friend|key_contact|other",
      "direction": "mostly_outbound|mostly_inbound|mutual",
      "recurring_topics": ["topic1", "topic2"],
      "closeness": 0.0,
      "characterisation": "one sentence"
    }}
  ]
}}"#,
        latency_line = latency_line,
        out_count = outbound.len(),
        in_count = inbound.len(),
        outbound_subjects = outbound_subjects.join("\n"),
        inbound_subjects = inbound_subjects.join("\n"),
        contact_table = contact_table.join("\n"),
    )
}

/// Run soul inference from thread + contact signals.
pub async fn infer(
    user_id: UserId,
    account_id: AccountId,
    signals: &[ThreadSignal],
    contacts: &[ContactSignal],
    llm: &dyn SoulLlm,
    now_unix: i64,
    previous_version: u32,
) -> Result<SoulProfile, SoulBuilderError> {
    if signals.len() < 10 {
        return Err(SoulBuilderError::Parse(
            "need ≥ 10 thread signals for soul inference".into(),
        ));
    }

    let prompt = build_prompt(signals, contacts);
    let raw = llm.infer(&prompt).await?;
    parse_soul(
        user_id,
        account_id,
        contacts,
        &raw,
        now_unix,
        previous_version + 1,
    )
}

fn parse_soul(
    user_id: UserId,
    account_id: AccountId,
    contacts: &[ContactSignal],
    raw: &str,
    now_unix: i64,
    version: u32,
) -> Result<SoulProfile, SoulBuilderError> {
    // Strip markdown fences if the LLM wrapped the JSON.
    let json_str = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    let v: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| SoulBuilderError::Parse(e.to_string()))?;

    let identity = parse_identity(&v["identity"]);
    let outreach_patterns = parse_themes(&v["outreach_patterns"]);
    let inbound_patterns = parse_themes(&v["inbound_patterns"]);
    let relationships = parse_relationships(&v["relationships"], contacts);

    Ok(SoulProfile {
        user_id,
        account_id,
        identity,
        outreach_patterns,
        inbound_patterns,
        relationships,
        version,
        refreshed_at_unix: now_unix,
    })
}

fn parse_identity(v: &serde_json::Value) -> IdentitySummary {
    IdentitySummary {
        role_hint: v["role_hint"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        industry_hint: v["industry_hint"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        communication_style: match v["communication_style"].as_str() {
            Some("terse") => CommunicationStyle::Terse,
            Some("formal") => CommunicationStyle::Formal,
            Some("conversational") => CommunicationStyle::Conversational,
            _ => CommunicationStyle::Unknown,
        },
        response_speed: match v["response_speed"].as_str() {
            Some("quick") => ResponseSpeed::Quick,
            Some("moderate") => ResponseSpeed::Moderate,
            Some("deliberate") => ResponseSpeed::Deliberate,
            _ => ResponseSpeed::Unknown,
        },
        signature_phrase: v["signature_phrase"]
            .as_str()
            .filter(|s| !s.is_empty() && *s != "null")
            .map(str::to_string),
    }
}

fn parse_themes(v: &serde_json::Value) -> Vec<CommunicationTheme> {
    let arr = match v.as_array() {
        Some(a) => a,
        None => return vec![],
    };
    arr.iter()
        .filter_map(|item| {
            let label = item["label"].as_str()?.to_string();
            let fraction = item["fraction"].as_f64().unwrap_or(0.0) as f32;
            let examples = item["examples"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Some(CommunicationTheme {
                label,
                fraction,
                examples,
            })
        })
        .collect()
}

fn parse_relationships(
    v: &serde_json::Value,
    contacts: &[ContactSignal],
) -> Vec<RelationshipSummary> {
    let arr = match v.as_array() {
        Some(a) => a,
        None => return vec![],
    };
    arr.iter()
        .filter_map(|item| {
            let contact_id = item["contact_id"].as_str().unwrap_or("").to_string();
            let contact_label = item["contact_label"].as_str()?.to_string();

            // Look up closeness from the contact signals; fall back to LLM value.
            let closeness = contacts
                .iter()
                .find(|c| c.contact_id == contact_id)
                .map(|c| c.closeness)
                .unwrap_or_else(|| item["closeness"].as_f64().unwrap_or(0.3) as f32);

            let relationship_type = match item["relationship_type"].as_str() {
                Some("client") => RelationshipType::Client,
                Some("investor") => RelationshipType::Investor,
                Some("mentor") => RelationshipType::Mentor,
                Some("mentee") => RelationshipType::Mentee,
                Some("collaborator") => RelationshipType::Collaborator,
                Some("colleague") => RelationshipType::Colleague,
                Some("vendor") => RelationshipType::Vendor,
                Some("recruiter") => RelationshipType::Recruiter,
                Some("community") => RelationshipType::Community,
                Some("friend") => RelationshipType::Friend,
                Some("key_contact") => RelationshipType::KeyContact,
                _ => RelationshipType::Other,
            };

            let direction = match item["direction"].as_str() {
                Some("mostly_outbound") => ContactDirection::MostlyOutbound,
                Some("mostly_inbound") => ContactDirection::MostlyInbound,
                _ => ContactDirection::Mutual,
            };

            let recurring_topics = item["recurring_topics"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();

            let characterisation = item["characterisation"].as_str().unwrap_or("").to_string();

            Some(RelationshipSummary {
                contact_id,
                contact_label,
                relationship_type,
                direction,
                recurring_topics,
                closeness,
                characterisation,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeLlm(String);

    #[async_trait]
    impl SoulLlm for FakeLlm {
        async fn infer(&self, _prompt: &str) -> Result<String, SoulBuilderError> {
            Ok(self.0.clone())
        }
    }

    fn sample_signals(n: usize) -> Vec<ThreadSignal> {
        (0..n)
            .map(|i| ThreadSignal {
                subject: format!("Partnership proposal {i}"),
                counterparty_domain: "bigco.com".into(),
                is_outbound: i % 3 != 0,
                sent_at_unix: 0,
                reply_latency_secs: Some(3600 * 6),
            })
            .collect()
    }

    fn sample_contacts() -> Vec<ContactSignal> {
        vec![ContactSignal {
            contact_id: "c1".into(),
            label: "investor@vc.com".into(),
            outbound_count: 8,
            inbound_count: 3,
            subject_samples: vec!["Monthly update".into()],
            closeness: 0.72,
        }]
    }

    #[tokio::test]
    async fn infer_parses_valid_json() {
        let json = r#"{
            "identity": {"role_hint": "Founder at B2B SaaS", "industry_hint": "Enterprise software",
                         "communication_style": "conversational", "response_speed": "quick", "signature_phrase": null},
            "outreach_patterns": [{"label": "Partnership proposals", "fraction": 0.4, "examples": ["Intro: X x Y"]}],
            "inbound_patterns": [{"label": "Job referrals", "fraction": 0.35, "examples": ["Can you intro me"]}],
            "relationships": [{"contact_id": "c1", "contact_label": "investor@vc.com",
                               "relationship_type": "investor", "direction": "mostly_outbound",
                               "recurring_topics": ["metrics"], "closeness": 0.5,
                               "characterisation": "Your lead investor."}]
        }"#;

        let soul = infer(
            UserId::new(),
            AccountId::new(),
            &sample_signals(15),
            &sample_contacts(),
            &FakeLlm(json.into()),
            0,
            0,
        )
        .await
        .unwrap();

        assert_eq!(
            soul.identity.role_hint.as_deref(),
            Some("Founder at B2B SaaS")
        );
        assert_eq!(soul.outreach_patterns.len(), 1);
        assert_eq!(
            soul.relationships[0].relationship_type,
            RelationshipType::Investor
        );
        // Closeness from contacts slice (0.72), not LLM value (0.5).
        assert!((soul.relationships[0].closeness - 0.72).abs() < 0.01);
        assert_eq!(soul.version, 1);
    }

    #[tokio::test]
    async fn rejects_too_few_signals() {
        let result = infer(
            UserId::new(),
            AccountId::new(),
            &sample_signals(5),
            &[],
            &FakeLlm("{}".into()),
            0,
            0,
        )
        .await;
        assert!(result.is_err());
    }

    #[test]
    fn prompt_contains_key_sections() {
        let prompt = build_prompt(&sample_signals(20), &sample_contacts());
        assert!(prompt.contains("OUTBOUND subjects"));
        assert!(prompt.contains("INBOUND subjects"));
        assert!(prompt.contains("CONTACT FREQUENCY TABLE"));
        assert!(prompt.contains("relationship_type"));
    }
}
