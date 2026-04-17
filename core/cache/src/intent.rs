//! L0 — intent classifier.
//!
//! In production this is a distilled BERT-tiny fine-tuned on ~5k labeled
//! intents (see `docs/02-cache-architecture.md`). For M1 we ship a
//! rule-based classifier so the router can be wired end-to-end immediately,
//! and we swap in the BERT model behind the same trait once it's trained.
//!
//! Latency budget: <10ms p95 (see `tools/budgets.toml`).

use mezaam_proto::Intent;

/// Classifies a piece of normalized text into an [`Intent`].
///
/// Implementations should be CPU-cheap (<10ms) and must NOT call any LLM.
pub trait IntentClassifier: Send + Sync {
    fn classify(&self, text: &str) -> Intent;
}

/// Rule-based L0 classifier. Good enough to wire the router end-to-end; the
/// BERT classifier will replace this behind the trait later in M1.
#[derive(Debug, Default, Clone, Copy)]
pub struct RuleBasedClassifier;

impl IntentClassifier for RuleBasedClassifier {
    fn classify(&self, text: &str) -> Intent {
        let t = text.trim().to_lowercase();

        // Wake words.
        if matches!(t.as_str(), "hey meza" | "meza" | "hi meza" | "hello meza") {
            return Intent::Wake;
        }

        // Commands — deterministic verbs. "forget" is first-class per
        // docs/04-psychology.md.
        if t.starts_with("meza, forget")
            || t.starts_with("forget that")
            || t.starts_with("forget the last")
            || t.starts_with("stop")
            || t.starts_with("pause")
            || t.starts_with("mute")
        {
            return Intent::Command;
        }

        // Outreach intents.
        if contains_any(
            &t,
            &[
                "tell ",
                "let ",
                "send a voice note to",
                "message ",
                "text ",
                "invite ",
                "reach out to",
            ],
        ) {
            return Intent::Outreach;
        }

        // Memory queries.
        if contains_any(
            &t,
            &[
                "remember when",
                "what did i say",
                "who did i ",
                "when did i",
                "how long since",
                "remind me about",
            ],
        ) {
            return Intent::MemoryQuery;
        }

        // Emotional markers — highly imperfect; BERT classifier will be much
        // better. Bias toward false positives here because emotional turns are
        // never cached (safer).
        if contains_any(
            &t,
            &[
                "i miss",
                "i'm sad",
                "im sad",
                "i feel ",
                "i am feeling",
                "i'm anxious",
                "i'm scared",
                "im lonely",
                "i'm lonely",
                "i can't",
                "i cant stop",
                "i'm angry",
            ],
        ) {
            return Intent::Emotional;
        }

        // Meta.
        if contains_any(
            &t,
            &[
                "what can you do",
                "who are you",
                "what are you",
                "how do you work",
                "what is mezaam",
            ],
        ) {
            return Intent::Meta;
        }

        // Small-talk greetings & pleasantries (safe for L2).
        if matches!(
            t.as_str(),
            "hi" | "hello"
                | "hey"
                | "good morning"
                | "good evening"
                | "good night"
                | "how are you"
                | "how are you doing"
                | "thanks"
                | "thank you"
                | "ok"
                | "okay"
        ) {
            return Intent::Smalltalk;
        }

        Intent::Unknown
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_words() {
        let c = RuleBasedClassifier;
        assert_eq!(c.classify("hey meza"), Intent::Wake);
        assert_eq!(c.classify("Meza"), Intent::Wake);
    }

    #[test]
    fn forget_is_command() {
        let c = RuleBasedClassifier;
        assert_eq!(
            c.classify("Meza, forget the last 5 minutes"),
            Intent::Command
        );
        assert_eq!(c.classify("forget that"), Intent::Command);
    }

    #[test]
    fn outreach_detected() {
        let c = RuleBasedClassifier;
        assert_eq!(c.classify("tell Kemi I miss her"), Intent::Outreach);
        assert_eq!(c.classify("send a voice note to Dad"), Intent::Outreach);
    }

    #[test]
    fn emotional_never_cached() {
        let c = RuleBasedClassifier;
        let i = c.classify("I miss my grandmother so much");
        assert_eq!(i, Intent::Emotional);
        assert!(!i.cacheable(), "emotional turns must not be cached");
    }

    #[test]
    fn smalltalk_l2_eligible() {
        let c = RuleBasedClassifier;
        assert!(c.classify("hi").l2_eligible());
        assert!(c.classify("how are you").l2_eligible());
    }

    #[test]
    fn meta_l2_eligible() {
        let c = RuleBasedClassifier;
        assert!(c.classify("what can you do").l2_eligible());
    }
}
