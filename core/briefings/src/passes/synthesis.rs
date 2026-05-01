//! Passes 4-6 — Per-category synthesis (run in parallel by the pipeline).
//!
//! Each pass takes the relevant email batch + context and produces one
//! dense paragraph the final card generation pass uses as input.
//!
//! Returns `SynthesisOutput` carrying both the paragraph and the set of
//! email IDs whose content was fed to the LLM — this lets Pass 7 cite
//! deterministically instead of hallucinating IDs.

use std::collections::HashMap;
use std::fmt::Write as FmtWrite;

use mezaam_router::{ChatMessage, LlmProvider, Role};

use crate::{
    types::{EmailEnvelope, RankedEmail, RelationshipEntry},
    BriefingsError,
};

/// Output of a synthesis pass. `cited_ids` is a superset of what the
/// paragraph "actually references" — it is every email ID that appeared
/// in the LLM prompt for this category. Sound (every id is real) which
/// is what dive-in lookups need.
#[derive(Debug, Clone, Default)]
pub struct SynthesisOutput {
    pub paragraph: String,
    pub cited_ids: Vec<String>,
}

impl SynthesisOutput {
    pub fn empty(text: &str) -> Self {
        Self {
            paragraph: text.to_owned(),
            cited_ids: Vec::new(),
        }
    }
}

// ── Pass 4 — Personal synthesis ───────────────────────────────────────────────

pub async fn run_pass4_personal(
    personality_md: &str,
    rel_map: &[RelationshipEntry],
    batch: &[RankedEmail],
    envelope_map: &HashMap<&str, &EmailEnvelope>,
    body_map: &HashMap<String, String>,
    doc_summaries: &[String],
    llm: &dyn LlmProvider,
) -> Result<SynthesisOutput, BriefingsError> {
    if batch.is_empty() {
        return Ok(SynthesisOutput::empty(
            "Nothing notable in personal inbox today.",
        ));
    }

    let mut user = String::new();
    push_personality(&mut user, personality_md);
    push_rel_map(&mut user, rel_map);
    push_doc_summaries(&mut user, doc_summaries);

    let mut cited_ids: Vec<String> = Vec::with_capacity(batch.len());
    user.push_str("# Personal emails\n\n");
    for r in batch {
        push_email_block(&mut user, r, envelope_map, body_map);
        cited_ids.push(r.id.clone());
    }
    user.push_str("\nWrite the personal synthesis paragraph now.\n");

    let messages = [
        ChatMessage {
            role: Role::System,
            content: PERSONAL_SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user,
        },
    ];
    let resp = llm.complete(&messages).await?;
    Ok(SynthesisOutput {
        paragraph: resp.text.trim().to_owned(),
        cited_ids,
    })
}

const PERSONAL_SYSTEM: &str = r#"You extract the personal-life dimension of this person's inbox.
Write a dense 120-180 word paragraph. Think journalist briefing a CEO. Who, what, when. No filler. Specific names, dates, amounts.

Include:
- Who reached out and what they said (specific)
- Threads awaiting their reply (name the person, state why)
- Anyone who has gone quiet / relationship needing attention
- Personal events, invitations, commitments mentioned

Skip: automated receipts, newsletters, anything without a real human name.
Output: single paragraph, no bullet points, no headers."#;

// ── Pass 5 — Career synthesis ─────────────────────────────────────────────────

pub async fn run_pass5_career(
    personality_md: &str,
    rel_map: &[RelationshipEntry],
    batch: &[RankedEmail],
    envelope_map: &HashMap<&str, &EmailEnvelope>,
    body_map: &HashMap<String, String>,
    doc_summaries: &[String],
    llm: &dyn LlmProvider,
) -> Result<SynthesisOutput, BriefingsError> {
    if batch.is_empty() {
        return Ok(SynthesisOutput::empty(
            "Nothing notable in career inbox today.",
        ));
    }

    let mut user = String::new();
    push_personality(&mut user, personality_md);
    push_rel_map(&mut user, rel_map);
    push_doc_summaries(&mut user, doc_summaries);

    let mut cited_ids: Vec<String> = Vec::with_capacity(batch.len());
    user.push_str("# Career / business emails\n\n");
    for r in batch {
        push_email_block(&mut user, r, envelope_map, body_map);
        cited_ids.push(r.id.clone());
    }
    user.push_str("\nWrite the career synthesis paragraph now.\n");

    let messages = [
        ChatMessage {
            role: Role::System,
            content: CAREER_SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user,
        },
    ];
    let resp = llm.complete(&messages).await?;
    Ok(SynthesisOutput {
        paragraph: resp.text.trim().to_owned(),
        cited_ids,
    })
}

const CAREER_SYSTEM: &str = r#"You extract the career/business dimension of this inbox.
Dense 120-180 word paragraph. No filler.

Include:
- Open action items with deadlines (name the task + deadline)
- Project/deal status updates (be specific)
- Opportunities (job offers, partnerships, investor pings)
- Anything requiring a decision or response
- Key figures: amounts, dates, milestones
- Attached document findings (if any)

