//! Voice-first email triage.
//!
//! ## Why this crate exists
//!
//! Every mail tool since Outlook has tried to categorize the inbox.
//! Most fail the same way: they sort by rules that don't know who
//! matters to you. "From Mom" and "From Stripe" look identical to a
//! keyword filter. Gmail's "Important" label is opaque and drifts.
//! Zero (the OSS reskin we benchmarked against) has a single
//! summarization prompt and no per-message triage at all — their
//! `ThreadLabels` classifier is literally commented out in the source.
//!
//! Mezaam has a signal those products don't: the **people graph**. We
//! know the user's closeness to each contact (recency, depth,
//! reciprocity, consistency from ADR 0013). So we can triage first by
//! **who the message is from** and only fall back to content heuristics
//! for strangers.
//!
//! This crate is the result. It's a **three-layer** classifier:
//!
//!   1. **Rules** (free, offline): RFC 2369 `List-Unsubscribe`,
//!      `Precedence: bulk`, DMARC pass-but-mismatched-from, known
//!      commerce domains. Covers ~60 % of a typical inbox.
//!
//!   2. **Relationship lookup** (free, offline): sender address →
//!      `PersonId` → `ClosenessScore`. Anyone with score ≥ 0.55 is
//!      *LovedOnes* or *Personal* regardless of what content heuristics
//!      say. This is the wedge: Zero *cannot* do this because they
//!      don't track relationships.
//!
//!   3. **LLM fallback** (paid, for ambiguity): whatever wasn't
//!      confidently classified by (1) + (2). One batched call per
//!      ingest cycle, bounded by `LLM_BATCH_CAP`, with a cache.
//!
//! Voice readouts are produced by [`voice_digest`], which takes a slice
//! of verdicts and synthesises one line the companion can speak:
//! "*Two from Mira. One reply waiting from your brother. Three bills.
//! The rest is noise.*"
//!
//! The [`Bucket`] enum is the only thing the UI needs to branch on.
//! Everything else in [`Verdict`] is a "why" field for the "explain
//! yourself" affordance that unseats Gmail's magic-box importance
//! score.

#![allow(clippy::too_many_lines)]

pub mod bucket;
pub mod rules;
pub mod signals;
pub mod voice;

pub use bucket::{Bucket, Confidence, Urgency, Verdict};
pub use signals::{EnvelopeSignals, HeaderFacts, RelationshipFacts};
pub use voice::voice_digest;

/// Upper bound on a single LLM batch for ambiguous messages. Keeps
/// cost envelopes predictable — pipeline callers that have more than
/// this batch remainder into the next tick.
pub const LLM_BATCH_CAP: usize = 40;

/// Closeness cutoff at which we treat a sender as "someone who matters
/// to you" regardless of content heuristics. Tuned against the ADR
/// 0013 scale where 0.7+ is "in the inner circle" and 0.55+ is "warm
/// acquaintance". Raise this if personal-bucket precision drops;
/// lower it if too many loved-ones land in Commerce.
pub const LOVED_ONES_CUTOFF: f32 = 0.55;

/// Closeness cutoff at which a sender is "inner circle" — gets the
/// strongest nudge strength.
pub const INNER_CIRCLE_CUTOFF: f32 = 0.75;

