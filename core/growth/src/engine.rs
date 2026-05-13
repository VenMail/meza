//! Growth recommendation engine.
//!
//! Synthesises career timeline + social presence + persona tier into a daily
//! `GrowthRecommendation`. The engine calls the router's L5/L6 LLM path
//! (same provider pool as conversational turns) and is therefore subject to
//! the same cost-ladder discipline: the recommendation is never cached at L2
//! (cross-user) because it is inherently personal.
//!
//! Public-figure handling: a `PublicFigure` persona receives visibility-
//! and network-oriented actions. A `Private` persona receives career- and
//! skill-oriented actions. An `EmergingPublic` persona gets a blend.

use async_trait::async_trait;

use crate::types::{
    CareerEvent, GrowthAction, GrowthDimension, GrowthRecommendation, PersonaProfile, PersonaTier,
    SocialPlatformKind, SocialPresence,
};
use mezaam_proto::UserId;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("llm error: {0}")]
    Llm(String),
}

/// Minimal LLM interface used by the engine (mirrors the router's provider
/// trait but scoped to avoid a circular dependency on `mezaam-router`).
#[async_trait]
pub trait GrowthLlm: Send + Sync {
    async fn complete(&self, prompt: &str) -> Result<String, EngineError>;
}

/// Build a growth recommendation from the user's current data snapshot.
pub async fn recommend(
    user_id: UserId,
    career_events: &[CareerEvent],
    social: &SocialPresence,
    persona: &PersonaProfile,
    llm: &dyn GrowthLlm,
    now_unix: i64,
) -> Result<GrowthRecommendation, EngineError> {
    let prompt = build_prompt(career_events, social, persona);
    let raw = llm.complete(&prompt).await?;
    let actions = parse_actions(&raw, persona);
    let rationale = extract_rationale(&raw);

    Ok(GrowthRecommendation {
        user_id,
        actions,
        rationale,
        generated_at_unix: now_unix,
    })
}

fn build_prompt(
    events: &[CareerEvent],
    social: &SocialPresence,
    persona: &PersonaProfile,
) -> String {
    let recent_events: Vec<_> = {
        let mut sorted = events.to_vec();
        sorted.sort_by(|a, b| b.occurred_at_unix.cmp(&a.occurred_at_unix));
        sorted.truncate(5);
        sorted
    };

    let events_text = if recent_events.is_empty() {
        "No career events on record yet.".to_string()
    } else {
        recent_events
            .iter()
            .map(|e| format!("- {} ({}): {}", e.title, e.organisation, kind_label(e.kind)))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let active_platforms: Vec<_> = social
        .platforms
        .iter()
        .filter(|p| p.activity_level >= 1 && p.kind != SocialPlatformKind::Other)
        .map(|p| format!("{:?}", p.kind))
        .collect();
    let platforms_text = if active_platforms.is_empty() {
        "No active social platforms detected.".to_string()
    } else {
        active_platforms.join(", ")
    };

    let persona_text = match persona.tier {
        PersonaTier::Private => "Private professional (no notable public presence).",
        PersonaTier::EmergingPublic => "Emerging public voice (active on multiple platforms).",
        PersonaTier::PublicFigure => "Established public figure (Wikipedia-notable).",
    };

    format!(
        r#"You are a personal growth advisor. Based on the data below, suggest 1-3 specific, \
actionable steps the user can take TODAY to grow professionally. \
Be warm, direct, and specific — never cite metrics or time gaps. \
Return JSON: {{"actions":[{{"label":"...","dimension":"network|visibility|skill|career|business","url_hint":null}}],"rationale":"1-2 sentences"}}.

Persona: {persona_text}
Recent career events:
{events_text}
Active social platforms: {platforms_text}
"#,
    )
}

fn parse_actions(raw: &str, persona: &PersonaProfile) -> Vec<GrowthAction> {
    // Best-effort JSON parse; fall back to a default if the LLM deviated.
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) {
        if let Some(arr) = v["actions"].as_array() {
            let actions: Vec<_> = arr
                .iter()
                .filter_map(|item| {
                    let label = item["label"].as_str()?.to_string();
                    let dim = parse_dimension(item["dimension"].as_str().unwrap_or("career"));
                    let url_hint = item["url_hint"].as_str().map(str::to_string);
                    Some(GrowthAction {
                        label,
                        dimension: dim,
                        url_hint,
                    })
                })
                .collect();
            if !actions.is_empty() {
                return actions;
            }
        }
    }

    // Fallback defaults tuned to persona tier.
    default_actions(persona)
}

