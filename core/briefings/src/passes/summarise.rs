//! Pass 2 — Document summarisation (conditional, parallel).
//! Pass 3 — Link content summarisation (conditional).
//!
//! Both passes are skipped when there is no content to summarise.

use mezaam_router::{ChatMessage, LlmProvider, Role};

use crate::BriefingsError;

// ── Pass 2: document summaries ────────────────────────────────────────────────

/// Summarise long documents in parallel (up to 5 at once).
/// Each tuple is `(filename, extracted_text)`.
/// Returns one short paragraph per document.
pub async fn run_pass2_docs(
    llm: &dyn LlmProvider,
    docs: &[(String, String)],
) -> Result<Vec<String>, BriefingsError> {
    let futs: Vec<_> = docs
        .iter()
        .take(5)
        .map(|(name, text)| summarise_doc(llm, name, text))
        .collect();

    let results = futures::future::join_all(futs).await;
    let summaries: Vec<String> = results.into_iter().flatten().collect();

    if summaries.is_empty() {
        return Err(BriefingsError::Parse(
            "pass2: no doc summaries produced".into(),
        ));
    }
    Ok(summaries)
}

async fn summarise_doc(llm: &dyn LlmProvider, filename: &str, text: &str) -> Option<String> {
    let user = format!(
        "Document: {filename}\n\n{text}\n\nSummarise in 4-6 dense sentences. Extract: key decisions, figures, dates, action items, people. If proposal/contract: what is asked + the number + deadline. If report/deck: headline finding + supporting numbers. No fluff. No transitions. Just facts."
    );
    let messages = [
        ChatMessage {
            role: Role::System,
            content: DOC_SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user,
        },
    ];
    llm.complete(&messages)
        .await
        .ok()
        .map(|r| format!("[Document: {}]\n{}", filename, r.text.trim()))
}

const DOC_SYSTEM: &str =
    "You summarise documents attached to emails. Be a journalist: who, what, when, how much. Dense. No filler.";

// ── Pass 3: link summaries ────────────────────────────────────────────────────

/// Summarise all link contents, batched 8 per LLM call.
///
/// Returns one `(url, summary)` tuple per input link — the URL survives
/// the pass and downstream renders (numbered list, card source badges)
/// get structured data for free rather than having to scrape it back out
/// of a concatenated paragraph.
///
/// A single entry may be returned on batch parse failure: the raw LLM
/// text under a `"multiple"` url — better than losing the whole batch.
pub async fn run_pass3_links(
    llm: &dyn LlmProvider,
    links: &[(String, String)],
) -> Result<Vec<(String, String)>, BriefingsError> {
    if links.is_empty() {
        return Ok(Vec::new());
    }

    let mut out: Vec<(String, String)> = Vec::with_capacity(links.len());
    for chunk in links.chunks(8) {
        match summarise_links_batch(llm, chunk).await {
            Ok(pairs) => out.extend(pairs),
            Err(e) => {
                tracing::warn!("pass3 batch failed: {e}");
            }
        }
    }

    Ok(out)
}

/// Prompt one batch. The LLM is asked to emit a single JSON object
/// keyed by url → summary so we can parse the mapping back into tuples
/// without fragile heuristics.
async fn summarise_links_batch(
    llm: &dyn LlmProvider,
    links: &[(String, String)],
) -> Result<Vec<(String, String)>, BriefingsError> {
    let mut user = String::from(
        "For each article below, write a 2-3 sentence summary: headline finding + key fact + why it matters. No fluff.\n\nReturn a single JSON object keyed by URL:\n{\n  \"https://example.com/a\": \"headline finding ...\",\n  ...\n}\nOnly JSON. No prose around it.\n\n"
    );
    for (url, text) in links {
        user.push_str(&format!("URL: {url}\n{text}\n\n---\n\n"));
    }

    let messages = [
        ChatMessage {
            role: Role::System,
            content: LINK_SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user,
        },
    ];
    let resp = llm.complete(&messages).await?;
    let text = resp.text.trim();

    if let Some(map) = parse_url_map(text) {
        // Preserve input order, fill missing with empty so downstream
        // still sees every URL we fetched.
        let mut out: Vec<(String, String)> = Vec::with_capacity(links.len());
        for (url, _) in links {
            let summary = map.get(url).cloned().unwrap_or_default();
            out.push((url.clone(), summary));
        }
        return Ok(out);
    }

    // Parse failure — return raw text against the first URL so the
    // content still reaches Pass 6. Downstream tolerates missing urls.
    tracing::debug!("pass3: JSON parse failed, falling back to raw text");
    let first_url = links[0].0.clone();
    Ok(vec![(first_url, text.to_owned())])
}

fn parse_url_map(raw: &str) -> Option<std::collections::HashMap<String, String>> {
    let trimmed = raw
        .strip_prefix("```json")
        .unwrap_or(raw)
        .strip_prefix("```")
        .unwrap_or(raw)
        .trim_end_matches("```")
        .trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    let slice = &trimmed[start..=end];
    let val: serde_json::Value = serde_json::from_str(slice).ok()?;
    let obj = val.as_object()?;
    Some(
        obj.iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
            .collect(),
    )
}

const LINK_SYSTEM: &str =
    "You summarise web articles fetched from email links. Dense. Journalist style. What happened, the key number, why it matters. Output JSON only.";

/// Render `(url, summary)` pairs into the numbered block Pass 6 consumes.
/// Kept public so pipeline.rs can render without a third module.
pub fn render_link_summaries(pairs: &[(String, String)]) -> String {
    if pairs.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(pairs.iter().map(|(u, s)| u.len() + s.len() + 16).sum());
    for (i, (url, summary)) in pairs.iter().enumerate() {
        let s = summary.trim();
        if s.is_empty() {
            continue;
        }
        out.push_str(&format!("[{n}] {url} — {s}\n", n = i + 1));
    }
    out.trim().to_owned()
}
