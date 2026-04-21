//! The composer: turn raw inputs into a ranked `Digest`.
//!
//! Composition is a ranking-then-trimming pass. We build a candidate
//! list of cards (one per signal) with a priority score, sort
//! descending, and keep the top [`crate::MAX_CARDS`]. If fewer than
//! [`crate::MIN_CARDS`] candidates exist after filtering, we return
//! `None` — the digest refuses to pad itself with noise.
//!
//! The composer runs **offline** and is deterministic — the same
//! inputs always produce the same output. LLM-driven summarisation of
//! individual message bodies happens *upstream* (by the triage LLM
//! pass or the companion), and its results feed into [`DigestInputs`]
//! as short strings. This keeps this crate free of model state.

use mezaam_triage::{Bucket, Urgency, Verdict};
use serde::{Deserialize, Serialize};

use crate::{Card, CardIntent, CardKind, Digest, MAX_CARDS, MIN_CARDS};

/// Everything the composer needs to build a digest.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DigestInputs {
    /// Triage verdicts from the last window, in any order. The composer
    /// pulls the top LovedOnes + urgent replies out of this list.
    pub verdicts: Vec<EnrichedVerdict>,
    /// People the scheduler flagged as "worth reaching out to", with
    /// a short human-readable reason.
    pub people_gaps: Vec<PeopleGap>,
    /// At most one growth nudge per day — the engine already enforces
    /// this, the composer just trusts the input.
    pub growth: Option<GrowthNudge>,
    /// The user's preferred greeting name. Used in `spoken_intro`.
    pub greeting_name: Option<String>,
    /// Current unix timestamp, passed in so this crate stays pure.
    pub now_unix: i64,
}