fn extract_rationale(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| v["rationale"].as_str().map(str::to_string))
        .unwrap_or_else(|| {
            "Based on your recent activity, now is a good time to take action.".into()
        })
}

fn default_actions(persona: &PersonaProfile) -> Vec<GrowthAction> {
    match persona.tier {
        PersonaTier::PublicFigure | PersonaTier::EmergingPublic => vec![
            GrowthAction {
                label: "Share a recent win or insight with your audience.".into(),
                dimension: GrowthDimension::Visibility,
                url_hint: None,
            },
            GrowthAction {
                label: "Reach out to one new collaborator this week.".into(),
                dimension: GrowthDimension::Network,
                url_hint: None,
            },
        ],
        PersonaTier::Private => vec![
            GrowthAction {
                label: "Identify one skill to deepen in the next 30 days.".into(),
                dimension: GrowthDimension::Skill,
                url_hint: None,
            },
            GrowthAction {
                label: "Update your professional profile to reflect recent work.".into(),
                dimension: GrowthDimension::Career,
                url_hint: None,
            },
        ],
    }
}

fn parse_dimension(s: &str) -> GrowthDimension {
    match s {
        "network" => GrowthDimension::Network,
        "visibility" => GrowthDimension::Visibility,
        "skill" => GrowthDimension::Skill,
        "business" => GrowthDimension::Business,
        _ => GrowthDimension::Career,
    }
}

fn kind_label(kind: crate::types::CareerEventKind) -> &'static str {
    use crate::types::CareerEventKind::*;
    match kind {
        JobOffer => "job offer",
        Promotion => "promotion",
        NewRole => "new role",
        ClientWin => "client win",
        ProjectLaunch => "project launch",
        Publication => "publication",
        Conference => "conference",
        Award => "award",
        Partnership => "partnership",
        FundingRound => "funding round",
        Speaking => "speaking engagement",
        Other => "career event",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{PersonaTier, SocialPresence};

    struct EchoLlm;

    #[async_trait]
    impl GrowthLlm for EchoLlm {
        async fn complete(&self, _prompt: &str) -> Result<String, EngineError> {
            Ok(r#"{"actions":[{"label":"Write a LinkedIn post about your project launch","dimension":"visibility","url_hint":null}],"rationale":"Your recent launch is worth sharing."}"#.into())
        }
    }

    fn empty_social(user_id: UserId) -> SocialPresence {
        SocialPresence {
            user_id,
            platforms: vec![],
            scanned_at_unix: 0,
        }
    }

    fn private_persona(user_id: UserId) -> PersonaProfile {
        PersonaProfile {
            user_id,
            tier: PersonaTier::Private,
            wikipedia_title: None,
            public_bio_snippet: None,
            refreshed_at_unix: 0,
        }
    }

    #[tokio::test]
    async fn recommendation_parses_llm_output() {
        let uid = UserId::new();
        let rec = recommend(
            uid,
            &[],
            &empty_social(uid),
            &private_persona(uid),
            &EchoLlm,
            0,
        )
        .await
        .unwrap();
        assert_eq!(rec.actions.len(), 1);
        assert_eq!(rec.actions[0].dimension, GrowthDimension::Visibility);
        assert!(!rec.rationale.is_empty());
    }
}
