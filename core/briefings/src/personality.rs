//! Personality builder — distills a user's identity into a short
//! markdown document the briefings layer can condition on.
//!
//! Input: ~20 "important" emails (non news / non newsletter) + up to 40
//! most-recent emails for recency signal. Output: `personality.md` —
//! ≤ 400 words, six clearly-labelled sections.

use mezaam_router::{ChatMessage, LlmProvider, Role};
use serde::{Deserialize, Serialize};

use crate::{types::EmailLite, BriefingsError};

/// The personality document — returned to the client to cache locally
/// so subsequent briefing calls can pass it back without a rebuild.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalityDoc {
    /// Markdown content. ≤ 400 words, six sections.
    pub markdown: String,
    /// Monotonically increasing version (clients bump on rebuild).
    pub version: u32,
    /// Unix seconds.
    pub generated_at_unix: i64,
    /// Count of emails fed into the build.
    pub emails_analyzed: usize,
}

/// System prompt — writes a crisp personality for the user, focused on
/// what a companion assistant needs to be useful. The output MUST be
/// markdown with fixed section headers so downstream briefings can
/// reliably extract pieces if needed.
const SYSTEM_PROMPT: &str = r#"You are an expert at inferring a person's identity, role, relationships, and concerns from their recent email. You write a short markdown "personality.md" that a voice assistant will use to speak to this person like it actually knows them.

Output rules:
- Plain markdown, ≤ 400 words, no preamble, no closing note.
- Use these six section headers verbatim (## ...):
  ## Who they are
  ## What they are working on
  ## Who matters to them
  ## How they communicate
  ## Current themes and pressures
  ## How to speak to them
- Every claim must be grounded in the emails — never invent facts.
- Skip sections with no signal rather than padding.
- British-neutral English. No emojis. No exclamation marks.
- "How to speak to them" is the voice rubric: tone, pace, verbosity the assistant should adopt.
"#;

/// Build the personality document. `important_emails` should be the
/// LLM-facing filtered set (newsletters / promo / noise removed).
/// `recent_emails` is the raw recent list (up to 40) for recency signal.
///
/// Both lists can overlap — the prompt asks the model to reconcile.
pub async fn build_personality(
    important_emails: &[EmailLite],
    recent_emails: &[EmailLite],
    llm: &dyn LlmProvider,
    now_unix: i64,
) -> Result<PersonalityDoc, BriefingsError> {
    if important_emails.is_empty() && recent_emails.is_empty() {
        return Err(BriefingsError::InsufficientSignal {
            got: 0,
            need: 5,
        });
    }

    let mut important = important_emails.to_vec();
    let mut recent = recent_emails.to_vec();
    for e in important.iter_mut() {
        e.truncate_snippet(260);
    }
    for e in recent.iter_mut() {
        e.truncate_snippet(160);
    }

    let user_prompt = render_user_prompt(&important, &recent);

    let messages = [
        ChatMessage {
            role: Role::System,
            content: SYSTEM_PROMPT.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user_prompt,
        },
    ];

    let resp = llm.complete(&messages).await?;
    let md = resp.text.trim().to_owned();

    if !md.contains("## ") {
        return Err(BriefingsError::Parse(
            "no markdown sections in personality output".into(),
        ));
    }

    let emails_analyzed = important.len().max(recent.len());

    Ok(PersonalityDoc {
        markdown: md,
        version: 1,
        generated_at_unix: now_unix,
        emails_analyzed,
    })
}

fn render_user_prompt(important: &[EmailLite], recent: &[EmailLite]) -> String {
    let mut out = String::with_capacity(8_000);
    out.push_str("# Important emails (non-news, non-bulk)\n\n");
    for (i, e) in important.iter().enumerate() {
        out.push_str(&render_email(i + 1, e));
    }
    out.push_str("\n# Most-recent emails (raw, mixed)\n\n");
    for (i, e) in recent.iter().enumerate() {
        out.push_str(&render_email(i + 1, e));
    }
    out.push_str(
        "\nWrite the personality.md now. Only the markdown, no extra text.\n",
    );
    out
}

fn render_email(n: usize, e: &EmailLite) -> String {
    let snippet = if e.snippet.is_empty() {
        String::new()
    } else {
        format!("\n    snippet: {}", e.snippet.replace('\n', " "))
    };
    format!(
        "{n}. from: {from}\n    subject: {subj}{snip}\n",
        from = e.from_display,
        subj = e.subject,
        snip = snippet,
    )
}
