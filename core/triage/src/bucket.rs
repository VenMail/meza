//! The triage bucket taxonomy.
//!
//! Seven buckets, chosen to be *speakable*. A voice UI can't present
//! 40 Gmail-style nested labels — it has to pick words the user can
//! answer to ("play my loved ones", "skip commerce"). We kept the set
//! small enough that the companion can read a digest in one breath.

use serde::{Deserialize, Serialize};

/// The seven triage buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bucket {
    /// Inner circle — family, partners, closest friends. The companion
    /// will always surface these by name.
    LovedOnes,
    /// Known warm contacts (colleagues, extended friends, recurring
    /// counterparties). One step below LovedOnes.
    Personal,
    /// Transactional "you care about this" mail — receipts, 2FA codes,
    /// calendar invites from real humans at work, legal/tax. Content
    /// heuristics decide; human senders without a relationship but with
    /// DMARC-passing domain and non-bulk headers land here.
    Important,
    /// Commerce-adjacent — order confirmations, shipping, banking
    /// statements. Frequent enough to get its own bucket so it doesn't
    /// drown out Important.
    Commerce,
    /// Newsletters and subscriptions the user chose to receive.
    /// Distinct from Promo because the user *opted in*.
    Newsletter,
    /// Cold marketing, sales outreach, unsolicited promos.
    Promo,
    /// Everything else — list-bulk with no identifiable purpose,
    /// low-signal automated mail. The default bucket for "don't bother
    /// me".
    Noise,
}

impl Bucket {
    /// Human-readable label for UI + voice.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::LovedOnes => "Loved ones",
            Self::Personal => "Personal",
            Self::Important => "Important",
            Self::Commerce => "Commerce",
            Self::Newsletter => "Newsletters",
            Self::Promo => "Promos",
            Self::Noise => "Noise",
        }
    }

    /// Priority ordering (high → low) for when the voice digest reads
    /// buckets aloud. Matches what you'd actually want to hear first.
    #[must_use]
    pub fn digest_rank(self) -> u8 {
        match self {
            Self::LovedOnes => 0,
            Self::Personal => 1,
            Self::Important => 2,
            Self::Commerce => 3,
            Self::Newsletter => 4,
            Self::Promo => 5,
            Self::Noise => 6,
        }
    }
}

/// Orthogonal to bucket — "how urgently does the user need to act".
/// Ordered so that `Low < Medium < High` — the voice digest sorts
/// people by urgency-desc, which relies on this derive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    /// Explicit deadline, loved-one reply pending, or time-sensitive
    /// commerce (order that needs confirming today).
    High,
    /// Default for Important + Personal without explicit urgency cues.
    Medium,
    /// Default for Commerce / Newsletter / Promo / Noise.
    Low,
}

/// How confident the classifier is in the bucket assignment. The
/// ingest pipeline uses this to decide whether to send the message to
/// the LLM fallback pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Rule or relationship layer fired with a definitive signal.
    High,
    /// Weak rule match — usable, but the LLM would probably do better.
    Medium,
    /// No rule fired. The ingest pipeline MUST send this message to
    /// the LLM batch before showing it to the user.
    NeedsLlm,
}

/// Final triage verdict for one message. Carries its own "why" so the
/// UI can let the user ask "why did this go here?".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verdict {
    pub bucket: Bucket,
    pub urgency: Urgency,
    pub confidence: Confidence,
    /// One short English sentence the UI can expose verbatim. Not a
    /// stack trace — a human explanation. ("Inner-circle sender.",
    /// "List-Unsubscribe header + bulk precedence.", "LLM flagged as
    /// transactional receipt.")
    pub reasoning: String,
    /// If the sender matched a known person, their `PersonId`.
    pub person_id: Option<String>,
    /// Optional draft reply hint — populated only by the LLM pass when
    /// it thinks a response is warranted. The user always approves
    /// before anything is sent.
    pub suggested_reply: Option<String>,
}

impl Verdict {
    #[must_use]
    pub fn noise() -> Self {
        Self {
            bucket: Bucket::Noise,
            urgency: Urgency::Low,
            confidence: Confidence::Medium,
            reasoning: "no signals matched; routed to Noise".into(),
            person_id: None,
            suggested_reply: None,
        }
    }
}
