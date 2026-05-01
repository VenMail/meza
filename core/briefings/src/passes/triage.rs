//! Pass 1 — Semantic triage + relationship extraction.
//!
//! One LLM call. Input: personality.md + all ≤120 email envelopes.
//! Output: scored ranking + relationship map.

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
    parse_output(&resp.text)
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