/// Main entry point. Runs the rule layer + relationship layer; if the
/// result is confident enough, returns it. Otherwise marks
/// [`Confidence::NeedsLlm`] so the caller knows to batch into the LLM
/// fallback pass.
///
/// Pure function — no I/O — so it can run in any context (gateway,
/// worker, or the Flutter isolate via future FRB binding).
#[must_use]
pub fn classify(signals: &EnvelopeSignals) -> Verdict {
    // Layer 1: rules.
    let mut verdict = rules::apply(signals);

    // Layer 2: relationship override. A known person with high
    // closeness always wins, even if the content looked like a
    // newsletter — because a heartfelt email from Mom happens to
    // include "unsubscribe" in the footer.
    if let Some(rel) = &signals.relationship {
        if rel.closeness >= INNER_CIRCLE_CUTOFF {
            verdict = Verdict {
                bucket: Bucket::LovedOnes,
                urgency: Urgency::Medium,
                confidence: Confidence::High,
                reasoning: "inner-circle sender overrides content heuristics".into(),
                person_id: Some(rel.person_id.clone()),
                suggested_reply: None,
            };
        } else if rel.closeness >= LOVED_ONES_CUTOFF {
            verdict = Verdict {
                bucket: Bucket::Personal,
                urgency: Urgency::Medium,
                confidence: Confidence::High,
                reasoning: format!(
                    "warm sender (closeness {:.2}); routed to Personal",
                    rel.closeness
                ),
                person_id: Some(rel.person_id.clone()),
                suggested_reply: None,
            };
        }
    }

    // Layer 3: urgency pass. Runs regardless of how the bucket was
    // chosen so "URGENT" in the subject bumps priority whether the
    // sender is known or not.
    verdict.urgency = derive_urgency(signals, verdict.bucket, verdict.urgency);

    verdict
}

fn derive_urgency(signals: &EnvelopeSignals, bucket: Bucket, current: Urgency) -> Urgency {
    // Explicit deadline words in subject always dominate. We strip
    // ASCII punctuation first so "URGENT:" and "URGENT!" still hit.
    let subject_lower = signals.headers.subject.to_ascii_lowercase();
    let urgent_match = subject_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| {
            matches!(
                t,
                "urgent" | "asap" | "deadline" | "today" | "now" | "immediately"
            )
        });
    if urgent_match {
        return Urgency::High;
    }

    // LovedOnes replies-in-thread skew upward — a reply from Mom to
    // something you sent is usually a real answer.
    if bucket == Bucket::LovedOnes && signals.headers.in_reply_to.is_some() {
        return Urgency::High;
    }

    // Never downgrade an explicit rule-layer High.
    if current == Urgency::High {
        return Urgency::High;
    }

    match bucket {
        Bucket::LovedOnes | Bucket::Important | Bucket::Personal => Urgency::Medium,
        Bucket::Commerce | Bucket::Newsletter | Bucket::Promo | Bucket::Noise => Urgency::Low,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use signals::*;

    fn env(subject: &str, from: &str) -> EnvelopeSignals {
        EnvelopeSignals {
            headers: HeaderFacts {
                subject: subject.into(),
                from_address: from.into(),
                list_unsubscribe: None,
                precedence_bulk: false,
                in_reply_to: None,
                dmarc_pass: true,
            },
            relationship: None,
            body_text: String::new(),
            from_domain: from.split('@').nth(1).unwrap_or_default().into(),
        }
    }

    #[test]
    fn inner_circle_wins_against_newsletter_header() {
        let mut e = env("Recipe update", "mom@family.example");
        e.headers.list_unsubscribe = Some("<mailto:x@x.com>".into());
        e.relationship = Some(RelationshipFacts {
            person_id: "mom".into(),
            closeness: 0.82,
            display_name: Some("Mom".into()),
        });
        let v = classify(&e);
        assert_eq!(v.bucket, Bucket::LovedOnes);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn known_warm_contact_routes_to_personal() {
        let mut e = env("quick hello", "friend@x.example");
        e.relationship = Some(RelationshipFacts {
            person_id: "friend".into(),
            closeness: 0.60,
            display_name: None,
        });
        let v = classify(&e);
        assert_eq!(v.bucket, Bucket::Personal);
    }

    #[test]
    fn newsletter_detected_without_relationship() {
        let mut e = env("Weekly digest", "news@substack.example");
        e.headers.list_unsubscribe = Some("<mailto:u@s.com>".into());
        let v = classify(&e);
        assert_eq!(v.bucket, Bucket::Newsletter);
    }

    #[test]
    fn urgent_subject_bumps_priority() {
        let mut e = env("URGENT: review tonight", "boss@work.example");
        e.relationship = Some(RelationshipFacts {
            person_id: "boss".into(),
            closeness: 0.40,
            display_name: None,
        });
        let v = classify(&e);
        assert_eq!(v.urgency, Urgency::High);
    }
}
