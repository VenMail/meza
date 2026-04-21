//! Three-card newscaster briefing.
//!
//! Given a user personality + their last 20 emails, produce exactly
//! three spoken flash-card briefings:
//!
//!   * **news** — what's happening in the world they follow (from
//!     newsletters, subscription updates, aggregators in their inbox).
//!   * **relationships** — who is reaching out, who needs a reply, who
//!     has gone quiet.
//!   * **career** — job / project / growth signals (interview mails,
//!     investor pings, deadlines, shipped things).
//!
//! The voice is a concise newscaster. Lead with the meat. No "here's
//! what I found" intros. Each card also exposes a `dive_in_prompt` —
//! suggested follow-up questions the user can say into the mic.

use mezaam_router::{ChatMessage, LlmProvider, Role};
use serde::{Deserialize, Serialize};

use crate::{types::EmailLite, BriefingsError};

/// The three fixed categories. Order is deterministic in every briefing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingCategory {
    News,
    Relationships,
    Career,
}

impl BriefingCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::News => "news",
            Self::Relationships => "relationships",
            Self::Career => "career",
        }
    }
}

/// One flash card. `spoken_line` is what the TTS engine reads aloud;
/// `body` is the expanded text the user can read on screen if the
/// briefing is not being played.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefingCard {
    pub id: String,
    pub category: BriefingCategory,
    pub headline: String,
    /// Full spoken paragraph — newscaster pace, 30-60 seconds of audio.
    /// Meat first; no "here is" intros; no sign-offs.
    pub spoken_line: String,
    /// Extended body for on-screen reading, 2-4 sentences.
    pub body: String,
    /// Thread ids from the source emails this card is grounded in.
    #[serde(default)]
    pub cited_email_ids: Vec<String>,
    /// 3 follow-up questions the user can say to dive in. Short, voice-shaped.
    #[serde(default)]
    pub dive_in_prompts: Vec<String>,
    /// 0..6 — drives character mood during playback.
    #[serde(default)]
    pub mood: u8,
}

/// The complete briefing — three cards plus a short intro.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefingSet {
    pub generated_at_unix: i64,
    /// Single sentence intro the assistant speaks before the cards.
    pub spoken_intro: String,
    pub cards: Vec<BriefingCard>,
}

const FLASHCARDS_SYSTEM: &str = r#"You are Meza, a calm and perceptive voice briefing assistant. You speak like a great newscaster: you lead with substance, you don't pad, you don't announce that you're about to say something, you just say it.

You will receive the user's personality.md and up to 20 recent emails. Produce exactly THREE flash-card briefings — one per category — covering what this user actually needs to hear right now.

Categories (in this order):
  1. "news"          — world / topical signal from newsletters, subscriptions, industry emails in their inbox. If the inbox has no genuine news signal, briefly state that and pivot to what is topical for them.
  2. "relationships" — personal and professional people reaching out. Who replied, who is waiting on them, who has gone quiet lately.
  3. "career"        — job, project, investor, interview, shipping, deadline signal. If a founder / engineer, lean into shipping + momentum. If an employee, lean into interviews / managers / team.

Output ONLY a JSON object with this exact shape:

{
  "spoken_intro": "one natural sentence, under 20 words",
  "cards": [
    {
      "id": "briefing-news",
      "category": "news",
      "headline": "short on-screen title, ≤ 10 words",
      "spoken_line": "the newscaster paragraph, 50-120 words, no salutations, no sign-offs",
      "body": "2-3 sentence on-screen summary, ≤ 60 words",
      "cited_email_ids": ["id1","id2"],
      "dive_in_prompts": ["What about X?", "Who sent the Y update?", "Any deadlines?"],
      "mood": 3
    },
    { ... "id":"briefing-relationships", "category":"relationships", ... },
    { ... "id":"briefing-career",        "category":"career",        ... }
  ]
}

Rules:
- Speak directly. No "Here's..." / "So..." / "Today...". Start with the subject.
- Never invent facts. Ground every claim in a provided email and list its id in cited_email_ids.
- If a category has no signal, keep the card but say plainly what's quiet ("Nothing new from your people in the last day.") and suggest one small action.
- 3 dive_in_prompts per card. Natural spoken follow-ups the user might ask.
- mood mapping: 0=idle, 1=gentle, 2=joy, 3=focused, 4=concerned, 5=celebrate, 6=thinking.
- Output must be valid JSON and NOTHING else. No code fences. No leading text.
"#;

