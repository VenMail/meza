//! Full briefing intelligence pipeline.
//!
//! Entry point: `run(token, personality_md, llm, http_client, now_unix)`.
//!
//! Phases and passes:
//!   Phase 0 — data collection       (parallel HTTP, no LLM)
//!   Pass  1 — semantic triage        (LLM, serial)
//!   Phase 2 — content extraction     (parallel HTTP + parsing, no LLM)
//!   Pass 2-3 — conditional summaries (parallel LLM, only when content is long)
//!   Pass 4-6 — per-category synthesis (3 parallel LLM calls)
//!   Pass 7  — final card generation  (LLM, serial)

use std::collections::{HashMap, HashSet};

use base64::{engine::general_purpose, Engine as _};
use futures::future::join_all;
use mezaam_router::LlmProvider;
use mezaam_store::BriefedItemStore;
use mezaam_triage::{classify, Bucket, EnvelopeSignals, HeaderFacts};
use serde_json::Value;

use crate::{
    attachment_extract,
    body_extract::{collect_attachments, extract_body},
    flashcards::{BriefingCard, BriefingCategory, BriefingSet},
    link_fetch,
    passes::{
        atomize::{atomize_category, AtomizeContext},
        cards::{inject_cited_ids, run as run_pass7},
        summarise::{render_link_summaries, run_pass2_docs, run_pass3_links},
        synthesis::{run_pass4_personal, run_pass5_career, run_pass6_news, SynthesisOutput},
        triage::run as run_pass1,
    },
    types::{AttachmentRef, EmailEnvelope, RankedEmail},
    BriefingsError,
};

/// TTL before a briefed-but-unacknowledged email is eligible to surface
/// again. 72h strikes a balance: acknowledged items disappear forever,
/// but an action you kept forgetting resurfaces in a later brief.
const RE_BRIEF_TTL_SECS: i64 = 72 * 60 * 60;

// ── Public entry point ────────────────────────────────────────────────────────

/// Range-scoped envelope selector. `None` means "last 90 days" (the
/// original default). `Some` pins the Gmail query to an explicit
/// `after:/before:` window plus optional Gmail label ids.
#[derive(Debug, Clone, Default)]
pub struct RangeFilter {
    pub from_unix: Option<i64>,
    pub to_unix: Option<i64>,
    pub label_ids: Vec<String>,
}

impl RangeFilter {
    pub fn is_default(&self) -> bool {
        self.from_unix.is_none() && self.to_unix.is_none() && self.label_ids.is_empty()
    }
}

pub async fn run(
    token: &str,
    personality_md: &str,
    llm: &dyn LlmProvider,
    http_client: &reqwest::Client,
    now_unix: i64,
    dedup: Option<&dyn BriefedItemStore>,
) -> Result<BriefingSet, BriefingsError> {
    run_with_range(
        token,
        personality_md,
        llm,
        http_client,
        now_unix,
        dedup,
        RangeFilter::default(),
    )
    .await
}

/// Optional knobs that lets the gateway plug `relationships.md`,
/// `memory.md`, and the per-user "since last visit" cursor into the
/// pipeline without breaking the existing `run` / `run_with_range`
/// callers.
#[derive(Debug, Clone, Default)]
pub struct BriefingOptions {
    pub atomize_ctx: Option<AtomizeContext>,
    /// Unix seconds of the previous briefing the user saw, when known.
    pub previous_briefing_unix: Option<i64>,
}

/// Most-extended entry point. `run` and `run_with_range` route through
/// here with default options.
pub async fn run_with_options(
    token: &str,
    personality_md: &str,
    llm: &dyn LlmProvider,
    http_client: &reqwest::Client,
    now_unix: i64,
    dedup: Option<&dyn BriefedItemStore>,
    range: RangeFilter,
    options: BriefingOptions,
) -> Result<BriefingSet, BriefingsError> {
    run_internal(
        token,
        personality_md,
        llm,
        http_client,
        now_unix,
        dedup,
        range,
        options,
    )
    .await
}

