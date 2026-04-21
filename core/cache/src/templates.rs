//! L4 — template cache.
//!
//! Deterministic templates with slots filled from the memory graph. No LLM
//! call is made for templated responses — which is what makes this layer
//! effectively free. Used for wake/command acknowledgements, onboarding
//! beats, and (in M4) nudges and outreach drafts.
//!
//! Emotion-framed, metric-free copy (see `docs/04-psychology.md`). Copy
//! changes go through code review like any other user-facing string.

use mezaam_proto::{Intent, LayerHit, TurnResponse};

/// A template match for a given intent / input.
#[derive(Debug, Clone)]
pub struct TemplateMatch {
    pub response: TurnResponse,
}

pub trait L4Templates: Send + Sync {
    /// Return a canned response for wake/command/meta intents where possible.
    fn lookup(&self, intent: Intent, normalized_text: &str) -> Option<TemplateMatch>;
}

/// The built-in set of templates. Intentionally small — the ladder prefers
/// L1/L2/L3 hits for flexibility; L4 exists for the deterministic cases.
#[derive(Debug, Default, Clone, Copy)]
pub struct StaticTemplates;

impl L4Templates for StaticTemplates {
    fn lookup(&self, intent: Intent, normalized_text: &str) -> Option<TemplateMatch> {
        let t = normalized_text.trim().to_lowercase();

        match intent {
            Intent::Wake => Some(canned("mm, I'm here.")),
            Intent::Command => {
                if t.contains("forget the last") {
                    Some(canned("okay — gone."))
                } else if t.starts_with("forget that") {
                    Some(canned("gone."))
                } else if t.starts_with("stop") || t.starts_with("pause") {
                    Some(canned("okay."))
                } else if t.starts_with("mute") {
                    Some(canned("going quiet."))
                } else {
                    None
                }
            }
            Intent::Meta => {
                if t.contains("what can you do") {
                    Some(canned(
                        "I stay close to the people you love. I remember what matters and help you keep in touch.",
                    ))
                } else if t.contains("who are you") || t.contains("what are you") {
                    Some(canned("I'm Meza."))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

fn canned(text: &str) -> TemplateMatch {
    TemplateMatch {
        response: TurnResponse {
            text: text.to_string(),
            layer_hit: LayerHit::L4Template,
            cost_usd: 0.0,
            tokens: None,
            provider: None,
            // Templates are memory-agnostic — no version stamp; the
            // companion stamps the current version onto the response at
            // assembly time when it's available.
            memory_version: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_has_template() {
        let t = StaticTemplates;
        assert!(t.lookup(Intent::Wake, "hey meza").is_some());
    }

    #[test]
    fn forget_templates_are_emotion_framed() {
        let t = StaticTemplates;
        let m = t
            .lookup(Intent::Command, "forget the last 5 minutes")
            .unwrap();
        // Copy must not cite metrics or shame the user — see docs/04-psychology.md.
        let lower = m.response.text.to_lowercase();
        assert!(!lower.contains("streak"));
        assert!(!lower.contains("you haven't"));
        assert!(!lower.contains("it's been"));
    }

    #[test]
    fn meta_has_template() {
        let t = StaticTemplates;
        assert!(t.lookup(Intent::Meta, "what can you do").is_some());
    }

    #[test]
    fn unknown_returns_none() {
        let t = StaticTemplates;
        assert!(t.lookup(Intent::Unknown, "asdf").is_none());
    }

    #[test]
    fn template_cost_is_zero() {
        let t = StaticTemplates;
        let m = t.lookup(Intent::Wake, "hey meza").unwrap();
        assert!(m.response.cost_usd.abs() < f64::EPSILON);
        assert!(m.response.tokens.is_none());
        assert!(m.response.provider.is_none());
        assert_eq!(m.response.layer_hit, LayerHit::L4Template);
    }
}