Skip: team chat noise, automated CI/deploy alerts, newsletters.
Output: single paragraph, no bullet points, no headers."#;

// ── Pass 6 — News & interests synthesis ──────────────────────────────────────

pub async fn run_pass6_news(
    personality_md: &str,
    batch: &[RankedEmail],
    envelope_map: &HashMap<&str, &EmailEnvelope>,
    body_map: &HashMap<String, String>,
    link_summary: &str,
    llm: &dyn LlmProvider,
) -> Result<SynthesisOutput, BriefingsError> {
    if batch.is_empty() && link_summary.trim().is_empty() {
        return Ok(SynthesisOutput::empty(
            "No notable news or world signal today.",
        ));
    }

    let mut user = String::new();
    push_personality(&mut user, personality_md);

    if !link_summary.trim().is_empty() {
        user.push_str("# Article summaries from linked content\n\n");
        user.push_str(link_summary.trim());
        user.push_str("\n\n");
    }

    let mut cited_ids: Vec<String> = Vec::with_capacity(batch.len());
    if !batch.is_empty() {
        user.push_str("# News / interest emails\n\n");
        for r in batch {
            push_email_block(&mut user, r, envelope_map, body_map);
            cited_ids.push(r.id.clone());
        }
    }

    user.push_str("\nWrite the news & interests synthesis paragraph now.\n");

    let messages = [
        ChatMessage {
            role: Role::System,
            content: NEWS_SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user,
        },
    ];
    let resp = llm.complete(&messages).await?;
    Ok(SynthesisOutput {
        paragraph: resp.text.trim().to_owned(),
        cited_ids,
    })
}

const NEWS_SYSTEM: &str = r#"You extract what's happening in the world relevant to THIS person.
Dense 100-150 word paragraph. No filler.

Include:
- Industry/world events mentioned in newsletters/articles they subscribe to
- Specific findings from linked articles (use link summaries)
- Tech/finance/culture news relevant to their interests and work
- Anything they track (companies, people, topics appearing in personality.md)

Skip: promotional emails, "check out our new feature" spam.
Output: single paragraph, no bullet points, no headers."#;

// ── Shared helpers ────────────────────────────────────────────────────────────

fn push_personality(out: &mut String, personality_md: &str) {
    if !personality_md.trim().is_empty() {
        out.push_str("# personality.md\n\n");
        out.push_str(personality_md.trim());
        out.push_str("\n\n");
    }
}

fn push_rel_map(out: &mut String, rel_map: &[RelationshipEntry]) {
    if rel_map.is_empty() {
        return;
    }
    out.push_str("# Relationship context\n\n");
    for r in rel_map {
        let note = if r.urgency_note.is_empty() {
            String::new()
        } else {
            format!(": {}", r.urgency_note)
        };
        let _ = writeln!(
            out,
            "{} <{}> — {}, {}{}",
            r.contact, r.address, r.relationship, r.status, note,
        );
    }
    out.push('\n');
}

fn push_doc_summaries(out: &mut String, docs: &[String]) {
    if docs.is_empty() {
        return;
    }
    out.push_str("# Attached document summaries\n\n");
    for d in docs {
        out.push_str(d.trim());
        out.push_str("\n\n");
    }
}

fn push_email_block(
    out: &mut String,
    ranked: &RankedEmail,
    envelope_map: &HashMap<&str, &EmailEnvelope>,
    body_map: &HashMap<String, String>,
) {
    let env = envelope_map.get(ranked.id.as_str());
    let from = env.map_or("Unknown", |e| e.from_display.as_str());
    let raw_subject = env.map_or("", |e| e.subject.as_str());
    let date_unix = env.map_or(0, |e| e.date_unix);

    // Sensitive-data scrub before any text reaches the LLM. We never
    // want OTP codes, JWTs, or API keys to round-trip through Groq /
    // Mixtral / OpenAI — even a stale verification code in the briefing
    // is a security incident.
    let (subject, _) = crate::redact::scrub(raw_subject);

    let _ = writeln!(
        out,
        "---\nid:{id}\nfrom:{from}\nsubject:{subj}\ndate:{date}\nurgency:{urg}\naction_needed:{act}",
        id = ranked.id,
        from = from,
        subj = subject,
        date = days_ago_str(date_unix),
        urg = ranked.urgency,
        act = ranked.action_needed,
    );

    if let Some(body) = body_map.get(&ranked.id) {
        let (body, _) = crate::redact::scrub(body.trim());
        let _ = writeln!(out, "body:\n{}", body);
    } else if let Some(snip) = env.map(|e| e.snippet.as_str()).filter(|s| !s.is_empty()) {
        let cleaned = snip.replace('\n', " ");
        let cleaned: String = cleaned.chars().take(250).collect();
        let (cleaned, _) = crate::redact::scrub(&cleaned);
        let _ = writeln!(out, "snippet:{}", cleaned);
    }
    out.push('\n');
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
