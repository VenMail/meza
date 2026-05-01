//! Pass 7 — Final briefing card generation.
//!
//! Takes the three synthesis paragraphs + relationship map and produces
//! the `BriefingSet` wire format with caveman-style spoken cards.
//!
//! **Citation policy.** Earlier revisions asked the LLM to emit
//! `cited_email_ids` in its output JSON. Since Pass 7 only sees
//! plain-text synthesis paragraphs (email IDs appear inside them as
//! `id:xxx` substrings, but they're not structured input), the LLM
//! hallucinated IDs that did not match the Gmail fetch set, breaking
//! dive-in lookups and poisoning the dedup ledger. The LLM is now
//! out of the citation loop: `cited_ids_by_category` is passed in by
//! the pipeline (every email that fed a synthesis pass for that
//! category) and injected onto cards after parse.

use std::collections::HashMap;

use mezaam_router::{ChatMessage, LlmProvider, Role};

use crate::{
    flashcards::{BriefingCard, BriefingCategory, BriefingSet, DayBucket, GroupedAtom, NamedAtom},
    types::RelationshipEntry,
    BriefingsError,
};

/// `Pass 7` is no longer in charge of structure. The atomize pre-pass
/// owns the `(named, grouped)` split and writes a deterministic fallback
/// `summary_150`. Pass 7's job is purely **prose polish**: rewrite the
/// fallback into a tighter on-screen line, write the spoken paragraph
/// and the headline. If the LLM call fails we keep the fallback prose
/// — no card ever ships blank.
pub async fn run(
    personality_md: &str,
    personal_para: &str,
    career_para: &str,
    news_para: &str,
    rel_map: &[RelationshipEntry],
    now_unix: i64,
    cited_ids_by_category: &HashMap<BriefingCategory, Vec<String>>,
    atoms_by_category: &HashMap<BriefingCategory, Vec<DayBucket>>,
    llm: &dyn LlmProvider,
) -> Result<BriefingSet, BriefingsError> {
    let user = build_prompt(
        personality_md,
        personal_para,
        career_para,
        news_para,
        rel_map,
        atoms_by_category,
        now_unix,
    );

    let messages = [
        ChatMessage {
            role: Role::System,
            content: SYSTEM.to_owned(),
        },
        ChatMessage {
            role: Role::User,
            content: user,
        },
    ];

    let resp = llm.complete(&messages).await?;
    let mut set = parse_briefing_set(&resp.text, now_unix)?;
    inject_cited_ids(&mut set, cited_ids_by_category);
    splice_atom_buckets(&mut set, atoms_by_category);
    Ok(set)
}

/// Attach the atomize pre-pass output to each card. The LLM-emitted
/// `summary_150` overwrites the freshest bucket's deterministic
/// fallback so the on-screen line reads like a person wrote it; older
/// buckets keep the fallback prose because Pass 7 only writes one
/// summary per card to keep the prompt small and fast.
pub fn splice_atom_buckets(
    set: &mut BriefingSet,
    atoms_by_category: &HashMap<BriefingCategory, Vec<DayBucket>>,
) {
    for card in &mut set.cards {
        let Some(buckets) = atoms_by_category.get(&card.category).cloned() else {
            continue;
        };
        if buckets.is_empty() {
            continue;
        }
        let mut buckets = buckets;
        if !card.body.trim().is_empty() {
            // The LLM's polished line lives in `body` until we promote
            // it onto the freshest bucket. After this swap, `body`
            // mirrors the same string so older clients still render
            // something usable.
            buckets[0].summary_150 = clip_chars(card.body.trim(), 150);
        }
        card.body = buckets[0].summary_150.clone();
        card.day_buckets = buckets;
    }
}

fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    s.chars().take(max).collect()
}

/// Overwrite every card's `cited_email_ids` with the deterministic set
/// collected by the pipeline. Called both on the success path and from
/// the Pass 7 fallback so the dedup ledger always records real IDs.
pub fn inject_cited_ids(
    set: &mut BriefingSet,
    cited_ids_by_category: &HashMap<BriefingCategory, Vec<String>>,
) {
    for card in &mut set.cards {
        card.cited_email_ids = cited_ids_by_category
            .get(&card.category)
            .cloned()
            .unwrap_or_default();
    }
}

// ── Prompt ────────────────────────────────────────────────────────────────────

const SYSTEM: &str = r#"You are Meza. You polish three briefing cards into a clean voice + screen surface.

The runtime has already done the hard work: it has selected the mails, named the contacts, written the deterministic atom list, and pre-rendered a fallback summary string for each card. Your job is to take those atoms — and ONLY those atoms — and write three things per card:

1. `headline`    — ≤8 word on-screen title.
2. `body`        — ≤150 char dense single line. Reads like a great Apple Mail summary chip. Names and facts only — no filler, no "today", no "here is".
3. `spoken_line` — 40-80 word newscaster paragraph that reads aloud like a tight studio update. Names first. No salutations, no sign-offs, no "today".

