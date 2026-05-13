//! Three-card newscaster briefing — types and fallback single-pass generation.
//!
//! The main production path goes through `pipeline::run`. This module
//! keeps the `BriefingCard` / `BriefingSet` wire types and exports
//! `generate_flashcards` which is used by tests and the "pre-supplied
//! emails" fallback in the gateway.
//!
//! Categories (updated):
//!   * **personal**       — family, friends, close contacts
//!   * **career**         — work, business, projects, obligations
//!   * **news_interests** — world, industry, topics they follow

use mezaam_router::{ChatMessage, LlmProvider, Role};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{types::EmailLite, BriefingsError};

// ── Category enum ─────────────────────────────────────────────────────────────

/// The three fixed briefing categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingCategory {
    Personal,
    Career,
    NewsInterests,
}

impl BriefingCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Career => "career",
            Self::NewsInterests => "news_interests",
        }
    }
}

// ── Card + set types ──────────────────────────────────────────────────────────

/// A named-contact one-clause atom: "Marcel ready to commit", "Susan asked
/// for $150K". Surfaced inline in the card summary; tap drills to the
/// underlying mail.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamedAtom {
    /// Voice tag from relationships.md ("Marcel"), not the full name.
    pub contact: String,
    /// ≤8-word verb-led clause.
    pub atom: String,
    pub mail_id: String,
    /// Why this atom was promoted out of the grouped tail.
    #[serde(default)]
    pub reason_tier: ReasonTier,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReasonTier {
    Action,
    ActiveThread,
    OpenAsk,
    CheckIn,
}

impl Default for ReasonTier {
    fn default() -> Self {
        Self::Action
    }
}

/// Sender geography decoded from the Received chain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GeoTag {
    pub country: Option<String>,
    pub city: Option<String>,
}

/// A rolled-up cluster: "checking in (3): Daniel, Aileen, Patrick" or
/// "new founders, Lagos (5)".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupedAtom {
    pub label: String,
    pub count: u32,
    /// Up to ~5 names for known-contact groups; absent for unknown groups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
    /// Country / city for unknown-contact geographic groups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geo: Option<GeoTag>,
    pub mail_ids: Vec<String>,
}

/// One day-bucket of a card's content. A card always has ≥1 bucket;
/// multi-bucket only when volume>cap or last_visit>24h.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayBucket {
    pub day_label: String,
    pub day_start_unix: i64,
    pub day_end_unix: i64,
    /// True count of category mails in this bucket.
    pub mail_count_total: u32,
    /// What we actually surfaced (≤ user-configured cap, default 20).
    pub mail_count_shown: u32,
    /// ≤150 char dense screen summary, drawn from atoms.
    pub summary_150: String,
    #[serde(default)]
    pub named_atoms: Vec<NamedAtom>,
    #[serde(default)]
    pub grouped_atoms: Vec<GroupedAtom>,
    /// Importance-sorted ids of every mail contributing.
    #[serde(default)]
    pub source_mail_ids: Vec<String>,
    /// ≤3 names for the card-header chip.
    #[serde(default)]
    pub top_senders: Vec<String>,
}

/// Recommended action kind for a briefing card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendedActionKind {
    Reply,
    ReplyAll,
    Decline,
    AcceptMeeting,
    ProposeTime,
    Archive,
    Snooze,
    Unsubscribe,
    ForwardTo,
    MarkDone,
}

/// Confidence level for a recommended action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionRisk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackState {
    Unreviewed,
    Approved,
    Edited,
    Rejected,
}

