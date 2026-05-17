//! Pass 1 — Semantic triage + relationship extraction.
//!
//! One LLM call. Input: personality.md + all ≤120 email envelopes.
//! Output: scored ranking + relationship map.

use std::collections::HashMap;

use mezaam_router::{ChatMessage, LlmProvider, Role};

use crate::{
    types::{EmailEnvelope, TriageOutput},
    BriefingsError,
};

pub async fn run(
    personality_md: &str,
    envelopes: &[EmailEnvelope],
    llm: &dyn LlmProvider,
) -> Result<TriageOutput, BriefingsError> {
    let prompt = build_prompt(personality_md, envelopes);

    let messages = [
        ChatMessage {
            role: Role::System,
            content: SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: prompt,
        },
    ];

    let resp = llm.complete(&messages).await?;
    let mut output = parse_output(&resp.text)?;
    normalize_ranked(&mut output, envelopes);
    Ok(output)
}

// ── Prompt ────────────────────────────────────────────────────────────────────

const SYSTEM: &str = r#"You are an intelligent inbox analyst. Given a user's personality profile and their inbox envelopes, score every email for importance and extract relationship signals.

SCORING (1-10):
  9-10: Urgent/important from close contact, decision required today
  7-8:  Important, user should know about this today
  4-6:  Informational, useful but not urgent
  1-3:  Newsletter, automated, low-signal, noise

CATEGORIES:
  "personal"       — family, friends, close contacts, social
  "career"         — work, business, projects, clients, deals, ops
  "news_interests" — newsletters, industry news, articles, subscriptions

STRICT CATEGORY RULES:
- If an envelope is marked [bulk/news], it MUST be "news_interests" unless it is a direct reply from a human contact.
- Newsletters, alerts, digests, market reports, product updates, notifications, and automated security/login notices are never "personal" or "career".
- "personal" requires a human relationship signal: family, friend, close contact, social invitation, check-in, or direct personal reply.
- "career" requires a concrete work/business signal: client, colleague, deal, hiring, project, invoice, meeting, proposal, contract, partnership, support request, or operational decision.
- When unsure between career and news, choose "news_interests"; when unsure between personal and career, choose "career" only if a work/business obligation is explicit.

For scores ≥ 6, include the sender in relationship_map.

Output ONLY valid JSON, no code fences, no extra text:
{
  "ranked": [
    {
      "id": "msg_id",
      "score": 8,
      "category": "personal",
      "needs_full_body": true,
      "urgency": "high",
      "contact_type": "colleague",
      "action_needed": true,
      "key_urls": []
    }
  ],
  "relationship_map": [
    {
      "contact": "Display Name",
      "address": "email@domain.com",
      "relationship": "close_friend",
      "status": "awaiting_reply",
      "urgency_note": "no reply in 2 weeks"
    }
  ]
}

contact_type values: close_friend, family, colleague, client, manager, vendor, newsletter, unknown
relationship status: active_thread, awaiting_reply, gone_quiet, first_contact
urgency: high, normal, low
"#;

fn build_prompt(personality: &str, envelopes: &[EmailEnvelope]) -> String {
    let mut out = String::with_capacity(envelopes.len() * 200 + 1000);

    if !personality.trim().is_empty() {
        out.push_str("# personality.md\n\n");
        out.push_str(personality.trim());
        out.push_str("\n\n");
    }

    out.push_str("# Inbox envelopes\n\n");
    for e in envelopes {
        let days_ago = days_ago_str(e.date_unix);
        let flags = {
            let mut f = Vec::new();
            if e.is_reply {
                f.push("reply");
            }
            if e.is_news_or_bulk {
                f.push("bulk/news");
            }
            f.join(",")
        };
        let flag_str = if flags.is_empty() {
            String::new()
        } else {
            format!(" [{flags}]")
        };

        // Sensitive-data scrub before LLM call (defense in depth — the
        // synthesis passes scrub too, but Pass 1 sees raw snippets and
        // is the first point of leakage).
        let (subject_clean, _) = crate::redact::scrub(&e.subject);
        let snippet_compact: String = e.snippet.replace('\n', " ").chars().take(250).collect();
        let (snippet_clean, _) = crate::redact::scrub(&snippet_compact);

        out.push_str(&format!(
            "id:{id}{flags}\nfrom:{from} <{addr}>\nsubject:{subj}\ndate:{date}\nsnippet:{snip}\n\n",
            id = e.id,
            flags = flag_str,
            from = e.from_display,
            addr = e.from_address,
            subj = subject_clean,
            date = days_ago,
            snip = snippet_clean,
        ));
    }

    out.push_str("Score every email above. Output JSON only.\n");
    out
}