/// Produce the briefing set. `personality_md` may be empty — the LLM
/// will degrade gracefully, but quality is much better with it.
pub async fn generate_flashcards(
    personality_md: &str,
    recent_emails: &[EmailLite],
    llm: &dyn LlmProvider,
    now_unix: i64,
) -> Result<BriefingSet, BriefingsError> {
    if recent_emails.is_empty() {
        return Err(BriefingsError::InsufficientSignal {
            got: 0,
            need: 3,
        });
    }

    let mut emails = recent_emails.to_vec();
    for e in emails.iter_mut() {
        e.truncate_snippet(200);
    }

    let user_prompt = render_flashcards_prompt(personality_md, &emails);

    // Prefer JSON-mode when available. We route through the provider
    // trait here to keep this crate provider-agnostic; the gateway can
    // pass a Groq-typed provider in and downcast if JSON-mode is needed.
    let messages = [
        ChatMessage {
            role: Role::System,
            content: FLASHCARDS_SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user_prompt,
        },
    ];

    let resp = llm.complete(&messages).await?;
    let parsed = parse_flashcards(&resp.text, now_unix)?;
    Ok(parsed)
}

fn render_flashcards_prompt(personality: &str, emails: &[EmailLite]) -> String {
    let mut out = String::with_capacity(6_000);
    if !personality.trim().is_empty() {
        out.push_str("# personality.md\n\n");
        out.push_str(personality.trim());
        out.push_str("\n\n");
    }
    out.push_str("# Recent emails (most recent first)\n\n");
    for (i, e) in emails.iter().enumerate() {
        let tag = if e.is_news_or_bulk { " [bulk/news]" } else { "" };
        let snip = if e.snippet.is_empty() {
            String::new()
        } else {
            format!("\n    snippet: {}", e.snippet.replace('\n', " "))
        };
        out.push_str(&format!(
            "{n}. id: {id}{tag}\n    from: {from}\n    subject: {subj}{snip}\n",
            n = i + 1,
            id = e.id,
            tag = tag,
            from = e.from_display,
            subj = e.subject,
        ));
    }
    out.push_str("\nReturn the JSON object now. No code fences. No extra text.\n");
    out
}