/// Range-scoped variant for the "Summarise unread in range" affordance
/// in the classic mail view. Everything after phase-0 is identical to
/// [`run`]; only the Gmail query string changes.
pub async fn run_with_range(
    token: &str,
    personality_md: &str,
    llm: &dyn LlmProvider,
    http_client: &reqwest::Client,
    now_unix: i64,
    dedup: Option<&dyn BriefedItemStore>,
    range: RangeFilter,
) -> Result<BriefingSet, BriefingsError> {
    run_internal(
        token,
        personality_md,
        llm,
        http_client,
        now_unix,
        dedup,
        range,
        BriefingOptions::default(),
    )
    .await
}

async fn run_internal(
    token: &str,
    personality_md: &str,
    llm: &dyn LlmProvider,
    http_client: &reqwest::Client,
    now_unix: i64,
    dedup: Option<&dyn BriefedItemStore>,
    range: RangeFilter,
    options: BriefingOptions,
) -> Result<BriefingSet, BriefingsError> {
    // ── Phase 0: collect email envelopes ──────────────────────────────────────
    let mut envelopes = phase0_collect(token, http_client, &range).await?;
    if envelopes.is_empty() {
        return Err(BriefingsError::InsufficientSignal { got: 0, need: 5 });
    }

    // Subtract already-briefed items so users don't see the same mail
    // tomorrow when no progress has been made. Acknowledged items are
    // skipped forever; others are skipped until `re_brief_after_unix`.
    if let Some(store) = dedup {
        let candidate_ids: Vec<String> = envelopes.iter().map(|e| e.id.clone()).collect();
        match store.skip_ids("email", &candidate_ids, now_unix).await {
            Ok(skip) if !skip.is_empty() => {
                let skip_set: HashSet<String> = skip.into_iter().collect();
                let before = envelopes.len();
                envelopes.retain(|e| !skip_set.contains(&e.id));
                tracing::info!(
                    before,
                    after = envelopes.len(),
                    skipped = skip_set.len(),
                    "briefing/phase0: dedup applied"
                );
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("briefing/phase0: dedup skip_ids failed (continuing): {e}"),
        }
        if envelopes.is_empty() {
            return Err(BriefingsError::InsufficientSignal { got: 0, need: 5 });
        }
    }

    tracing::info!(
        count = envelopes.len(),
        "briefing/phase0: envelopes collected"
    );

    // ── Pass 1: semantic triage ───────────────────────────────────────────────
    let triage = run_pass1(personality_md, &envelopes, llm).await?;
    tracing::info!(
        ranked = triage.ranked.len(),
        rels = triage.relationship_map.len(),
        "briefing/pass1: triage complete"
    );

    // Select the last/highest-signal 50 per category for briefing synthesis.
    let personal_batch = top_by_category(&triage.ranked, "personal", 50);
    let career_batch = top_by_category(&triage.ranked, "career", 50);
    let news_batch = top_by_category(&triage.ranked, "news_interests", 50);

    // IDs needing full body (deduplicated, max 150)
    let needs_full_ids: Vec<String> = {
        let mut seen = HashSet::new();
        personal_batch
            .iter()
            .chain(career_batch.iter())
            .chain(news_batch.iter())
            .filter(|r| r.needs_full_body)
            .filter(|r| seen.insert(r.id.clone()))
            .take(150)
            .map(|r| r.id.clone())
            .collect()
    };

    // Key URLs from Pass 1 (deduplicated, max 15)
    let key_urls: Vec<String> = {
        let mut seen = HashSet::new();
        triage
            .ranked
            .iter()
            .flat_map(|r| r.key_urls.iter().cloned())
            .filter(|u| seen.insert(u.clone()))
            .take(15)
            .collect()
    };

    // ── Phase 2: parallel content extraction ──────────────────────────────────
    let ((body_map, attachment_refs), link_texts) = tokio::join!(
        phase2a_full_bodies(token, http_client, &needs_full_ids),
        phase2c_links(http_client, &key_urls),
    );

    // Phase 2b: attachment downloads (after we have attachment_refs from 2a)
    let raw_attachment_texts = if attachment_refs.is_empty() {
        vec![]
    } else {
        phase2b_attachments(token, http_client, attachment_refs).await
    };

    tracing::info!(
        bodies = body_map.len(),
        attachments = raw_attachment_texts.len(),
        links = link_texts.len(),
        "briefing/phase2: extraction complete"
    );

    // ── Pass 2: doc summarisation (conditional, parallel) ─────────────────────
    let doc_summary_parts: Vec<String> = {
        let (long_docs, short_docs): (Vec<_>, Vec<_>) = raw_attachment_texts
            .into_iter()
            .partition(|(_, t): &(String, String)| t.len() > 3000);

        let mut parts: Vec<String> = short_docs
            .into_iter()
            .map(|(name, text)| format!("[{name}]\n{text}"))
            .collect();

        if !long_docs.is_empty() {
            let summaries = run_pass2_docs(llm, &long_docs).await.unwrap_or_else(|e| {
                tracing::warn!("pass2 docs failed: {e}");
                long_docs
                    .iter()
                    .map(|(n, t)| format!("[{n}]\n{t}"))
                    .collect()
            });
            parts.extend(summaries);
        }
        parts
    };

    // ── Pass 3: link summarisation (conditional) ──────────────────────────────
    //
    // Long articles → LLM summary, keeping URL → summary structure so
    // card source badges and the Pass 6 prompt both see real URLs.
    // Short articles pass through as-is (the text IS the summary).
    let link_summary = if link_texts.iter().any(|(_, t)| t.len() > 1500) {
        match run_pass3_links(llm, &link_texts).await {
            Ok(pairs) => render_link_summaries(&pairs),
            Err(e) => {
                tracing::warn!("pass3 links failed: {e}");
                flat_join(&link_texts)
            }
        }
    } else {
        flat_join(&link_texts)
    };

    // Build index maps for the synthesis passes
    let envelope_map: HashMap<&str, &EmailEnvelope> =
        envelopes.iter().map(|e| (e.id.as_str(), e)).collect();

    // ── Passes 4-6: parallel per-category synthesis ───────────────────────────
    let (personal_syn, career_syn, news_syn) = tokio::join!(
        run_pass4_personal(
            personality_md,
            &triage.relationship_map,
            &personal_batch,
            &envelope_map,
            &body_map,
            &doc_summary_parts,
            llm,
        ),
        run_pass5_career(
            personality_md,
            &triage.relationship_map,
            &career_batch,
            &envelope_map,
            &body_map,
            &doc_summary_parts,
            llm,
        ),
        run_pass6_news(
            personality_md,
            &news_batch,
            &envelope_map,
            &body_map,
            &link_summary,
            llm,
        ),
    );

    let personal_out = personal_syn.unwrap_or_else(|e| {
        tracing::warn!("pass4 personal failed: {e}");
        SynthesisOutput::empty("No personal signal today.")
    });
    let career_out = career_syn.unwrap_or_else(|e| {
        tracing::warn!("pass5 career failed: {e}");
        SynthesisOutput::empty("No career signal today.")
    });
    let news_out = news_syn.unwrap_or_else(|e| {
        tracing::warn!("pass6 news failed: {e}");
        SynthesisOutput::empty("No news signal today.")
    });

    // Deterministic citation: every email that fed a synthesis pass for
    // a given category is cited on that category's card. Sound (every id
    // is real) even if a superset of what the paragraph references —
    // which is what dive-in lookups and the dedup ledger need.
    let mut cited_by_cat: HashMap<BriefingCategory, Vec<String>> = HashMap::new();
    cited_by_cat.insert(BriefingCategory::Personal, personal_out.cited_ids.clone());
    cited_by_cat.insert(BriefingCategory::Career, career_out.cited_ids.clone());
    cited_by_cat.insert(BriefingCategory::NewsInterests, news_out.cited_ids.clone());

    tracing::info!("briefing/passes4-6: synthesis complete");

    // ── Atomize day-buckets BEFORE Pass 7 ─────────────────────────────────────
    // Deterministic Rust pre-pass converts ranked emails into named +
    // grouped atoms per category. These atoms are passed into Pass 7 so
    // the LLM never gets to invent contacts or facts — its only job is
    // to polish the prose. The gateway plugs in the real
    // `relationships.md` / `memory.md` view via [`BriefingOptions`];
    // when absent, the pre-pass still runs but produces only grouped
    // atoms (no named contacts) and the LLM falls back to the
    // synthesis paragraphs.
    let atomize_ctx = match options.atomize_ctx {
        Some(mut ctx) => {
            // Force per-day buckets when the user hasn't been here for
            // more than a day, even if today's volume is light.
            if let Some(prev) = options.previous_briefing_unix {
                if now_unix - prev > 24 * 60 * 60 {
                    ctx.force_day_bucket = true;
                }
            }
            ctx
        }
        None => AtomizeContext {
            relationships: Default::default(),
            open_thread_ids: Default::default(),
            cap_per_bucket: 20,
            force_day_bucket: options
                .previous_briefing_unix
                .map(|p| now_unix - p > 24 * 60 * 60)
                .unwrap_or(false),
            tz_offset_secs: 0,
        },
    };
    let mut atoms_by_cat: HashMap<BriefingCategory, Vec<crate::flashcards::DayBucket>> =
        HashMap::new();
    atoms_by_cat.insert(
        BriefingCategory::Personal,
        atomize_category(
            &triage.ranked,
            &envelopes,
            &atomize_ctx,
            "personal",
            now_unix,
        ),
    );
    atoms_by_cat.insert(
        BriefingCategory::Career,
        atomize_category(&triage.ranked, &envelopes, &atomize_ctx, "career", now_unix),
    );
    atoms_by_cat.insert(
        BriefingCategory::NewsInterests,
        atomize_category(
            &triage.ranked,
            &envelopes,
            &atomize_ctx,
            "news_interests",
            now_unix,
        ),
    );

    // ── Pass 7: prose polish (with graceful fallback) ─────────────────────────
    let set = match run_pass7(
        personality_md,
        &personal_out.paragraph,
        &career_out.paragraph,
        &news_out.paragraph,
        &triage.relationship_map,
        now_unix,
        &cited_by_cat,
        &atoms_by_cat,
        llm,
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error=%e, "pass7 failed — using deterministic fallback cards");
            let mut fallback = fallback_briefing_set(
                now_unix,
                &personal_out.paragraph,
                &career_out.paragraph,
                &news_out.paragraph,
            );
            inject_cited_ids(&mut fallback, &cited_by_cat);
            crate::passes::cards::splice_atom_buckets(&mut fallback, &atoms_by_cat);
            fallback
        }
    };

    tracing::info!("briefing/pass7: cards generated");

    let mut set = set;
    if options.previous_briefing_unix.is_some() {
        set.previous_briefing_unix = options.previous_briefing_unix;
    }

    // Record every cited email id so the next run can dedup against it.
    // Errors here don't fail the request — a failed write just means the
    // same items may appear again tomorrow.
    if let Some(store) = dedup {
        let mut all_ids: Vec<String> = Vec::new();
        for card in &set.cards {
            for id in &card.cited_email_ids {
                all_ids.push(id.clone());
            }
        }
        all_ids.sort();
        all_ids.dedup();
        if !all_ids.is_empty() {
            let re_brief_after = now_unix + RE_BRIEF_TTL_SECS;
            if let Err(e) = store
                .record_briefed("email", &all_ids, None, re_brief_after)
                .await
            {
                tracing::warn!("briefing/pass7: record_briefed failed (continuing): {e}");
            }
        }
    }

    Ok(set)
}