impl Default for FeedbackState {
    fn default() -> Self {
        Self::Unreviewed
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderOpPlan {
    pub provider: String,
    pub op: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoPlan {
    pub available: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionPlan {
    pub id: String,
    #[serde(rename = "type")]
    pub action_type: String,
    pub risk: ActionRisk,
    pub confidence: Confidence,
    pub requires_approval: bool,
    #[serde(default)]
    pub recipients: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    #[serde(default)]
    pub provider_ops: Vec<ProviderOpPlan>,
    #[serde(default)]
    pub citations: Vec<String>,
    pub reasoning_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_plan: Option<UndoPlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<i64>,
    #[serde(default)]
    pub feedback_state: FeedbackState,
}

/// A recommended action attached to a briefing card.
/// Mirrors the gateway-side type so the client can render
/// [RecommendedActionCard] without conversion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecommendedAction {
    pub kind: RecommendedActionKind,
    /// Plain-language verb shown as the card header
    /// ("Reply to George", "Decline politely").
    pub verb_label: String,
    /// 1–3 sentence draft body. `None` for non-prose actions
    /// (archive, snooze, unsubscribe).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_draft: Option<String>,
    /// Why this action was suggested. Surfaced behind the "Why?"
    /// disclosure for auditability.
    pub rationale: String,
    pub confidence: Confidence,
    /// Stable action contract for review queues, audit ledgers, and
    /// provider execution. Older clients can ignore this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_plan: Option<ActionPlan>,
}

/// One briefing flash card.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefingCard {
    pub id: String,
    pub category: BriefingCategory,
    pub headline: String,
    /// Full spoken paragraph for TTS. Meat first, no intros.
    pub spoken_line: String,
    /// 2-3 sentence on-screen summary. Kept for backwards-compat; new
    /// clients should prefer `day_buckets[…].summary_150`.
    pub body: String,
    /// Message ids this card is grounded in.
    #[serde(default)]
    pub cited_email_ids: Vec<String>,
    /// 3 suggested follow-up questions.
    #[serde(default)]
    pub dive_in_prompts: Vec<String>,
    /// 0-6 mood index driving character animation.
    #[serde(default)]
    pub mood: u8,
    /// One bucket per day surfaced (today / yesterday / earlier). Always
    /// at least one entry on cards generated by the new pipeline; older
    /// clients that don't render this gracefully ignore the field.
    #[serde(default)]
    pub day_buckets: Vec<DayBucket>,
    /// Optional recommended action for the highest-priority mail in
    /// this card. When present, the client surfaces a
    /// [RecommendedActionCard] beneath the briefing card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_action: Option<RecommendedAction>,
}

/// Complete briefing — three cards plus a short spoken intro.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefingSet {
    pub generated_at_unix: i64,
    /// Unix seconds of the *previous* briefing the user saw, when known.
    /// Lets the UI render "since 09:42" / "since yesterday" headers
    /// without keeping its own clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_briefing_unix: Option<i64>,
    pub spoken_intro: String,
    pub cards: Vec<BriefingCard>,
}

// ── Fallback single-pass generation (testing / pre-supplied emails) ───────────

const FLASHCARDS_SYSTEM: &str = r#"You are Meza, a calm and perceptive voice briefing assistant. You speak like a great newscaster: lead with substance, no pad, no "here's what I found", just say it.

You will receive the user's personality.md and recent emails. Produce exactly THREE flash-card briefings — one per category — covering what this user needs to hear right now.

Categories (in this order):
  1. "personal"       — people in their life: family, friends, close contacts, social
  2. "career"         — work, business, projects, investor, interview, deadline signal
  3. "news_interests" — world / industry signal from newsletters, subscriptions, articles

Output ONLY a JSON object:
{
  "spoken_intro": "one natural sentence, under 20 words",
  "cards": [
    {
      "id": "briefing-personal",
      "category": "personal",
      "headline": "short on-screen title ≤10 words",
      "spoken_line": "newscaster paragraph 50-120 words, no salutations, no sign-offs",
      "body": "2-3 sentence on-screen summary ≤60 words",
      "cited_email_ids": ["id1","id2"],
      "dive_in_prompts": ["What about X?", "Who sent Y?", "Any deadlines?"],
      "mood": 3
    },
    { "id":"briefing-career",        "category":"career",        ... },
    { "id":"briefing-news-interests","category":"news_interests", ... }
  ]
}

Rules:
- No "Here's..." / "So..." / "Today...". Start with the subject.
- Never invent facts. Ground every claim in a provided email.
- 3 dive_in_prompts per card. Natural spoken follow-ups.
- mood: 0=idle 1=gentle 2=joy 3=focused 4=concerned 5=celebrate 6=thinking
- Output valid JSON ONLY. No code fences.
"#;

/// Fallback single-pass briefing (no Gmail fetch, no pipeline).
/// Used when `emails` are pre-supplied in the request (testing / Venmail path).
pub async fn generate_flashcards(
    personality_md: &str,
    recent_emails: &[EmailLite],
    llm: &dyn LlmProvider,
    now_unix: i64,
) -> Result<BriefingSet, BriefingsError> {
    if recent_emails.is_empty() {
        return Err(BriefingsError::InsufficientSignal { got: 0, need: 3 });
    }

    let mut emails = recent_emails.to_vec();
    for e in emails.iter_mut() {
        e.truncate_snippet(200);
    }

    let user_prompt = render_prompt(personality_md, &emails);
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
    crate::passes::cards::parse_briefing_set(&resp.text, now_unix)
}

fn render_prompt(personality: &str, emails: &[EmailLite]) -> String {
    let mut out = String::with_capacity(6_000);
    if !personality.trim().is_empty() {
        out.push_str("# personality.md\n\n");
        out.push_str(personality.trim());
        out.push_str("\n\n");
    }
    out.push_str("# Recent emails (most recent first)\n\n");
    for (i, e) in emails.iter().enumerate() {
        let tag = if e.is_news_or_bulk {
            " [bulk/news]"
        } else {
            ""
        };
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
    out.push_str("\nReturn the JSON object now. No code fences.\n");
    out
}

// ── Ask-about-card (voice dive-in) ────────────────────────────────────────────

const ASK_SYSTEM: &str = r#"You are Meza, a calm voice assistant. The user just heard one of your briefing cards and is asking a follow-up out loud. Answer like a newscaster answering a studio question: direct, specific, ≤40 words. Use only the card + personality + cited email ids as evidence. If you don't know, say so in one sentence and suggest what would answer it. No preamble. No "great question". Just answer."#;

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
    user.push_str(&format!(
        "# question\n{q}\n\nAnswer now — ≤40 words, no preamble.\n"
    ));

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

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passes::cards::parse_briefing_set;

    fn make_card_json(id: &str, cat: &str) -> String {
        format!(
            r#"{{"id":"{id}","category":"{cat}","headline":"h","spoken_line":"s","body":"b","cited_email_ids":[],"dive_in_prompts":[],"mood":3}}"#
        )
    }

    #[test]
    fn parse_strips_code_fences() {
        let card = make_card_json("a", "personal");
        let raw = format!("```json\n{{\"spoken_intro\":\"hi\",\"cards\":[{card}]}}\n```");
        let set = parse_briefing_set(&raw, 0).unwrap();
        assert_eq!(set.cards.len(), 1);
        assert_eq!(set.cards[0].category, BriefingCategory::Personal);
    }

    #[test]
    fn parse_recovers_from_noise_around_json() {
        let card = make_card_json("a", "career");
        let raw =
            format!("Here is the briefing:\n{{\"spoken_intro\":\"ok\",\"cards\":[{card}]}}\nEND");
        let set = parse_briefing_set(&raw, 100).unwrap();
        assert_eq!(set.cards[0].category, BriefingCategory::Career);
        assert_eq!(set.generated_at_unix, 100);
    }

    #[test]
    fn cards_sorted_personal_career_news() {
        let raw = format!(
            r#"{{"spoken_intro":"","cards":[{},{},{}]}}"#,
            make_card_json("c", "career"),
            make_card_json("n", "news_interests"),
            make_card_json("p", "personal"),
        );
        let set = parse_briefing_set(&raw, 0).unwrap();
        assert_eq!(set.cards[0].category, BriefingCategory::Personal);
        assert_eq!(set.cards[1].category, BriefingCategory::Career);
        assert_eq!(set.cards[2].category, BriefingCategory::NewsInterests);
    }

    #[test]
    fn backwards_compat_old_category_names() {
        let raw = format!(
            r#"{{"spoken_intro":"","cards":[{},{},{}]}}"#,
            make_card_json("n", "news"),
            make_card_json("r", "relationships"),
            make_card_json("c", "career"),
        );
        let set = parse_briefing_set(&raw, 0).unwrap();
        // "news" → NewsInterests, "relationships" → Personal
        assert!(set
            .cards
            .iter()
            .any(|c| c.category == BriefingCategory::Personal));
        assert!(set
            .cards
            .iter()
            .any(|c| c.category == BriefingCategory::NewsInterests));
        assert!(set
            .cards
            .iter()
            .any(|c| c.category == BriefingCategory::Career));
    }
}