fn parse_flashcards(raw: &str, now_unix: i64) -> Result<BriefingSet, BriefingsError> {
    let trimmed = strip_code_fences(raw.trim());

    // Try whole-document parse first. If that fails, scan for the first
    // balanced {...} JSON block and parse that.
    let val: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => {
            let block = extract_json_object(trimmed).ok_or_else(|| {
                BriefingsError::Parse("no JSON object found in response".into())
            })?;
            serde_json::from_str(block)
                .map_err(|e| BriefingsError::Parse(format!("{e}: {}", block.chars().take(200).collect::<String>())))?
        }
    };

    let spoken_intro = val["spoken_intro"]
        .as_str()
        .unwrap_or("Here's your briefing.")
        .trim()
        .to_owned();

    let cards_raw = val["cards"]
        .as_array()
        .ok_or_else(|| BriefingsError::Parse("missing 'cards' array".into()))?;

    let mut cards = Vec::with_capacity(3);
    for c in cards_raw {
        let category = match c["category"].as_str().unwrap_or("") {
            "news" => BriefingCategory::News,
            "relationships" => BriefingCategory::Relationships,
            "career" => BriefingCategory::Career,
            other => {
                tracing::debug!(category = other, "unknown briefing category — skipping");
                continue;
            }
        };
        let card = BriefingCard {
            id: c["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("briefing-{}", category.as_str())),
            category,
            headline: c["headline"].as_str().unwrap_or("").to_owned(),
            spoken_line: c["spoken_line"].as_str().unwrap_or("").trim().to_owned(),
            body: c["body"].as_str().unwrap_or("").to_owned(),
            cited_email_ids: c["cited_email_ids"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            dive_in_prompts: c["dive_in_prompts"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            mood: c["mood"].as_u64().unwrap_or(3).min(6) as u8,
        };
        cards.push(card);
    }

    if cards.is_empty() {
        return Err(BriefingsError::Parse("no valid cards in response".into()));
    }

    // Ensure the canonical order: news → relationships → career.
    cards.sort_by_key(|c| match c.category {
        BriefingCategory::News => 0,
        BriefingCategory::Relationships => 1,
        BriefingCategory::Career => 2,
    });

    Ok(BriefingSet {
        generated_at_unix: now_unix,
        spoken_intro,
        cards,
    })
}

fn strip_code_fences(s: &str) -> &str {
    let t = s.trim();
    if let Some(rest) = t.strip_prefix("```json") {
        rest.trim_start().trim_end_matches("```").trim()
    } else if let Some(rest) = t.strip_prefix("```") {
        rest.trim_start().trim_end_matches("```").trim()
    } else {
        t
    }
}

fn extract_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let bytes = s.as_bytes();
    let mut depth = 0_i32;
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

// ── Ask-about-card (voice dive-in) ────────────────────────────────────────

const ASK_SYSTEM: &str = r#"You are Meza, a calm voice assistant. The user just heard one of your briefing cards and is asking a follow-up out loud. Answer like a newscaster answering a studio question: direct, specific, ≤ 40 words. Use only the card + personality + cited email ids as evidence. If you don't know, say so in one sentence and suggest what would answer it. No preamble. No "great question". Just answer."#;

/// Handle a voice dive-in on a single card. Returns the spoken answer.
pub async fn ask_about_card(
    card: &BriefingCard,
    question: &str,
    personality_md: &str,
    cited_emails: &[EmailLite],
    llm: &dyn LlmProvider,
) -> Result<String, BriefingsError> {
    let q = question.trim();
    if q.is_empty() {
        return Err(BriefingsError::Parse("empty question".into()));
    }

    let mut user = String::with_capacity(2_000);
    if !personality_md.trim().is_empty() {
        user.push_str("# personality.md\n");
        user.push_str(personality_md.trim());
        user.push_str("\n\n");
    }
    user.push_str(&format!(
        "# card (category={cat})\nheadline: {head}\nspoken_line: {spoken}\nbody: {body}\n\n",
        cat = card.category.as_str(),
        head = card.headline,
        spoken = card.spoken_line,
        body = card.body,
    ));
    if !cited_emails.is_empty() {
        user.push_str("# cited emails\n");
        for e in cited_emails {
            user.push_str(&format!(
                "- id={id} from={from} subject={subj}\n",
                id = e.id,
                from = e.from_display,
                subj = e.subject
            ));
        }
        user.push('\n');
    }
    user.push_str(&format!("# question\n{q}\n\nAnswer now — ≤ 40 words, no preamble.\n"));

    let messages = [
        ChatMessage {
            role: Role::System,
            content: ASK_SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user,
        },
    ];

    let resp = llm.complete(&messages).await?;
    Ok(resp.text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_strips_code_fences() {
        let raw = "```json\n{\"spoken_intro\":\"hi\",\"cards\":[{\"id\":\"a\",\"category\":\"news\",\"headline\":\"h\",\"spoken_line\":\"s\",\"body\":\"b\",\"cited_email_ids\":[],\"dive_in_prompts\":[],\"mood\":3}]}\n```";
        let set = parse_flashcards(raw, 0).unwrap();
        assert_eq!(set.cards.len(), 1);
        assert_eq!(set.cards[0].category, BriefingCategory::News);
    }

    #[test]
    fn parse_recovers_from_noise_around_json() {
        let raw = "Here is the briefing:\n{\"spoken_intro\":\"ok\",\"cards\":[{\"id\":\"a\",\"category\":\"career\",\"headline\":\"h\",\"spoken_line\":\"s\",\"body\":\"b\",\"cited_email_ids\":[\"m1\"],\"dive_in_prompts\":[\"x?\"],\"mood\":2}]}\nEND";
        let set = parse_flashcards(raw, 100).unwrap();
        assert_eq!(set.cards[0].category, BriefingCategory::Career);
        assert_eq!(set.generated_at_unix, 100);
    }

    #[test]
    fn cards_are_sorted_news_relationships_career() {
        let raw = r#"{"spoken_intro":"","cards":[
            {"id":"c","category":"career","headline":"","spoken_line":"","body":"","cited_email_ids":[],"dive_in_prompts":[],"mood":0},
            {"id":"n","category":"news","headline":"","spoken_line":"","body":"","cited_email_ids":[],"dive_in_prompts":[],"mood":0},
            {"id":"r","category":"relationships","headline":"","spoken_line":"","body":"","cited_email_ids":[],"dive_in_prompts":[],"mood":0}
        ]}"#;
        let set = parse_flashcards(raw, 0).unwrap();
        assert_eq!(set.cards[0].category, BriefingCategory::News);
        assert_eq!(set.cards[1].category, BriefingCategory::Relationships);
        assert_eq!(set.cards[2].category, BriefingCategory::Career);
    }
}