/// A triage [`Verdict`] plus the message fields the composer needs to
/// render a card. Kept separate so the triage crate doesn't have to
/// know about card shapes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichedVerdict {
    pub verdict: Verdict,
    pub thread_id: String,
    pub subject: String,
    /// Optional one-sentence summary produced upstream (by the triage
    /// LLM pass or the summariser worker). Empty if unavailable.
    #[serde(default)]
    pub summary: String,
    pub from_display: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeopleGap {
    pub person_id: String,
    pub display_name: String,
    pub reason: String,
    pub days_since_last: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrowthNudge {
    pub event_id: String,
    pub headline: String,
    pub body: String,
}

/// Build the digest. Returns `None` if the composer couldn't find at
/// least [`MIN_CARDS`] signals worth presenting.
#[must_use]
pub fn compose(inputs: &DigestInputs) -> Option<Digest> {
    let mut candidates: Vec<ScoredCard> = Vec::new();

    for ev in &inputs.verdicts {
        if let Some(card) = card_from_verdict(ev) {
            let score = score_verdict(&ev.verdict);
            candidates.push(ScoredCard { card, score });
        }
    }

    for gap in &inputs.people_gaps {
        let score = people_gap_score(gap);
        candidates.push(ScoredCard {
            card: card_from_gap(gap),
            score,
        });
    }

    if let Some(growth) = &inputs.growth {
        candidates.push(ScoredCard {
            card: card_from_growth(growth),
            score: GROWTH_SCORE,
        });
    }

    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    candidates.truncate(MAX_CARDS);

    if candidates.len() < MIN_CARDS {
        return None;
    }

    let cards: Vec<Card> = candidates.into_iter().map(|c| c.card).collect();
    let intro = compose_intro(inputs, &cards);

    Some(Digest {
        generated_at_unix: inputs.now_unix,
        spoken_intro: intro,
        cards,
    })
}

struct ScoredCard {
    card: Card,
    score: f32,
}

// ── Scoring ────────────────────────────────────────────────────────────

const GROWTH_SCORE: f32 = 55.0;

fn score_verdict(v: &Verdict) -> f32 {
    // Base by bucket — higher means "show first".
    let base: f32 = match v.bucket {
        Bucket::LovedOnes => 100.0,
        Bucket::Personal => 70.0,
        Bucket::Important => 60.0,
        Bucket::Commerce => 30.0,
        Bucket::Newsletter => 20.0,
        Bucket::Promo => 10.0,
        Bucket::Noise => 0.0,
    };
    let urgency_bonus = match v.urgency {
        Urgency::High => 30.0,
        Urgency::Medium => 10.0,
        Urgency::Low => 0.0,
    };
    base + urgency_bonus
}

fn people_gap_score(gap: &PeopleGap) -> f32 {
    // One slot per day-gap capped at 90; so 30 days → 30 points, 90+ → 90.
    let gap_points = (gap.days_since_last.min(90)) as f32;
    // Always below LovedOnes so a nudge never outranks a live reply.
    50.0 + gap_points * 0.4
}

// ── Card builders ──────────────────────────────────────────────────────

fn card_from_verdict(ev: &EnrichedVerdict) -> Option<Card> {
    let v = &ev.verdict;
    // Newsletters, promos, noise: not worthy of digest cards unless
    // they happened to land in an upstream curated shortlist — which
    // the composer doesn't model today. Keep the rule strict.
    match v.bucket {
        Bucket::Promo | Bucket::Noise | Bucket::Commerce => return None,
        _ => {}
    }

    let (kind, mood) = match v.bucket {
        Bucket::LovedOnes => (CardKind::LovedOnes, 3u8), // MezaMood::warm
        Bucket::Personal => (CardKind::Reply, 1u8),      // MezaMood::curious
        Bucket::Important => (CardKind::Important, 4u8), // MezaMood::alert
        Bucket::Newsletter => (CardKind::Newsletter, 0u8), // MezaMood::idle
        _ => return None,
    };

    let headline = clamp_to(&format!("{} · {}", ev.from_display, ev.subject), 60);
    let body = if ev.summary.is_empty() {
        clamp_to(&ev.subject, 280)
    } else {
        clamp_to(&ev.summary, 280)
    };
    let spoken_line = spoken_for_verdict(ev);

    // Intent: urgent known-person replies default to DraftReply;
    // everything else is OpenThread.
    let intent = if matches!(v.urgency, Urgency::High) && v.person_id.is_some() {
        CardIntent::DraftReply {
            thread_id: ev.thread_id.clone(),
            suggested: v.suggested_reply.clone(),
        }
    } else {
        CardIntent::OpenThread {
            thread_id: ev.thread_id.clone(),
        }
    };

    Some(Card {
        id: format!("mail:{}", ev.thread_id),
        kind,
        headline,
        body,
        spoken_line,
        intent,
        mood,
    })
}

fn card_from_gap(gap: &PeopleGap) -> Card {
    let headline = clamp_to(
        &format!("{} · {} days quiet", gap.display_name, gap.days_since_last),
        60,
    );
    let body = clamp_to(&gap.reason, 280);
    let spoken = format!(
        "You haven't heard from {} in {} days. {}",
        gap.display_name, gap.days_since_last, gap.reason
    );
    Card {
        id: format!("gap:{}", gap.person_id),
        kind: CardKind::PeopleGap,
        headline,
        body,
        spoken_line: clamp_to(&spoken, 280),
        intent: CardIntent::NudgePerson {
            person_id: gap.person_id.clone(),
            suggested: None,
        },
        mood: 3, // warm
    }
}

fn card_from_growth(g: &GrowthNudge) -> Card {
    Card {
        id: format!("growth:{}", g.event_id),
        kind: CardKind::GrowthNudge,
        headline: clamp_to(&g.headline, 60),
        body: clamp_to(&g.body, 280),
        spoken_line: clamp_to(&g.body, 280),
        intent: CardIntent::OpenGrowthEvent {
            event_id: g.event_id.clone(),
        },
        mood: 1, // curious
    }
}

// ── Spoken lines + intro ───────────────────────────────────────────────

fn spoken_for_verdict(ev: &EnrichedVerdict) -> String {
    let v = &ev.verdict;
    let base = match v.bucket {
        Bucket::LovedOnes => format!("{} reached out.", ev.from_display),
        Bucket::Personal => format!("A note from {}.", ev.from_display),
        Bucket::Important => format!("{}.", ev.subject),
        Bucket::Newsletter => format!("From {}: {}.", ev.from_display, ev.subject),
        _ => ev.subject.clone(),
    };
    let tail = if ev.summary.is_empty() {
        String::new()
    } else {
        format!(" {}", ev.summary)
    };
    clamp_to(&format!("{base}{tail}"), 280)
}

fn compose_intro(inputs: &DigestInputs, cards: &[Card]) -> String {
    let hello = match inputs.greeting_name.as_deref() {
        Some(n) => format!("Good morning, {n}."),
        None => "Good morning.".to_string(),
    };
    let lovelies = cards
        .iter()
        .filter(|c| c.kind == CardKind::LovedOnes)
        .count();
    let replies = cards
        .iter()
        .filter(|c| matches!(c.kind, CardKind::Reply))
        .count();
    let bills = cards
        .iter()
        .filter(|c| matches!(c.kind, CardKind::Bill))
        .count();

    let mut beats: Vec<String> = Vec::new();
    if lovelies > 0 {
        beats.push(format!(
            "{} from the people closest to you",
            number_word(lovelies)
        ));
    }
    if replies > 0 {
        beats.push(format!(
            "{} {} waiting",
            number_word(replies),
            if replies == 1 { "reply" } else { "replies" }
        ));
    }
    if bills > 0 {
        beats.push(format!("{} bill{}", number_word(bills), s(bills)));
    }
    if beats.is_empty() {
        let total = cards.len();
        beats.push(format!(
            "{} thing{} to know",
            number_word(total),
            s(total)
        ));
    }
    format!("{hello} {}.", beats.join(", and "))
}

fn number_word(n: usize) -> String {
    match n {
        0 => "nothing".into(),
        1 => "one".into(),
        2 => "two".into(),
        3 => "three".into(),
        4 => "four".into(),
        5 => "five".into(),
        6 => "six".into(),
        7 => "seven".into(),
        _ => n.to_string(),
    }
}

fn s(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn clamp_to(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let taken: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{taken}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_triage::{Bucket, Confidence, Urgency, Verdict};

    fn verdict(bucket: Bucket, person: Option<&str>, urgency: Urgency) -> Verdict {
        Verdict {
            bucket,
            urgency,
            confidence: Confidence::High,
            reasoning: String::new(),
            person_id: person.map(str::to_string),
            suggested_reply: None,
        }
    }

    fn ev(bucket: Bucket, from: &str, subject: &str) -> EnrichedVerdict {
        EnrichedVerdict {
            verdict: verdict(bucket, Some(from), Urgency::Medium),
            thread_id: format!("thr_{subject}"),
            subject: subject.into(),
            summary: String::new(),
            from_display: from.into(),
        }
    }

    #[test]
    fn returns_none_when_too_few_candidates() {
        let inputs = DigestInputs {
            verdicts: vec![ev(Bucket::LovedOnes, "Mom", "hi")],
            ..Default::default()
        };
        assert!(compose(&inputs).is_none());
    }

    #[test]
    fn loved_ones_outrank_newsletters() {
        let mut inputs = DigestInputs::default();
        inputs.verdicts.push(ev(Bucket::Newsletter, "sub", "weekly"));
        inputs.verdicts.push(ev(Bucket::LovedOnes, "Mom", "hey"));
        inputs.verdicts.push(ev(Bucket::LovedOnes, "Dad", "pics"));
        inputs.people_gaps.push(PeopleGap {
            person_id: "p".into(),
            display_name: "Ben".into(),
            reason: "birthday this week".into(),
            days_since_last: 22,
        });
        let d = compose(&inputs).expect("should produce digest");
        assert_eq!(d.cards[0].kind, CardKind::LovedOnes);
    }

    #[test]
    fn commerce_is_dropped_from_digest() {
        let mut inputs = DigestInputs::default();
        inputs.verdicts.push(ev(Bucket::Commerce, "amazon", "shipped"));
        inputs.verdicts.push(ev(Bucket::LovedOnes, "Mom", "hi"));
        inputs.verdicts.push(ev(Bucket::LovedOnes, "Dad", "pics"));
        inputs.people_gaps.push(PeopleGap {
            person_id: "p".into(),
            display_name: "Ben".into(),
            reason: "birthday".into(),
            days_since_last: 10,
        });
        let d = compose(&inputs).unwrap();
        assert!(!d.cards.iter().any(|c| c.headline.contains("amazon")));
    }

    #[test]
    fn urgent_loved_one_becomes_draft_reply_intent() {
        let mut ev1 = ev(Bucket::LovedOnes, "Mom", "urgent question");
        ev1.verdict.urgency = Urgency::High;
        let mut inputs = DigestInputs::default();
        inputs.verdicts.push(ev1);
        inputs.verdicts.push(ev(Bucket::Personal, "friend", "hi"));
        inputs.people_gaps.push(PeopleGap {
            person_id: "p".into(),
            display_name: "Ben".into(),
            reason: "quiet".into(),
            days_since_last: 5,
        });
        let d = compose(&inputs).unwrap();
        assert!(matches!(
            d.cards[0].intent,
            CardIntent::DraftReply { .. }
        ));
    }

    #[test]
    fn intro_names_the_user_when_known() {
        let mut inputs = DigestInputs {
            greeting_name: Some("Chi".into()),
            ..Default::default()
        };
        inputs.verdicts.push(ev(Bucket::LovedOnes, "Mom", "hi"));
        inputs.verdicts.push(ev(Bucket::LovedOnes, "Dad", "pics"));
        inputs.people_gaps.push(PeopleGap {
            person_id: "p".into(),
            display_name: "Ben".into(),
            reason: "quiet".into(),
            days_since_last: 10,
        });
        let d = compose(&inputs).unwrap();
        assert!(d.spoken_intro.starts_with("Good morning, Chi."));
    }
}