// ── Phase 0: envelope collection ─────────────────────────────────────────────

async fn phase0_collect(
    token: &str,
    client: &reqwest::Client,
    range: &RangeFilter,
) -> Result<Vec<EmailEnvelope>, BriefingsError> {
    let q = build_gmail_query(range);
    let label_ids: Vec<&str> = if range.label_ids.is_empty() {
        vec!["INBOX"]
    } else {
        range.label_ids.iter().map(String::as_str).collect()
    };

    // Step 1: messages.list → up to 150 IDs
    let mut req = client
        .get("https://gmail.googleapis.com/gmail/v1/users/me/messages")
        .bearer_auth(token)
        .query(&[("maxResults", "150"), ("q", q.as_str())]);
    for lid in &label_ids {
        req = req.query(&[("labelIds", *lid)]);
    }
    let list: Value = req
        .send()
        .await
        .map_err(|e| BriefingsError::Provider(format!("gmail/list: {e}")))?
        .json()
        .await
        .map_err(|e| BriefingsError::Provider(format!("gmail/list parse: {e}")))?;

    let ids: Vec<String> = list["messages"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| m["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    if ids.is_empty() {
        return Ok(vec![]);
    }

    // Step 2: parallel metadata fetch
    let futs = ids.iter().take(150).map(|id| {
        let c = client.clone();
        let t = token.to_owned();
        let i = id.clone();
        async move {
            c.get(format!(
                "https://gmail.googleapis.com/gmail/v1/users/me/messages/{i}"
            ))
            .bearer_auth(&t)
            .query(&[
                ("format", "metadata"),
                ("metadataHeaders", "From"),
                ("metadataHeaders", "To"),
                ("metadataHeaders", "Cc"),
                ("metadataHeaders", "Subject"),
                ("metadataHeaders", "Date"),
                ("metadataHeaders", "Message-ID"),
                ("metadataHeaders", "List-Unsubscribe"),
                ("metadataHeaders", "List-ID"),
                ("metadataHeaders", "Precedence"),
                ("metadataHeaders", "Auto-Submitted"),
                ("metadataHeaders", "Reply-To"),
                ("metadataHeaders", "Return-Path"),
                ("metadataHeaders", "In-Reply-To"),
                ("metadataHeaders", "References"),
                ("metadataHeaders", "Received"),
                ("metadataHeaders", "Authentication-Results"),
            ])
            .send()
            .await?
            .json::<Value>()
            .await
        }
    });

    let raw: Vec<Value> = join_all(futs)
        .await
        .into_iter()
        .filter_map(Result::ok)
        .collect();

    // Step 3: adapt + triage
    let mut envelopes: Vec<EmailEnvelope> = raw.iter().filter_map(adapt_envelope).collect();

    // Step 4: sort by recency, dedup threads, take ≤120
    envelopes.sort_by(|a, b| b.date_unix.cmp(&a.date_unix));
    let mut seen_threads = HashSet::new();
    let deduped: Vec<EmailEnvelope> = envelopes
        .into_iter()
        .filter(|e| {
            if e.thread_id.is_empty() {
                true
            } else {
                seen_threads.insert(e.thread_id.clone())
            }
        })
        .take(120)
        .collect();

    Ok(deduped)
}

fn adapt_envelope(msg: &Value) -> Option<EmailEnvelope> {
    let id = msg["id"].as_str()?.to_owned();
    let thread_id = msg["threadId"].as_str().unwrap_or("").to_owned();
    let snippet = msg["snippet"].as_str().unwrap_or("").to_owned();
    let size_bytes = msg["sizeEstimate"].as_u64().unwrap_or(0);
    let headers = msg["payload"]["headers"].as_array()?;

    let mut from = String::new();
    let mut subject = String::new();
    let mut list_unsub: Option<String> = None;
    let mut list_id: Option<String> = None;
    let mut precedence_bulk = false;
    let mut in_reply_to: Option<String> = None;
    let mut auth_results: Option<String> = None;
    let mut auto_submitted = false;

    for h in headers {
        match h["name"].as_str().unwrap_or("").to_lowercase().as_str() {
            "from" => from = h["value"].as_str().unwrap_or("").to_owned(),
            "subject" => subject = h["value"].as_str().unwrap_or("").to_owned(),
            "list-unsubscribe" => list_unsub = Some(h["value"].as_str().unwrap_or("").to_owned()),
            "list-id" => list_id = Some(h["value"].as_str().unwrap_or("").to_owned()),
            "precedence" => {
                let v = h["value"].as_str().unwrap_or("").to_lowercase();
                if matches!(v.as_str(), "bulk" | "list" | "junk") {
                    precedence_bulk = true;
                }
            }
            "auto-submitted" => {
                let v = h["value"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                auto_submitted = !v.is_empty() && v != "no";
            }
            "in-reply-to" => in_reply_to = Some(h["value"].as_str().unwrap_or("").to_owned()),
            "authentication-results" => {
                auth_results = Some(h["value"].as_str().unwrap_or("").to_owned())
            }
            _ => {}
        }
    }

    if from.is_empty() {
        return None;
    }

    let from_address = extract_address(&from);
    let from_display = extract_display(&from);
    let from_domain = from_address
        .split('@')
        .nth(1)
        .unwrap_or("")
        .trim_end_matches('>')
        .to_lowercase();

    let signals = EnvelopeSignals {
        headers: HeaderFacts {
            subject: subject.clone(),
            from_address: from.clone(),
            list_unsubscribe: list_unsub,
            precedence_bulk: precedence_bulk || list_id.is_some() || auto_submitted,
            in_reply_to: in_reply_to.clone(),
            dmarc_pass: auth_passed(auth_results.as_deref(), "dmarc"),
        },
        relationship: None,
        from_domain,
        body_text: String::new(),
    };
    let verdict = classify(&signals);

    let is_news_or_bulk = matches!(
        verdict.bucket,
        Bucket::Newsletter | Bucket::Promo | Bucket::Commerce | Bucket::Noise
    );

    let date_unix = msg["internalDate"]
        .as_str()
        .and_then(|s| s.parse::<i64>().ok())
        .map(|ms| ms / 1000)
        .unwrap_or(0);

    Some(EmailEnvelope {
        id,
        thread_id,
        from_display,
        from_address,
        subject,
        snippet,
        date_unix,
        is_reply: in_reply_to.is_some(),
        is_news_or_bulk,
        size_bytes,
        origin_country: None,
        origin_city: None,
    })
}

fn auth_passed(value: Option<&str>, mechanism: &str) -> bool {
    let Some(raw) = value else { return false };
    let lower = raw.to_ascii_lowercase();
    let needle = format!("{mechanism}=pass");
    lower.contains(&needle)
}

// ── Phase 2a: full body fetch ─────────────────────────────────────────────────

async fn phase2a_full_bodies(
    token: &str,
    client: &reqwest::Client,
    ids: &[String],
) -> (HashMap<String, String>, Vec<AttachmentRef>) {
    if ids.is_empty() {
        return (HashMap::new(), vec![]);
    }

    let futs = ids.iter().map(|id| {
        let c = client.clone();
        let t = token.to_owned();
        let i = id.clone();
        async move {
            let msg: Value = c
                .get(format!(
                    "https://gmail.googleapis.com/gmail/v1/users/me/messages/{i}"
                ))
                .bearer_auth(&t)
                .query(&[("format", "full")])
                .send()
                .await
                .ok()?
                .json()
                .await
                .ok()?;
            Some((i, msg))
        }
    });

    let results: Vec<Option<(String, Value)>> = join_all(futs).await;

    let mut body_map: HashMap<String, String> = HashMap::new();
    let mut attachment_refs: Vec<AttachmentRef> = Vec::new();

    for opt in results.into_iter().flatten() {
        let (id, msg) = opt;
        let body = extract_body(&msg);
        if !body.is_empty() {
            body_map.insert(id.clone(), body);
        }
        collect_attachments(&msg, &mut attachment_refs);
    }

    // Cap attachments at 10
    attachment_refs.truncate(10);

    (body_map, attachment_refs)
}

// ── Phase 2b: attachment download + extraction ────────────────────────────────

async fn phase2b_attachments(
    token: &str,
    client: &reqwest::Client,
    refs: Vec<AttachmentRef>,
) -> Vec<(String, String)> {
    let futs = refs.into_iter().map(|aref| {
        let c = client.clone();
        let t = token.to_owned();
        async move {
            let url = format!(
                "https://gmail.googleapis.com/gmail/v1/users/me/messages/{}/attachments/{}",
                aref.message_id, aref.attachment_id
            );
            let resp: Value = c
                .get(&url)
                .bearer_auth(&t)
                .send()
                .await
                .ok()?
                .json()
                .await
                .ok()?;

            let encoded = resp["data"].as_str()?;
            let bytes = general_purpose::URL_SAFE_NO_PAD
                .decode(encoded)
                .or_else(|_| general_purpose::URL_SAFE.decode(encoded))
                .ok()?;

            let text = attachment_extract::extract(&bytes, &aref.mime_type, &aref.filename)?;
            Some((aref.filename, text))
        }
    });

    join_all(futs).await.into_iter().flatten().collect()
}

// ── Phase 2c: link fetch ──────────────────────────────────────────────────────

async fn phase2c_links(client: &reqwest::Client, urls: &[String]) -> Vec<(String, String)> {
    let futs = urls.iter().map(|url| {
        let c = client.clone();
        let u = url.clone();
        async move { link_fetch::fetch(&c, &u).await.map(|text| (u, text)) }
    });

    join_all(futs).await.into_iter().flatten().collect()
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn top_by_category(ranked: &[RankedEmail], category: &str, n: usize) -> Vec<RankedEmail> {
    let mut batch: Vec<RankedEmail> = ranked
        .iter()
        .filter(|r| r.category == category)
        .cloned()
        .collect();
    batch.sort_by(|a, b| b.score.cmp(&a.score));
    batch.truncate(n);
    batch
}

fn flat_join(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(url, text)| format!("[{url}]\n{text}"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn extract_display(from: &str) -> String {
    if let Some(bracket) = from.find('<') {
        let d = from[..bracket].trim().trim_matches('"').to_owned();
        if d.is_empty() {
            from.to_owned()
        } else {
            d
        }
    } else {
        from.to_owned()
    }
}

fn build_gmail_query(range: &RangeFilter) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(from) = range.from_unix {
        parts.push(format!("after:{from}"));
    }
    if let Some(to) = range.to_unix {
        parts.push(format!("before:{to}"));
    }
    if parts.is_empty() {
        return "newer_than:90d".to_owned();
    }
    parts.join(" ")
}

fn extract_address(from: &str) -> String {
    if let Some(start) = from.find('<') {
        if let Some(end) = from.rfind('>') {
            return from[start + 1..end].trim().to_owned();
        }
    }
    from.trim().to_owned()
}

// ── Pass 7 fallback ───────────────────────────────────────────────────────────
//
// If the final LLM call flaps (rate limit, provider outage, bad JSON
// after retry) we still owe the client a briefing. The three synthesis
// paragraphs are real; wrap them into cards so the feature degrades
// gracefully instead of returning 503.

fn fallback_briefing_set(
    now_unix: i64,
    personal_para: &str,
    career_para: &str,
    news_para: &str,
) -> BriefingSet {
    fn truncate_words(s: &str, max_words: usize) -> String {
        let words: Vec<&str> = s.split_whitespace().collect();
        if words.len() <= max_words {
            s.trim().to_owned()
        } else {
            let mut out: String = words[..max_words].join(" ");
            out.push('…');
            out
        }
    }

    BriefingSet {
        generated_at_unix: now_unix,
        previous_briefing_unix: None,
        spoken_intro: "Here is what I picked up today.".into(),
        cards: vec![
            BriefingCard {
                id: "briefing-personal".into(),
                category: BriefingCategory::Personal,
                headline: "Personal".into(),
                spoken_line: truncate_words(personal_para, 120),
                body: truncate_words(personal_para, 40),
                cited_email_ids: Vec::new(),
                dive_in_prompts: vec![
                    "Who should I reach out to first?".into(),
                    "Anything urgent from family?".into(),
                    "Any replies I owe?".into(),
                ],
                mood: 3,
                day_buckets: Vec::new(),
                recommended_action: None,
            },
            BriefingCard {
                id: "briefing-career".into(),
                category: BriefingCategory::Career,
                headline: "Career".into(),
                spoken_line: truncate_words(career_para, 120),
                body: truncate_words(career_para, 40),
                cited_email_ids: Vec::new(),
                dive_in_prompts: vec![
                    "What is the nearest deadline?".into(),
                    "Any open decisions on me?".into(),
                    "Any new opportunities?".into(),
                ],
                mood: 3,
                day_buckets: Vec::new(),
                recommended_action: None,
            },
            BriefingCard {
                id: "briefing-news-interests".into(),
                category: BriefingCategory::NewsInterests,
                headline: "News & interests".into(),
                spoken_line: truncate_words(news_para, 100),
                body: truncate_words(news_para, 40),
                cited_email_ids: Vec::new(),
                dive_in_prompts: vec![
                    "Anything on the companies I track?".into(),
                    "What is the top story today?".into(),
                    "Any industry signal worth a note?".into(),
                ],
                mood: 3,
                recommended_action: None,
                day_buckets: Vec::new(),
            },
        ],
    }
}