You also write:
4. `spoken_intro`     — one sentence ≤15 words, warm not cheesy.
5. `dive_in_prompts`  — exactly 3 short questions the user might ask after hearing the card.
6. `mood`             — 0=idle 1=gentle 2=joy 3=focused 4=concerned 5=celebrate 6=thinking.

VOICE = caveman journalist. Dense, factual, specific. Cut every filler word.
Good: "Marcel ready to commit on the fellowship. Susan circled back on the 150K bridge."
Bad:  "It looks like Marcel has confirmed his commitment to the fellowship."

OUTPUT JSON only, no code fences:
{
  "spoken_intro": "...",
  "cards": [
    {
      "id": "briefing-personal",
      "category": "personal",
      "headline": "...",
      "body": "≤150 chars. The on-screen line.",
      "spoken_line": "40-80 words. The voice line.",
      "dive_in_prompts": ["...", "...", "..."],
      "mood": 3
    },
    { "id": "briefing-career",        "category": "career",        ... },
    { "id": "briefing-news-interests","category": "news_interests", ... }
  ]
}

Rules:
- Use ONLY the named atoms and grouped atoms in the prompt. Do not invent contacts, numbers, or facts.
- If a category has no atoms, write `body` and `spoken_line` empty strings; the runtime suppresses the card.
- Do NOT emit email ids. The runtime owns those.
- Do NOT emit day_buckets, named_atoms, or grouped_atoms. The runtime owns those too.
"#;

fn build_prompt(
    personality_md: &str,
    personal_para: &str,
    career_para: &str,
    news_para: &str,
    rel_map: &[RelationshipEntry],
    atoms_by_category: &HashMap<BriefingCategory, Vec<DayBucket>>,
    now_unix: i64,
) -> String {
    let mut out = String::with_capacity(6_000);

    let now_str = {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let diff = now - now_unix;
        if diff < 120 {
            "right now".into()
        } else {
            format!("{now_unix} unix")
        }
    };

    out.push_str(&format!("# Context\nTime: {now_str}\n\n"));

    if !personality_md.trim().is_empty() {
        out.push_str("# personality.md\n\n");
        out.push_str(personality_md.trim());
        out.push_str("\n\n");
    }

    if !rel_map.is_empty() {
        out.push_str("# Key relationships\n\n");
        for r in rel_map {
            out.push_str(&format!(
                "{} — {} ({})\n",
                r.contact, r.relationship, r.status
            ));
        }
        out.push('\n');
    }

    push_category(
        &mut out,
        "personal",
        personal_para,
        atoms_by_category.get(&BriefingCategory::Personal),
    );
    push_category(
        &mut out,
        "career",
        career_para,
        atoms_by_category.get(&BriefingCategory::Career),
    );
    push_category(
        &mut out,
        "news_interests",
        news_para,
        atoms_by_category.get(&BriefingCategory::NewsInterests),
    );

    out.push_str("Produce the 3 briefing cards now. JSON only.\n");
    out
}

fn push_category(out: &mut String, cat: &str, paragraph: &str, buckets: Option<&Vec<DayBucket>>) {
    out.push_str(&format!("# {cat}\n\n"));
    if let Some(buckets) = buckets {
        if let Some(newest) = buckets.first() {
            out.push_str(&format!(
                "Volume: {} mails total, {} surfaced (cap).\n",
                newest.mail_count_total, newest.mail_count_shown
            ));
            if !newest.named_atoms.is_empty() {
                out.push_str("Named atoms (use the contact name verbatim, the verb clause is your raw material):\n");
                for a in &newest.named_atoms {
                    out.push_str(&format!("  - {} : {}\n", a.contact, a.atom));
                }
            }
            if !newest.grouped_atoms.is_empty() {
                out.push_str("Grouped atoms (treat as one rolled-up clause each):\n");
                for g in &newest.grouped_atoms {
                    out.push_str(&format!("  - {}\n", render_group_for_prompt(g)));
                }
            }
            out.push_str(&format!(
                "Fallback line (rewrite tighter; do not just copy): {}\n",
                newest.summary_150
            ));
        } else {
            out.push_str("(no atoms surfaced — write empty body/spoken_line for this card)\n");
        }
    }
    out.push_str("\nIntelligence paragraph (background only — never quote verbatim):\n");
    out.push_str(paragraph.trim());
    out.push_str("\n\n");
}

fn render_group_for_prompt(g: &GroupedAtom) -> String {
    let names_part = match g.names.as_ref() {
        Some(n) if !n.is_empty() => format!(" ({})", n.join(", ")),
        _ => String::new(),
    };
    let geo_part = match g
        .geo
        .as_ref()
        .and_then(|gt| gt.city.clone().or(gt.country.clone()))
    {
        Some(loc) if !loc.is_empty() => format!(" — {loc}"),
        _ => String::new(),
    };
    format!("{} ×{}{}{}", g.label, g.count, names_part, geo_part)
}

