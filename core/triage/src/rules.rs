//! The rule layer — fast, deterministic, offline.
//!
//! Order matters: rules are checked in descending specificity. The
//! first one that fires wins. We never chain rules — the intent is
//! that each rule alone is enough evidence to confidently classify.
//!
//! If nothing fires, we return [`Confidence::NeedsLlm`]. The LLM
//! fallback pass (in the pipeline, not this crate) handles those.

use crate::bucket::{Bucket, Confidence, Urgency, Verdict};
use crate::signals::EnvelopeSignals;

/// Hostnames we confidently bucket as Commerce without an LLM call.
/// Keep the list short and authoritative — one false positive on
/// Amazon costs more UX trust than five missed promos.
const COMMERCE_DOMAINS: &[&str] = &[
    "amazon.com",
    "amazon.co.uk",
    "stripe.com",
    "paypal.com",
    "uber.com",
    "lyft.com",
    "doordash.com",
    "airbnb.com",
    "booking.com",
    "shopify.com",
    // Banking — the top few by user base. Real deployments grow this.
    "chase.com",
    "bankofamerica.com",
    "wellsfargo.com",
    "capitalone.com",
    "americanexpress.com",
];

/// Newsletter-platform domains. Presence of one of these combined
/// with a List-Unsubscribe header is a hard Newsletter signal — the
/// user opted in to this specific platform.
const NEWSLETTER_PLATFORMS: &[&str] = &[
    "substack.com",
    "beehiiv.com",
    "convertkit.com",
    "mailchimp.com",
    "list-manage.com",
    "ghost.io",
    "revue.co",
    "buttondown.email",
];

/// Cold-outreach marker words in subject lines. High-precision,
/// low-recall — only flag if one of these shows up AND the domain
/// isn't in a warmer bucket already.
const PROMO_SUBJECT_MARKERS: &[&str] = &[
    "% off",
    "flash sale",
    "limited time",
    "act now",
    "offer ends",
    "last chance",
    "buy now",
];

/// Apply the rule ladder. Returns a [`Verdict`] with
/// [`Confidence::NeedsLlm`] if nothing matched.
#[must_use]
pub fn apply(signals: &EnvelopeSignals) -> Verdict {
    let subject_lc = signals.headers.subject.to_ascii_lowercase();
    let from_domain = signals.from_domain.to_ascii_lowercase();
    let has_unsub = signals.headers.list_unsubscribe.is_some();
    let bulk = signals.headers.precedence_bulk;

    // 1. Spoof detection — "From Mom" that fails DMARC is not LovedOnes.
    //    We don't know a safe bucket, so route to Noise confidently.
    if !signals.headers.dmarc_pass && signals.relationship.is_some() {
        return Verdict {
            bucket: Bucket::Noise,
            urgency: Urgency::Low,
            confidence: Confidence::High,
            reasoning: "claimed known sender but failed DMARC; likely spoof".into(),
            person_id: None,
            suggested_reply: None,
        };
    }

    // 2. Newsletter platforms + unsubscribe — opted-in subscription.
    if has_unsub
        && NEWSLETTER_PLATFORMS
            .iter()
            .any(|p| from_domain.ends_with(p))
    {
        return Verdict {
            bucket: Bucket::Newsletter,
            urgency: Urgency::Low,
            confidence: Confidence::High,
            reasoning: "newsletter platform domain + List-Unsubscribe".into(),
            person_id: None,
            suggested_reply: None,
        };
    }

    // 3. Commerce — known commerce domain + passing DMARC. DMARC is
    //    critical because "amazon.com" is the #1 phishing-impersonated
    //    domain on the planet.
    if signals.headers.dmarc_pass
        && COMMERCE_DOMAINS
            .iter()
            .any(|d| from_domain == *d || from_domain.ends_with(&format!(".{d}")))
    {
        return Verdict {
            bucket: Bucket::Commerce,
            urgency: Urgency::Low,
            confidence: Confidence::High,
            reasoning: format!("known commerce domain ({from_domain})"),
            person_id: None,
            suggested_reply: None,
        };
    }

    // 4. Explicit promo markers — if the subject screams sale and the
    //    headers say bulk, it's a Promo.
    if (has_unsub || bulk)
        && PROMO_SUBJECT_MARKERS
            .iter()
            .any(|m| subject_lc.contains(m))
    {
        return Verdict {
            bucket: Bucket::Promo,
            urgency: Urgency::Low,
            confidence: Confidence::High,
            reasoning: "promo subject marker + bulk header".into(),
            person_id: None,
            suggested_reply: None,
        };
    }

    // 5. Generic newsletter — has unsubscribe + bulk but isn't a known
    //    platform. Still mark it Newsletter, lower confidence.
    if has_unsub && bulk {
        return Verdict {
            bucket: Bucket::Newsletter,
            urgency: Urgency::Low,
            confidence: Confidence::Medium,
            reasoning: "List-Unsubscribe + bulk precedence".into(),
            person_id: None,
            suggested_reply: None,
        };
    }

    // 6. Just an unsubscribe header, no bulk precedence — opted-in
    //    but could be transactional (order confirmation often has
    //    List-Unsubscribe these days). Let the LLM decide.
    if has_unsub {
        return Verdict {
            bucket: Bucket::Newsletter,
            urgency: Urgency::Low,
            confidence: Confidence::NeedsLlm,
            reasoning: "List-Unsubscribe present but ambiguous".into(),
            person_id: None,
            suggested_reply: None,
        };
    }

    // 7. No signals fired — punt to the LLM.
    Verdict {
        bucket: Bucket::Noise,
        urgency: Urgency::Low,
        confidence: Confidence::NeedsLlm,
        reasoning: "no rule matched; needs LLM classification".into(),
        person_id: None,
        suggested_reply: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signals::{HeaderFacts, RelationshipFacts};

    fn env() -> EnvelopeSignals {
        EnvelopeSignals {
            headers: HeaderFacts {
                subject: String::new(),
                from_address: String::new(),
                list_unsubscribe: None,
                precedence_bulk: false,
                in_reply_to: None,
                dmarc_pass: true,
            },
            relationship: None,
            from_domain: String::new(),
            body_text: String::new(),
        }
    }

    #[test]
    fn substack_with_unsub_is_confident_newsletter() {
        let mut e = env();
        e.headers.list_unsubscribe = Some("<mailto:u@x.com>".into());
        e.from_domain = "stratechery.substack.com".into();
        let v = apply(&e);
        assert_eq!(v.bucket, Bucket::Newsletter);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn amazon_order_is_commerce() {
        let mut e = env();
        e.from_domain = "amazon.com".into();
        let v = apply(&e);
        assert_eq!(v.bucket, Bucket::Commerce);
    }

    #[test]
    fn dmarc_fail_with_known_sender_is_noise() {
        let mut e = env();
        e.headers.dmarc_pass = false;
        e.relationship = Some(RelationshipFacts {
            person_id: "mom".into(),
            closeness: 0.9,
            display_name: None,
        });
        let v = apply(&e);
        assert_eq!(v.bucket, Bucket::Noise);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn cold_message_needs_llm() {
        let mut e = env();
        e.from_domain = "unknown.example".into();
        e.headers.subject = "checking in".into();
        let v = apply(&e);
        assert_eq!(v.confidence, Confidence::NeedsLlm);
    }
}
