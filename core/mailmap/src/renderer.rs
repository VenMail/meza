//! Renders a [`MailMemoryMap`] to a compact, LLM-consumable string.
//!
//! ## Token budget
//!
//! Soul section:   ≤ 600 tokens  (identity + patterns + key relationships)
//! Inbox section:  ≤ 1 400 tokens (pending, follow-ups, contacts, signals)
//! Total target:   ≤ 2 000 tokens
//!
//! The soul section comes FIRST. The LLM must understand *who this person is*
//! before it reasons about what they should do. This is what makes the output
//! feel personal rather than generic.
//!
//! ## Section order
//!
//!   ── SOUL PROFILE ──
//!   1. Identity (role, style, speed)
//!   2. What they reach out for (outreach patterns)
//!   3. What people come to them for (inbound patterns)
//!   4. Key relationships (nature + direction)
//!   ── INBOX STATE ──
//!   5. Pending replies (urgency-sorted)
//!   6. Follow-ups needed
//!   7. Warm contacts (healthy cadence)
//!   8. Cold contacts (dormant)
//!   9. Career signals
//!  10. Inbox health

use crate::soul::{ContactDirection, RelationshipSummary, SoulProfile};
use crate::types::{MailMemoryMap, Urgency};

const MAX_OUTREACH_THEMES: usize = 3;
const MAX_INBOUND_THEMES: usize = 3;
const MAX_KEY_RELATIONSHIPS: usize = 5;
const MAX_PENDING: usize = 5;
const MAX_FOLLOWUP: usize = 4;
const MAX_WARM: usize = 4;
const MAX_COLD: usize = 4;
const MAX_SIGNALS: usize = 3;

/// Render the full MMM (soul + inbox state) to a compact LLM-ready string.
pub fn render(map: &MailMemoryMap, now_unix: i64) -> String {
    let mut out = String::with_capacity(6144);

    let age_mins = (now_unix - map.refreshed_at_unix).max(0) / 60;
    out.push_str(&format!(
        "=== Mezaam Memory Map: {} | {}m ago ===\n\n",
        map.account_label, age_mins,
    ));

    // ── SOUL PROFILE ────────────────────────────────────────────────────────
    match &map.soul {
        None => {
            out.push_str("── SOUL PROFILE: learning (scan in progress) ──\n\n");
        }
        Some(soul) => {
            render_soul(&mut out, soul);
        }
    }

    // ── INBOX STATE ─────────────────────────────────────────────────────────
    out.push_str("── INBOX STATE ──\n\n");
    render_inbox(&mut out, map);

    out
}