#[allow(dead_code)]
fn render_named_for_test(n: &NamedAtom) -> String {
    format!("{}: {}", n.contact, n.atom)
}

// ── Output parsing ────────────────────────────────────────────────────────────

pub(crate) fn parse_briefing_set(raw: &str, now_unix: i64) -> Result<BriefingSet, BriefingsError> {
    let trimmed = strip_fences(raw.trim());

    let val: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => {
            let block = extract_json_object(trimmed)
                .ok_or_else(|| BriefingsError::Parse("pass7: no JSON found".into()))?;
            serde_json::from_str(block)
                .map_err(|e| BriefingsError::Parse(format!("pass7 parse: {e}")))?
        }
    };

    let spoken_intro = val["spoken_intro"]
        .as_str()
        .unwrap_or("Here's your briefing.")
        .trim()
        .to_owned();

    let cards_raw = val["cards"]
        .as_array()
        .ok_or_else(|| BriefingsError::Parse("pass7: missing 'cards' array".into()))?;

    let mut cards: Vec<BriefingCard> = Vec::with_capacity(3);
    for c in cards_raw {
        let category = match c["category"].as_str().unwrap_or("") {
            "personal" => BriefingCategory::Personal,
            "career" => BriefingCategory::Career,
            "news_interests" => BriefingCategory::NewsInterests,
            // Backwards compat
            "news" => BriefingCategory::NewsInterests,
            "relationships" => BriefingCategory::Personal,
            other => {
                tracing::debug!(cat = other, "unknown category in pass7 — skipping");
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
            // cited_email_ids filled in deterministically by pipeline after
            // parse — ignore anything the LLM may still have emitted.
            cited_email_ids: Vec::new(),
            dive_in_prompts: c["dive_in_prompts"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            mood: c["mood"].as_u64().unwrap_or(3).min(6) as u8,
            // Day buckets are populated by the pipeline post-parse (atomize
            // pre-pass owns the deterministic split); never trust the LLM
            // to emit them.
            day_buckets: Vec::new(),
            // Recommended action is computed by the gateway recommendation
            // engine and injected after the LLM call; not parsed here.
            recommended_action: None,
        };
        cards.push(card);
    }

    if cards.is_empty() {
        return Err(BriefingsError::Parse("pass7: no valid cards".into()));
    }

    // Canonical order: personal → career → news_interests
    cards.sort_by_key(|c| match c.category {
        BriefingCategory::Personal => 0u8,
        BriefingCategory::Career => 1,
        BriefingCategory::NewsInterests => 2,
    });

    Ok(BriefingSet {
        generated_at_unix: now_unix,
        previous_briefing_unix: None,
        spoken_intro,
        cards,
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

    #[test]
    fn cited_ids_injected_deterministically() {
        let mut set = BriefingSet {
            generated_at_unix: 0,
            previous_briefing_unix: None,
            spoken_intro: "".into(),
            cards: vec![
                BriefingCard {
                    id: "briefing-personal".into(),
                    category: BriefingCategory::Personal,
                    headline: "".into(),
                    spoken_line: "".into(),
                    body: "".into(),
                    cited_email_ids: vec!["hallucinated-id".into()],
                    dive_in_prompts: vec![],
                    mood: 3,
                    day_buckets: vec![],
                    recommended_action: None,
                },
                BriefingCard {
                    id: "briefing-career".into(),
                    category: BriefingCategory::Career,
                    headline: "".into(),
                    spoken_line: "".into(),
                    body: "".into(),
                    cited_email_ids: vec![],
                    dive_in_prompts: vec![],
                    mood: 3,
                    day_buckets: vec![],
                    recommended_action: None,
                },
            ],
        };

        let mut ids = HashMap::new();
        ids.insert(
            BriefingCategory::Personal,
            vec!["real-1".to_string(), "real-2".to_string()],
        );
        ids.insert(BriefingCategory::Career, vec!["real-3".to_string()]);

        inject_cited_ids(&mut set, &ids);

        assert_eq!(set.cards[0].cited_email_ids, vec!["real-1", "real-2"]);
        assert_eq!(set.cards[1].cited_email_ids, vec!["real-3"]);
    }

    #[test]
    fn parse_ignores_llm_cited_ids() {
        let json = r#"{
            "spoken_intro": "hi",
            "cards": [
                {
                    "id": "briefing-personal",
                    "category": "personal",
                    "headline": "H",
                    "spoken_line": "S",
                    "body": "B",
                    "cited_email_ids": ["whatever-llm-invented"],
                    "dive_in_prompts": [],
                    "mood": 3
                }
            ]
        }"#;
        let set = parse_briefing_set(json, 0).unwrap();
        assert!(set.cards[0].cited_email_ids.is_empty());
    }
}