fn days_ago_str(unix: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let diff = now - unix;
    if diff < 86400 {
        "today".into()
    } else if diff < 172_800 {
        "yesterday".into()
    } else {
        format!("{} days ago", diff / 86400)
    }
}

fn normalize_ranked(output: &mut TriageOutput, envelopes: &[EmailEnvelope]) {
    let by_id: HashMap<&str, &EmailEnvelope> =
        envelopes.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut sender_counts: HashMap<String, usize> = HashMap::new();
    for env in envelopes {
        let sender = env.from_address.trim().to_ascii_lowercase();
        if sender.is_empty() {
            continue;
        }
        *sender_counts.entry(sender).or_default() += 1;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    for ranked in &mut output.ranked {
        let Some(env) = by_id.get(ranked.id.as_str()).copied() else {
            continue;
        };
        let subject = env.subject.to_ascii_lowercase();
        let snippet = env.snippet.to_ascii_lowercase();
        let sender = env.from_address.to_ascii_lowercase();

        if is_security_or_auth_notice(&subject, &snippet, &sender) {
            ranked.category = "news_interests".to_owned();
            ranked.score = ranked.score.min(4);
            ranked.urgency = "low".to_owned();
            ranked.action_needed = false;
            ranked.needs_full_body = false;
            ranked.key_urls.clear();
            continue;
        }

        if env.is_news_or_bulk && ranked.category != "news_interests" {
            ranked.category = "news_interests".to_owned();
            ranked.action_needed = false;
            ranked.urgency = "low".to_owned();
            ranked.score = ranked.score.min(5);
        }

        if is_automated_or_subscription(&subject, &snippet, &sender) {
            ranked.category = "news_interests".to_owned();
            ranked.action_needed = false;
            ranked.urgency = "low".to_owned();
            ranked.score = ranked.score.min(5);
        } else if ranked.category == "personal"
            && !env.is_reply
            && sender_counts.get(&sender).copied().unwrap_or(0) >= 3
            && !is_personal_signal(&subject, &snippet)
            && !is_career_signal(&subject, &snippet, &sender)
            && is_repeated_promo_or_noise(&subject, &snippet, &sender)
        {
            ranked.category = "news_interests".to_owned();
            ranked.action_needed = false;
            ranked.urgency = "low".to_owned();
            ranked.score = ranked.score.min(4);
        } else if ranked.category == "personal"
            && !is_personal_signal(&subject, &snippet)
            && is_career_signal(&subject, &snippet, &sender)
        {
            ranked.category = "career".to_owned();
        } else if ranked.category == "personal"
            && !is_personal_signal(&subject, &snippet)
            && is_news_or_content_signal(&subject, &snippet, &sender)
        {
            ranked.category = "news_interests".to_owned();
        }

        if ranked.category == "career"
            && !is_career_signal(&subject, &snippet, &sender)
            && is_news_or_content_signal(&subject, &snippet, &sender)
        {
            ranked.category = "news_interests".to_owned();
            ranked.action_needed = false;
            ranked.urgency = "low".to_owned();
            ranked.score = ranked.score.min(6);
        }

        if is_stale_relative_meeting(&subject, &snippet, env.date_unix, now) {
            ranked.score = ranked.score.min(3);
            ranked.urgency = "low".to_owned();
            ranked.action_needed = false;
            ranked.needs_full_body = false;
        }
    }
}

fn is_automated_or_subscription(subject: &str, snippet: &str, sender: &str) -> bool {
    let text = format!("{subject} {snippet} {sender}");
    let local = sender.split('@').next().unwrap_or("");
    local.contains("noreply")
        || local.contains("no-reply")
        || local.contains("notification")
        || local.contains("newsletter")
        || local.contains("digest")
        || text.contains("unsubscribe")
        || text.contains("newsletter")
        || text.contains("digest")
        || text.contains("market report")
        || text.contains("market summary")
        || text.contains("google alert")
        || text.contains("product update")
        || text.contains("weekly update")
        || text.contains("daily update")
}

fn is_news_or_content_signal(subject: &str, snippet: &str, sender: &str) -> bool {
    let text = format!("{subject} {snippet} {sender}");
    text.contains("newsletter")
        || text.contains("digest")
        || text.contains("report")
        || text.contains("update")
        || text.contains("article")
        || text.contains("webinar")
        || text.contains("substack")
        || text.contains("producthunt")
        || text.contains("quora")
}

fn is_repeated_promo_or_noise(subject: &str, snippet: &str, sender: &str) -> bool {
    let text = format!("{subject} {snippet} {sender}");
    [
        "sale",
        "deal",
        "promo",
        "offer",
        "discount",
        "limited time",
        "claim",
        "free",
        "expires",
        "reminder",
        "learn more",
        "webinar",
        "event",
        "community update",
        "new post",
        "new article",
        "roundup",
        "curated",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn is_personal_signal(subject: &str, snippet: &str) -> bool {
    let text = format!("{subject} {snippet}");
    [
        "family",
        "friend",
        "birthday",
        "wedding",
        "dinner",
        "lunch",
        "hang out",
        "checking in",
        "check in",
        "miss you",
        "congrats",
        "congratulations",
        "personal",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn is_career_signal(subject: &str, snippet: &str, sender: &str) -> bool {
    let text = format!("{subject} {snippet} {sender}");
    [
        "client",
        "customer",
        "project",
        "proposal",
        "contract",
        "invoice",
        "payment",
        "meeting",
        "schedule",
        "interview",
        "hiring",
        "candidate",
        "job",
        "role",
        "partnership",
        "deal",
        "demo",
        "launch",
        "roadmap",
        "support",
        "request",
        "approval",
        "decision",
        "deadline",
        "quote",
        "rfp",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn is_security_or_auth_notice(subject: &str, snippet: &str, sender: &str) -> bool {
    let text = format!("{subject} {snippet}");
    let auth_words = [
        "oauth",
        "sign-in",
        "signin",
        "login",
        "password",
        "2fa",
        "two-factor",
        "verification code",
        "authentication",
        "security alert",
        "new device",
        "third-party application",
    ];
    let authish = auth_words.iter().any(|w| text.contains(w));
    authish
        || (sender.ends_with("@github.com")
            && (text.contains("application") || text.contains("security")))
}

fn is_stale_relative_meeting(subject: &str, snippet: &str, sent_unix: i64, now_unix: i64) -> bool {
    let text = format!("{subject} {snippet}");
    let meetingish = text.contains("meeting")
        || text.contains("calendar")
        || text.contains("appointment")
        || text.contains("starts in")
        || text.contains("starting in");
    if !meetingish {
        return false;
    }
    let relative_time = text.contains("starts in")
        || text.contains("starting in")
        || text.contains("in 20 minutes")
        || text.contains("in 1 hour")
        || text.contains("in 2 hours")
        || text.contains("in 3 hours")
        || text.contains("in 4 hours");
    relative_time && now_unix.saturating_sub(sent_unix) > 6 * 60 * 60
}

// ── Output parsing ────────────────────────────────────────────────────────────

fn parse_output(raw: &str) -> Result<TriageOutput, BriefingsError> {
    let trimmed = strip_fences(raw.trim());

    let val: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => {
            let block = extract_json_object(trimmed)
                .ok_or_else(|| BriefingsError::Parse("pass1: no JSON found".into()))?;
            serde_json::from_str(block)
                .map_err(|e| BriefingsError::Parse(format!("pass1 parse: {e}")))?
        }
    };

    let ranked: Vec<crate::types::RankedEmail> = val["ranked"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

    let relationship_map: Vec<crate::types::RelationshipEntry> = val["relationship_map"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

    Ok(TriageOutput {
        ranked,
        relationship_map,
    })
}

fn strip_fences(s: &str) -> &str {
    let t = s.trim();
    if let Some(r) = t.strip_prefix("```json") {
        r.trim_start().trim_end_matches("```").trim()
    } else if let Some(r) = t.strip_prefix("```") {
        r.trim_start().trim_end_matches("```").trim()
    } else {
        t
    }
}

fn extract_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escape = false;
    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[start..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{EmailEnvelope, RankedEmail};

    fn env(id: &str, subject: &str, snippet: &str, from: &str, age_secs: i64) -> EmailEnvelope {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        EmailEnvelope {
            id: id.to_owned(),
            thread_id: format!("thread-{id}"),
            from_display: from.split('@').next().unwrap_or(from).to_owned(),
            from_address: from.to_owned(),
            subject: subject.to_owned(),
            snippet: snippet.to_owned(),
            date_unix: now.saturating_sub(age_secs),
            is_reply: false,
            is_news_or_bulk: false,
            size_bytes: 0,
            origin_country: None,
            origin_city: None,
        }
    }

    fn ranked(id: &str, category: &str) -> RankedEmail {
        RankedEmail {
            id: id.to_owned(),
            score: 9,
            category: category.to_owned(),
            needs_full_body: true,
            urgency: "high".to_owned(),
            contact_type: "unknown".to_owned(),
            action_needed: true,
            key_urls: vec!["https://example.com".to_owned()],
        }
    }

    #[test]
    fn oauth_application_notice_is_not_a_career_opportunity() {
        let envelopes = vec![env(
            "m1",
            "[GitHub] A third-party OAuth application has been added",
            "Review the OAuth application.",
            "noreply@github.com",
            60,
        )];
        let mut out = TriageOutput {
            ranked: vec![ranked("m1", "career")],
            relationship_map: Vec::new(),
        };

        normalize_ranked(&mut out, &envelopes);

        let item = &out.ranked[0];
        assert_eq!(item.category, "news_interests");
        assert_eq!(item.urgency, "low");
        assert!(!item.action_needed);
        assert!(item.score <= 4);
        assert!(item.key_urls.is_empty());
    }

    #[test]
    fn stale_relative_meeting_is_not_urgent() {
        let envelopes = vec![env(
            "m2",
            "Efeturi's Meeting starts in 20 minutes",
            "Meeting reminder. Starts in 20 minutes.",
            "efeturi@example.com",
            4 * 86_400,
        )];
        let mut out = TriageOutput {
            ranked: vec![ranked("m2", "career")],
            relationship_map: Vec::new(),
        };

        normalize_ranked(&mut out, &envelopes);

        let item = &out.ranked[0];
        assert_eq!(item.urgency, "low");
        assert!(!item.action_needed);
        assert!(item.score <= 3);
    }

    #[test]
    fn repeated_promo_sender_cannot_stay_personal() {
        let envelopes = vec![
            env(
                "p1",
                "Limited time offer",
                "Claim your discount before it expires.",
                "jane@example.com",
                60,
            ),
            env(
                "p2",
                "New event reminder",
                "Learn more and reserve your seat.",
                "jane@example.com",
                120,
            ),
            env(
                "p3",
                "Free webinar",
                "Join the event and claim the offer.",
                "jane@example.com",
                180,
            ),
        ];
        let mut out = TriageOutput {
            ranked: vec![
                ranked("p1", "personal"),
                ranked("p2", "personal"),
                ranked("p3", "personal"),
            ],
            relationship_map: Vec::new(),
        };

        normalize_ranked(&mut out, &envelopes);

        for item in &out.ranked {
            assert_eq!(item.category, "news_interests");
            assert_eq!(item.urgency, "low");
            assert!(!item.action_needed);
            assert!(item.score <= 4);
        }
    }

    #[test]
    fn repeated_real_checkins_can_remain_personal() {
        let envelopes = vec![
            env(
                "c1",
                "Checking in",
                "Just checking in after lunch.",
                "mom@example.com",
                60,
            ),
            env(
                "c2",
                "Dinner",
                "Family dinner this weekend?",
                "mom@example.com",
                120,
            ),
            env(
                "c3",
                "Birthday photos",
                "Loved the birthday photos.",
                "mom@example.com",
                180,
            ),
        ];
        let mut out = TriageOutput {
            ranked: vec![
                ranked("c1", "personal"),
                ranked("c2", "personal"),
                ranked("c3", "personal"),
            ],
            relationship_map: Vec::new(),
        };

        normalize_ranked(&mut out, &envelopes);

        assert!(out.ranked.iter().all(|item| item.category == "personal"));
    }
}