fn render_soul(out: &mut String, soul: &SoulProfile) {
    out.push_str("── SOUL PROFILE ──\n");

    // Identity
    let role = soul.identity.role_hint.as_deref().unwrap_or("unknown role");
    let industry = soul
        .industry_hint_display()
        .map(|i| format!(", {i}"))
        .unwrap_or_default();
    let style = match soul.identity.communication_style {
        crate::soul::CommunicationStyle::Terse => "direct/terse",
        crate::soul::CommunicationStyle::Formal => "formal",
        crate::soul::CommunicationStyle::Conversational => "warm/conversational",
        crate::soul::CommunicationStyle::Unknown => "style unknown",
    };
    let speed = match soul.identity.response_speed {
        crate::soul::ResponseSpeed::Quick => "quick responder",
        crate::soul::ResponseSpeed::Moderate => "moderate responder",
        crate::soul::ResponseSpeed::Deliberate => "deliberate responder",
        crate::soul::ResponseSpeed::Unknown => "",
    };
    out.push_str(&format!(
        "WHO: {role}{industry} | {style}",
        role = role,
        industry = industry,
        style = style,
    ));
    if !speed.is_empty() {
        out.push_str(&format!(", {speed}"));
    }
    out.push('\n');

    // What they reach out for
    if !soul.outreach_patterns.is_empty() {
        out.push_str("THEY INITIATE: ");
        let parts: Vec<_> = soul
            .outreach_patterns
            .iter()
            .take(MAX_OUTREACH_THEMES)
            .map(|t| format!("{} ({:.0}%)", t.label, t.fraction * 100.0))
            .collect();
        out.push_str(&parts.join(" · "));
        out.push('\n');
    }

    // What people come to them for
    if !soul.inbound_patterns.is_empty() {
        out.push_str("PEOPLE COME TO THEM FOR: ");
        let parts: Vec<_> = soul
            .inbound_patterns
            .iter()
            .take(MAX_INBOUND_THEMES)
            .map(|t| format!("{} ({:.0}%)", t.label, t.fraction * 100.0))
            .collect();
        out.push_str(&parts.join(" · "));
        out.push('\n');
    }

    // Key relationships
    let mut key_rels: Vec<&RelationshipSummary> = soul
        .relationships
        .iter()
        .filter(|r| r.closeness >= 0.4)
        .collect();
    key_rels.sort_by(|a, b| {
        b.closeness
            .partial_cmp(&a.closeness)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    if !key_rels.is_empty() {
        out.push_str("KEY RELATIONSHIPS:\n");
        for r in key_rels.iter().take(MAX_KEY_RELATIONSHIPS) {
            let topics = if r.recurring_topics.is_empty() {
                String::new()
            } else {
                format!(" [{}]", r.recurring_topics.join(", "))
            };
            let dir = match r.direction {
                ContactDirection::MostlyOutbound => "→ you initiate",
                ContactDirection::MostlyInbound => "← they initiate",
                ContactDirection::Mutual => "↔ mutual",
            };
            out.push_str(&format!(
                "  {label} ({rtype}, {dir}){topics}: {char}\n",
                label = r.contact_label,
                rtype = r.relationship_type.label(),
                dir = dir,
                topics = topics,
                char = truncate(&r.characterisation, 80),
            ));
        }
    }

    out.push('\n');
}

fn render_inbox(out: &mut String, map: &MailMemoryMap) {
    // Pending replies
    let pending = &map.pending_replies;
    if pending.is_empty() {
        out.push_str("PENDING REPLIES: none\n\n");
    } else {
        out.push_str("PENDING REPLIES:\n");
        for t in pending.iter().take(MAX_PENDING) {
            let label = t.counterparty_label.as_deref().unwrap_or(&t.from_domain);
            let urgency = match t.urgency {
                Urgency::Critical => "CRITICAL",
                Urgency::High => "high",
                Urgency::Medium => "med",
                Urgency::Low => "low",
            };
            out.push_str(&format!(
                "  [{urgency}] {label} — \"{subject}\" — {days}d\n",
                urgency = urgency,
                label = label,
                subject = truncate(&t.subject_summary, 55),
                days = t.days_waiting,
            ));
        }
        if pending.len() > MAX_PENDING {
            out.push_str(&format!("  +{} more\n", pending.len() - MAX_PENDING));
        }
        out.push('\n');
    }

    // Follow-ups
    let followups = &map.follow_ups;
    if followups.is_empty() {
        out.push_str("FOLLOW-UPS: none\n\n");
    } else {
        out.push_str("FOLLOW-UPS (sent, no reply):\n");
        for f in followups.iter().take(MAX_FOLLOWUP) {
            let label = f.counterparty_label.as_deref().unwrap_or(&f.from_domain);
            out.push_str(&format!(
                "  {label} — \"{subject}\" — {days}d ago\n",
                label = label,
                subject = truncate(&f.subject_summary, 55),
                days = f.days_since_sent,
            ));
        }
        if followups.len() > MAX_FOLLOWUP {
            out.push_str(&format!("  +{} more\n", followups.len() - MAX_FOLLOWUP));
        }
        out.push('\n');
    }

    // Warm contacts
    let warm = &map.warm_contacts;
    if !warm.is_empty() {
        out.push_str("WARM CONTACTS:\n");
        for c in warm.iter().take(MAX_WARM) {
            let cadence = c
                .cadence_days
                .map(|d| format!("~{d}d cadence"))
                .unwrap_or_else(|| "irregular".into());
            out.push_str(&format!(
                "  ✓ {label} — {cadence}, last {days}d ago\n",
                label = c.label,
                cadence = cadence,
                days = c.days_since_last_contact,
            ));
        }
        out.push('\n');
    }

    // Cold contacts
    let cold = &map.cold_contacts;
    if !cold.is_empty() {
        out.push_str("COLD CONTACTS (dormant):\n");
        for c in cold.iter().take(MAX_COLD) {
            let topic = c
                .last_topic
                .as_deref()
                .map(|t| format!(" [{}]", truncate(t, 35)))
                .unwrap_or_default();
            out.push_str(&format!(
                "  ● {label} — {days}d ago{topic}\n",
                label = c.label,
                days = c.days_since_last_contact,
                topic = topic,
            ));
        }
        if cold.len() > MAX_COLD {
            out.push_str(&format!("  +{} more\n", cold.len() - MAX_COLD));
        }
        out.push('\n');
    }

    // Career signals
    let signals = &map.career_signals;
    if !signals.is_empty() {
        out.push_str("CAREER SIGNALS:\n");
        for s in signals.iter().take(MAX_SIGNALS) {
            out.push_str(&format!(
                "  ★ {} — {} ({}d ago)\n",
                s.kind_label, s.title, s.days_ago,
            ));
        }
        out.push('\n');
    }

    // Health
    let h = &map.health;
    let reply_rate = h
        .reply_rate_pct
        .map(|r| format!(", {}% reply rate", r))
        .unwrap_or_default();
    out.push_str(&format!(
        "HEALTH: {} pending · {} follow-ups · {} cold{}\n",
        h.pending_reply_count, h.follow_up_count, h.cold_relationship_count, reply_rate,
    ));
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let end = s
        .char_indices()
        .map(|(i, _)| i)
        .take(max)
        .last()
        .unwrap_or(0);
    &s[..end]
}

// Helper on SoulProfile (avoids importing into soul.rs).
trait SoulExt {
    fn industry_hint_display(&self) -> Option<&str>;
}

impl SoulExt for SoulProfile {
    fn industry_hint_display(&self) -> Option<&str> {
        self.identity.industry_hint.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soul::*;
    use crate::types::*;
    use mezaam_proto::UserId;

    fn sample_soul(uid: UserId, aid: AccountId) -> SoulProfile {
        SoulProfile {
            user_id: uid,
            account_id: aid,
            identity: IdentitySummary {
                role_hint: Some("Founder at B2B SaaS".into()),
                industry_hint: Some("Enterprise software".into()),
                communication_style: CommunicationStyle::Conversational,
                response_speed: ResponseSpeed::Quick,
                signature_phrase: None,
            },
            outreach_patterns: vec![CommunicationTheme {
                label: "Partnership proposals".into(),
                fraction: 0.4,
                examples: vec![],
            }],
            inbound_patterns: vec![CommunicationTheme {
                label: "Job referral requests".into(),
                fraction: 0.35,
                examples: vec![],
            }],
            relationships: vec![RelationshipSummary {
                contact_id: "c1".into(),
                contact_label: "John D (VC)".into(),
                relationship_type: RelationshipType::Investor,
                direction: ContactDirection::MostlyOutbound,
                recurring_topics: vec!["metrics".into()],
                closeness: 0.72,
                characterisation: "Lead investor — quarterly updates.".into(),
            }],
            version: 1,
            refreshed_at_unix: 0,
        }
    }

    fn sample_map(with_soul: bool) -> MailMemoryMap {
        let uid = UserId::new();
        let aid = AccountId::new();
        MailMemoryMap {
            user_id: uid,
            account_id: aid,
            account_label: "work".into(),
            soul: if with_soul {
                Some(sample_soul(uid, aid))
            } else {
                None
            },
            pending_replies: vec![PendingThread {
                thread_id: "t1".into(),
                subject_summary: "Q2 proposal review".into(),
                from_domain: "bigco.com".into(),
                counterparty_label: Some("Acme Corp".into()),
                days_waiting: 3,
                urgency: Urgency::Medium,
            }],
            follow_ups: vec![],
            warm_contacts: vec![],
            cold_contacts: vec![ContactState {
                contact_id: "c2".into(),
                label: "mentor@example.com".into(),
                days_since_last_contact: 60,
                cadence_days: Some(30),
                is_overdue: true,
                last_topic: Some("roadmap".into()),
            }],
            career_signals: vec![InboxCareerSignal {
                kind_label: "speaking".into(),
                title: "Conference invitation".into(),
                days_ago: 2,
            }],
            health: InboxHealth {
                pending_reply_count: 1,
                follow_up_count: 0,
                cold_relationship_count: 1,
                reply_rate_pct: Some(72),
            },
            refreshed_at_unix: 0,
        }
    }

    #[test]
    fn renders_soul_before_inbox() {
        let out = render(&sample_map(true), 0);
        let soul_pos = out.find("SOUL PROFILE").unwrap();
        let inbox_pos = out.find("INBOX STATE").unwrap();
        assert!(soul_pos < inbox_pos, "soul must appear before inbox state");
    }

    #[test]
    fn soul_section_contains_identity_and_patterns() {
        let out = render(&sample_map(true), 0);
        assert!(out.contains("Founder at B2B SaaS"), "role missing");
        assert!(
            out.contains("Partnership proposals"),
            "outreach pattern missing"
        );
        assert!(
            out.contains("Job referral requests"),
            "inbound pattern missing"
        );
        assert!(out.contains("John D (VC)"), "key relationship missing");
        assert!(out.contains("→ you initiate"), "direction missing");
    }

    #[test]
    fn no_soul_renders_learning_placeholder() {
        let out = render(&sample_map(false), 0);
        assert!(out.contains("learning"), "should show learning placeholder");
    }

    #[test]
    fn inbox_section_contains_all_categories() {
        let out = render(&sample_map(true), 0);
        assert!(out.contains("Q2 proposal"), "pending thread missing");
        assert!(out.contains("mentor@example.com"), "cold contact missing");
        assert!(
            out.contains("Conference invitation"),
            "career signal missing"
        );
        assert!(out.contains("72%"), "reply rate missing");
    }

    #[test]
    fn rendered_length_fits_token_budget() {
        let out = render(&sample_map(true), 0);
        let approx_tokens = out.len() / 4;
        assert!(
            approx_tokens <= 2000,
            "exceeds 2000-token budget: ~{approx_tokens} tokens ({} chars)",
            out.len()
        );
    }
}
