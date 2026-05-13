//! Atomize pre-pass — deterministic conversion of ranked emails into
//! [`NamedAtom`] + [`GroupedAtom`] day-buckets. Runs **before** Pass 7.
//!
//! The atomize step is pure Rust: no LLM call. It takes the Phase 0
//! envelopes plus Pass 1's ranking, applies the importance ladder
//! (relationship boost + active-thread boost + action_needed +
//! recency), splits the result into named-vs-grouped, and clusters the
//! unknown tail by `(intent_label, country, city)`.
//!
//! Pass 7's only job afterwards is to write the *prose* (`summary_150`,
//! `spoken_line`, `headline`) over a fixed structural backbone the
//! pipeline owns — so the LLM never gets to reorder, drop, or invent
//! mails. Same hallucination guard as `inject_cited_ids` in
//! [`crate::passes::cards`], applied earlier in the pipeline.
//!
//! Intent labels for unknown groups are heuristic for v1
//! (newsletter / pitch / intro / receipt / generic). A future commit
//! plugs in a tiny LLM batched call to refine them; the call site is
//! stable.

use std::collections::HashMap;

use crate::flashcards::{DayBucket, GeoTag, GroupedAtom, NamedAtom, ReasonTier};
use crate::types::{EmailEnvelope, RankedEmail};

/// Tier of a known contact, from `relationships.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationshipTier {
    Close,
    Peer,
    Tracked,
    Vendor,
}

impl RelationshipTier {
    fn boost(self) -> i32 {
        match self {
            Self::Close => 2,
            Self::Peer => 1,
            Self::Tracked => 0,
            Self::Vendor => -1,
        }
    }

    /// Parse the tier string used by `relationships.md` builders. Tolerant
    /// of case + whitespace; returns `Tracked` for unknown labels so a
    /// stale doc never crashes the pipeline.
    pub fn from_label(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "close" => Self::Close,
            "peer" => Self::Peer,
            "vendor" => Self::Vendor,
            _ => Self::Tracked,
        }
    }
}

/// Caller-supplied context the pre-pass consults — small, owned, easy
/// to construct from the relationships.md / memory.md cached docs.
#[derive(Debug, Clone, Default)]
pub struct AtomizeContext {
    /// `lower(email_address) -> (voice_tag, tier)`. Voice tag is the
    /// short name we'll use in atoms — e.g. `"Marcel"` not
    /// `"Marcel Renoir"`.
    pub relationships: HashMap<String, (String, RelationshipTier)>,
    /// Threads with an open ask on the user (from memory.md). Boosts
    /// importance and pins the contact into named-atoms even on
    /// otherwise-quiet messages.
    pub open_thread_ids: std::collections::HashSet<String>,
    /// Configured cap per (category, day-bucket). Plan default = 20.
    pub cap_per_bucket: u32,
    /// True when `now - previous_briefing_unix > 24h`, forcing per-day
    /// bucketing even when volume is low.
    pub force_day_bucket: bool,
    /// User's local UTC offset in seconds (from the device timezone).
    /// Used so "Today" / "Yesterday" line up with the wall clock the
    /// user actually reads, not server UTC.
    pub tz_offset_secs: i64,
}

impl AtomizeContext {
    /// Sensible defaults for tests.
    pub fn for_test() -> Self {
        Self {
            relationships: HashMap::new(),
            open_thread_ids: std::collections::HashSet::new(),
            cap_per_bucket: 20,
            force_day_bucket: false,
            tz_offset_secs: 0,
        }
    }
}

/// Atomize the ranked emails for **one category** into day-buckets.
///
/// `now_unix` is the briefing's reference time (used for date-bucket
/// labelling).
pub fn atomize_category(
    ranked: &[RankedEmail],
    envelopes: &[EmailEnvelope],
    ctx: &AtomizeContext,
    category: &str,
    now_unix: i64,
) -> Vec<DayBucket> {
    if ranked.is_empty() {
        return Vec::new();
    }

    // Index envelopes by id for cheap join (Pass 1 only emits ids).
    let env_by_id: HashMap<&str, &EmailEnvelope> =
        envelopes.iter().map(|e| (e.id.as_str(), e)).collect();

    // Score + scope to this category.
    let mut scored: Vec<Scored<'_>> = ranked
        .iter()
        .filter(|r| r.category == category)
        .filter_map(|r| {
            let env = env_by_id.get(r.id.as_str()).copied()?;
            Some(score_one(r, env, ctx))
        })
        .collect();

    if scored.is_empty() {
        return Vec::new();
    }

    // Sort by adjusted score desc, then recency desc, then id asc.
    // Deterministic — no HashMap iteration leaks here.
    scored.sort_by(|a, b| {
        b.adjusted_score
            .cmp(&a.adjusted_score)
            .then_with(|| b.envelope.date_unix.cmp(&a.envelope.date_unix))
            .then_with(|| a.envelope.id.cmp(&b.envelope.id))
    });

    // Day-bucket assignment.
    let single_bucket = !ctx.force_day_bucket && (scored.len() as u32) <= ctx.cap_per_bucket;

    if single_bucket {
        let first_date = scored
            .first()
            .map(|s| s.envelope.date_unix)
            .unwrap_or(now_unix);
        let bounds = day_bounds_for(first_date, ctx.tz_offset_secs, now_unix);
        let bucket = build_bucket(scored, &bounds, ctx.cap_per_bucket);
        return vec![bucket];
    }

    let mut by_bucket: Vec<(DayBounds, Vec<Scored<'_>>)> = Vec::new();
    for s in scored {
        let bounds = day_bounds_for(s.envelope.date_unix, ctx.tz_offset_secs, now_unix);
        match by_bucket.iter_mut().find(|(b, _)| b.start == bounds.start) {
            Some((_, v)) => v.push(s),
            None => by_bucket.push((bounds, vec![s])),
        }
    }
    // Newest bucket first.
    by_bucket.sort_by(|a, b| b.0.start.cmp(&a.0.start));

    by_bucket
        .into_iter()
        .map(|(bounds, items)| build_bucket(items, &bounds, ctx.cap_per_bucket))
        .collect()
}

// ── Internals ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Scored<'a> {
    envelope: &'a EmailEnvelope,
    ranked: &'a RankedEmail,
    /// Resolved relationship for this sender (may be absent).
    rel: Option<(String, RelationshipTier)>,
    /// Score after applying all the additive boosts. Stays ≤ 14 so it
    /// fits comfortably in i32.
    adjusted_score: i32,
    /// True when the message is in a thread carrying an open ask.
    open_thread: bool,
}

fn score_one<'a>(r: &'a RankedEmail, env: &'a EmailEnvelope, ctx: &AtomizeContext) -> Scored<'a> {
    let addr = env.from_address.trim().to_ascii_lowercase();
    let rel = ctx.relationships.get(&addr).cloned();

    let mut score = i32::from(r.score);
    if let Some((_, tier)) = rel {
        score += tier.boost();
    }
    let open_thread = ctx.open_thread_ids.contains(&env.thread_id);
    if open_thread {
        score += 1;
    }
    if r.action_needed {
        score += 1;
    }
    if r.urgency == "high" {
        score += 1;
    }
    // Bulk mail can never out-score a known contact.
    if env.is_news_or_bulk {
        score -= 2;
    }

    let _ = addr;
    Scored {
        envelope: env,
        ranked: r,
        rel,
        adjusted_score: score,
        open_thread,
    }
}

fn build_bucket(items: Vec<Scored<'_>>, bounds: &DayBounds, cap: u32) -> DayBucket {
    let total_count = items.len() as u32;
    let cap = cap.max(1) as usize;
    let mut shown: Vec<Scored<'_>> = items.into_iter().take(cap).collect();
    // The take preserves the importance order from caller; nothing
    // further to sort.

    // ── Named vs grouped split ──
    // Named: known contact + (action OR open-thread OR adjusted_score ≥ 7).
    // Cap of 4 per bucket so headers stay readable.
    let mut named: Vec<NamedAtom> = Vec::new();
    let mut leftovers_known: Vec<Scored<'_>> = Vec::new();
    let mut leftovers_unknown: Vec<Scored<'_>> = Vec::new();
    const NAMED_CAP: usize = 4;
    for s in shown.drain(..) {
        let known = s.rel.is_some();
        let promote = known && (s.ranked.action_needed || s.open_thread || s.adjusted_score >= 7);
        if promote && named.len() < NAMED_CAP {
            named.push(NamedAtom {
                contact: s
                    .rel
                    .as_ref()
                    .map(|(name, _)| name.clone())
                    .unwrap_or_else(|| display_first_name(&s.envelope.from_display)),
                atom: extract_atom(&s.envelope.subject, &s.envelope.snippet),
                mail_id: s.envelope.id.clone(),
                reason_tier: choose_reason(&s),
            });
        } else if known {
            leftovers_known.push(s);
        } else {
            leftovers_unknown.push(s);
        }
    }

    // ── Grouped atoms ──
    let mut grouped: Vec<GroupedAtom> = Vec::new();

    // Known leftovers all roll into a single "checking in" group with
    // up to 5 names. Anyone past that lands in `count` only.
    if !leftovers_known.is_empty() {
        let mut names: Vec<String> = leftovers_known
            .iter()
            .filter_map(|s| s.rel.as_ref().map(|(n, _)| n.clone()))
            .collect();
        names.dedup();
        names.truncate(5);
        let mail_ids: Vec<String> = leftovers_known
            .iter()
            .map(|s| s.envelope.id.clone())
            .collect();
        grouped.push(GroupedAtom {
            label: "checking in".into(),
            count: leftovers_known.len() as u32,
            names: Some(names),
            geo: None,
            mail_ids,
        });
    }

    // Unknown leftovers cluster by (intent, country, city). When geo is
    // missing we cluster by intent alone so we still get something
    // useful to surface.
    let mut by_key: Vec<(GroupedKey, Vec<Scored<'_>>)> = Vec::new();
    for s in leftovers_unknown.drain(..) {
        let key = GroupedKey {
            intent: classify_intent(&s.envelope.subject, s.envelope.is_news_or_bulk),
            country: s.envelope.origin_country.clone(),
            city: s.envelope.origin_city.clone(),
        };
        match by_key.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(s),
            None => by_key.push((key, vec![s])),
        }
    }
    // Largest cluster first.
    by_key.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
    for (key, items) in by_key {
        let label = format_unknown_label(&key, items.len() as u32);
        let mail_ids: Vec<String> = items.iter().map(|s| s.envelope.id.clone()).collect();
        let geo = match (key.country.clone(), key.city.clone()) {
            (None, None) => None,
            (c, ci) => Some(GeoTag {
                country: c,
                city: ci,
            }),
        };
        grouped.push(GroupedAtom {
            label,
            count: items.len() as u32,
            names: None,
            geo,
            mail_ids,
        });
    }

    // Top-3 senders (display names, deduped) for the card-header chip.
    let mut top_senders: Vec<String> = named.iter().map(|n| n.contact.clone()).collect();
    top_senders.dedup();
    top_senders.truncate(3);

    // Source mail ids in importance order (named first, then grouped).
    let mut source_mail_ids: Vec<String> = named.iter().map(|n| n.mail_id.clone()).collect();
    for g in &grouped {
        source_mail_ids.extend(g.mail_ids.iter().cloned());
    }

    // Stub summary_150. Pass 7 will overwrite this once it runs; keeping
    // a deterministic fallback means the UI never sees a blank card if
    // the LLM call fails.
    let summary_150 = render_fallback_summary(&named, &grouped);

    DayBucket {
        day_label: bounds.label.clone(),
        day_start_unix: bounds.start,
        day_end_unix: bounds.end,
        mail_count_total: total_count,
        mail_count_shown: total_count.min(cap as u32),
        summary_150,
        named_atoms: named,
        grouped_atoms: grouped,
        source_mail_ids,
        top_senders,
    }
}

// ── Date bucket math ─────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct DayBounds {
    start: i64,
    end: i64,
    label: String,
}

const SECS_PER_DAY: i64 = 86_400;

fn day_bounds_for(date_unix: i64, tz_offset_secs: i64, now_unix: i64) -> DayBounds {
    let local_date = date_unix + tz_offset_secs;
    let day_index = local_date.div_euclid(SECS_PER_DAY);
    let start_local = day_index * SECS_PER_DAY;
    let start_utc = start_local - tz_offset_secs;
    let end_utc = start_utc + SECS_PER_DAY - 1;

    let now_local = now_unix + tz_offset_secs;
    let now_day = now_local.div_euclid(SECS_PER_DAY);
    let diff_days = now_day - day_index;

    let label = match diff_days {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        2..=6 => weekday_label(day_index),
        _ => absolute_date_label(day_index),
    };

    DayBounds {
        start: start_utc,
        end: end_utc,
        label,
    }
}

fn weekday_label(day_index: i64) -> String {
    // 1970-01-01 was a Thursday.
    const WD: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    let idx = (day_index.rem_euclid(7)) as usize;
    WD[idx].to_string()
}

fn absolute_date_label(day_index: i64) -> String {
    // Cheap "Mon DD" formatter without a chrono dep — convert epoch
    // days back to (year, month, day) using a port of howard hinnant's
    // civil-from-days algorithm.
    let z = day_index + 719_468;
    let era = if z >= 0 {
        z / 146_097
    } else {
        (z - 146_096) / 146_097
    };
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let _y = y + i64::from(m <= 2);
    const MON: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{} {}", MON[(m as usize) - 1], d)
}

// ── Atom verb / intent extraction ────────────────────────────────────────────

/// Heuristic verb-clause from subject + snippet. v1 keeps it simple:
/// strip Re:/Fwd: prefixes, take the first ≤8 words. A future commit
/// plugs in a batched LLM call (temperature 0) and replaces this body
/// without changing the caller.
fn extract_atom(subject: &str, _snippet: &str) -> String {
    let mut s = subject.trim();
    // Strip leading reply / forward prefixes (case-insensitive).
    loop {
        let lower = s.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("re:") {
            s = s[s.len() - rest.len()..].trim_start();
            continue;
        }
        if let Some(rest) = lower.strip_prefix("fwd:") {
            s = s[s.len() - rest.len()..].trim_start();
            continue;
        }
        if let Some(rest) = lower.strip_prefix("fw:") {
            s = s[s.len() - rest.len()..].trim_start();
            continue;
        }
        break;
    }
    let words: Vec<&str> = s.split_whitespace().take(8).collect();
    words.join(" ")
}

/// First-token-of-display heuristic for senders absent from
/// relationships.md (we still occasionally surface them by display name
/// when an open thread or action_needed promotes them).
fn display_first_name(display: &str) -> String {
    display
        .split_whitespace()
        .next()
        .unwrap_or(display)
        .trim_matches(|c: char| matches!(c, '"' | '\'' | ','))
        .to_string()
}

fn choose_reason(s: &Scored<'_>) -> ReasonTier {
    if s.open_thread {
        return ReasonTier::ActiveThread;
    }
    if s.ranked.action_needed {
        return ReasonTier::OpenAsk;
    }
    if s.adjusted_score >= 8 {
        return ReasonTier::Action;
    }
    ReasonTier::CheckIn
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GroupedKey {
    intent: IntentLabel,
    country: Option<String>,
    city: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntentLabel {
    Newsletter,
    Pitch,   // "intro from", "pitch deck", "investment thesis", "pitching"
    Intro,   // "[Intro]", "intro to", "warm intro"
    Receipt, // "receipt", "invoice", "your order"
    Generic,
}

impl IntentLabel {
    fn as_word(self) -> &'static str {
        match self {
            Self::Newsletter => "newsletters",
            Self::Pitch => "new founders",
            Self::Intro => "new intros",
            Self::Receipt => "receipts",
            Self::Generic => "new contacts",
        }
    }
}

fn classify_intent(subject: &str, is_bulk: bool) -> IntentLabel {
    if is_bulk {
        return IntentLabel::Newsletter;
    }
    let lower = subject.to_ascii_lowercase();
    if looks_like_auth_or_security_notice(&lower) {
        return IntentLabel::Generic;
    }
    if lower.contains("intro from")
        || lower.contains("warm intro")
        || lower.contains("[intro]")
        || lower.contains("intro to")
        || lower.contains("introduction")
    {
        return IntentLabel::Intro;
    }
    if lower.contains("pitch")
        || lower.contains("deck")
        || lower.contains("investment thesis")
        || lower.contains("yc ")
        || lower.contains("application")
    {
        return IntentLabel::Pitch;
    }
    if lower.contains("receipt") || lower.contains("invoice") || lower.contains("your order") {
        return IntentLabel::Receipt;
    }
    IntentLabel::Generic
}

fn looks_like_auth_or_security_notice(lower: &str) -> bool {
    lower.contains("oauth")
        || lower.contains("password")
        || lower.contains("sign-in")
        || lower.contains("signin")
        || lower.contains("security")
        || lower.contains("authentication")
        || lower.contains("verification code")
        || lower.contains("two-factor")
        || lower.contains("third-party application")
}

fn format_unknown_label(key: &GroupedKey, _count: u32) -> String {
    let head = key.intent.as_word();
    match (key.city.as_deref(), key.country.as_deref()) {
        (Some(c), _) => format!("{head}, {c}"),
        (None, Some(co)) => format!("{head}, {co}"),
        (None, None) => head.to_string(),
    }
}

// ── Fallback prose ───────────────────────────────────────────────────────────

/// Deterministic ≤150-char summary used until Pass 7 polishes the prose.
/// Examples: `"Marcel ready to commit. Susan asked $150K. 3 checking in. 5 new founders, Lagos."`
fn render_fallback_summary(named: &[NamedAtom], grouped: &[GroupedAtom]) -> String {
    let mut out = String::with_capacity(160);
    for n in named {
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        let frag = format!("{} {}.", n.contact, n.atom);
        if out.len() + frag.len() > 150 {
            break;
        }
        out.push_str(&frag);
    }
    for g in grouped {
        let frag = format!(" {} {}.", g.count, g.label);
        if out.len() + frag.len() > 150 {
            break;
        }
        out.push_str(&frag);
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn env(id: &str, addr: &str, display: &str, subject: &str, date: i64) -> EmailEnvelope {
        EmailEnvelope {
            id: id.into(),
            thread_id: id.into(),
            from_display: display.into(),
            from_address: addr.into(),
            subject: subject.into(),
            snippet: "".into(),
            date_unix: date,
            is_reply: false,
            is_news_or_bulk: false,
            size_bytes: 0,
            origin_country: None,
            origin_city: None,
        }
    }

    fn ranked(id: &str, score: u8, cat: &str, action: bool) -> RankedEmail {
        RankedEmail {
            id: id.into(),
            score,
            category: cat.into(),
            needs_full_body: false,
            urgency: "normal".into(),
            contact_type: "".into(),
            action_needed: action,
            key_urls: vec![],
        }
    }

    #[test]
    fn names_known_contacts_with_action() {
        let envs = vec![
            env(
                "m1",
                "marcel@mistral.ai",
                "Marcel Renoir",
                "Re: Founder fellowship — I'm ready to commit",
                100,
            ),
            env(
                "m2",
                "leon@a16z.com",
                "Leon Ng",
                "Re: Series A pacing — appreciate this",
                100,
            ),
            env(
                "m3",
                "george@comma.ai",
                "George Hotz",
                "Coffee Thursday or Friday?",
                100,
            ),
            env(
                "m4",
                "susan@rippling.com",
                "Susan Albright",
                "Following up — $150K bridge ask",
                100,
            ),
        ];
        let r = vec![
            ranked("m1", 10, "career", true),
            ranked("m2", 9, "career", false),
            ranked("m3", 9, "career", true),
            ranked("m4", 9, "career", true),
        ];
        let mut rels: HashMap<String, (String, RelationshipTier)> = HashMap::new();
        rels.insert(
            "marcel@mistral.ai".into(),
            ("Marcel".into(), RelationshipTier::Close),
        );
        rels.insert(
            "leon@a16z.com".into(),
            ("Leon".into(), RelationshipTier::Peer),
        );
        rels.insert(
            "george@comma.ai".into(),
            ("George".into(), RelationshipTier::Peer),
        );
        rels.insert(
            "susan@rippling.com".into(),
            ("Susan".into(), RelationshipTier::Peer),
        );
        let ctx = AtomizeContext {
            relationships: rels,
            open_thread_ids: HashSet::new(),
            cap_per_bucket: 20,
            force_day_bucket: false,
            tz_offset_secs: 0,
        };
        let buckets = atomize_category(&r, &envs, &ctx, "career", 100);
        assert_eq!(buckets.len(), 1);
        let b = &buckets[0];
        assert_eq!(b.named_atoms.len(), 4);
        let names: Vec<&str> = b.named_atoms.iter().map(|n| n.contact.as_str()).collect();
        assert!(names.contains(&"Marcel"));
        assert!(names.contains(&"Leon"));
        assert!(names.contains(&"George"));
        assert!(names.contains(&"Susan"));
    }

    #[test]
    fn groups_unknown_senders_by_geography() {
        let mut envs = Vec::new();
        for i in 0..5 {
            let mut e = env(
                &format!("ng{i}"),
                &format!("founder{i}@flutterwave.com"),
                "FW Founder",
                "YC W26 application",
                100,
            );
            e.origin_country = Some("NG".into());
            e.origin_city = Some("Lagos".into());
            envs.push(e);
        }
        for i in 0..3 {
            let mut e = env(
                &format!("sf{i}"),
                &format!("vc{i}@sequoiacap.com"),
                "VC Person",
                "Curious about your AI thesis",
                100,
            );
            e.origin_country = Some("US".into());
            e.origin_city = Some("San Francisco".into());
            envs.push(e);
        }
        let r: Vec<_> = envs
            .iter()
            .map(|e| ranked(&e.id, 6, "career", false))
            .collect();
        let ctx = AtomizeContext::for_test();
        let buckets = atomize_category(&r, &envs, &ctx, "career", 100);
        assert_eq!(buckets.len(), 1);
        let labels: Vec<&str> = buckets[0]
            .grouped_atoms
            .iter()
            .map(|g| g.label.as_str())
            .collect();
        assert!(labels.iter().any(|l| l.contains("Lagos")), "{:?}", labels);
        assert!(
            labels.iter().any(|l| l.contains("San Francisco")),
            "{:?}",
            labels
        );
    }

    #[test]
    fn caps_at_twenty_per_bucket() {
        let mut envs = Vec::new();
        for i in 0..47 {
            envs.push(env(
                &format!("e{i:03}"),
                &format!("u{i}@x.com"),
                "U",
                "S",
                100 + i,
            ));
        }
        let r: Vec<_> = envs
            .iter()
            .map(|e| ranked(&e.id, 5, "career", false))
            .collect();
        let ctx = AtomizeContext::for_test();
        let buckets = atomize_category(&r, &envs, &ctx, "career", 100);
        assert_eq!(buckets.len(), 1);
        // total = true count before truncation; shown = capped.
        assert_eq!(buckets[0].mail_count_total, 47);
        assert_eq!(buckets[0].mail_count_shown, 20);
        assert_eq!(buckets[0].source_mail_ids.len(), 20);
    }

    #[test]
    fn day_buckets_when_volume_exceeds_cap() {
        // 25 mails spread across two days.
        let mut envs = Vec::new();
        for i in 0..15 {
            envs.push(env(
                &format!("d1_{i}"),
                &format!("u{i}@x.com"),
                "U",
                "S",
                1_700_000_000,
            ));
        }
        for i in 0..10 {
            envs.push(env(
                &format!("d2_{i}"),
                &format!("v{i}@x.com"),
                "V",
                "S",
                1_700_000_000 - SECS_PER_DAY,
            ));
        }
        let r: Vec<_> = envs
            .iter()
            .map(|e| ranked(&e.id, 5, "career", false))
            .collect();
        let mut ctx = AtomizeContext::for_test();
        ctx.cap_per_bucket = 5; // force per-day buckets
        let buckets = atomize_category(&r, &envs, &ctx, "career", 1_700_000_000);
        assert_eq!(buckets.len(), 2);
        // Newest first.
        assert!(buckets[0].day_start_unix > buckets[1].day_start_unix);
    }

    #[test]
    fn summary_150_stays_under_150_chars() {
        let envs = vec![env(
            "m1",
            "marcel@mistral.ai",
            "Marcel Renoir",
            "Re: ready to commit on the fellowship",
            100,
        )];
        let r = vec![ranked("m1", 10, "career", true)];
        let mut rels = HashMap::new();
        rels.insert(
            "marcel@mistral.ai".into(),
            ("Marcel".into(), RelationshipTier::Close),
        );
        let ctx = AtomizeContext {
            relationships: rels,
            open_thread_ids: HashSet::new(),
            cap_per_bucket: 20,
            force_day_bucket: false,
            tz_offset_secs: 0,
        };
        let buckets = atomize_category(&r, &envs, &ctx, "career", 100);
        assert!(buckets[0].summary_150.len() <= 150);
        assert!(buckets[0].summary_150.starts_with("Marcel"));
    }

    #[test]
    fn bulk_mail_drops_below_known_contacts() {
        let mut bulk = env("b1", "newsletter@theverge.com", "Verge", "AI weekly", 100);
        bulk.is_news_or_bulk = true;
        let envs = vec![
            env("m1", "marcel@mistral.ai", "Marcel Renoir", "ready", 100),
            bulk,
        ];
        let r = vec![
            ranked("m1", 7, "news_interests", false),
            ranked("b1", 7, "news_interests", false),
        ];
        let mut rels = HashMap::new();
        rels.insert(
            "marcel@mistral.ai".into(),
            ("Marcel".into(), RelationshipTier::Close),
        );
        let ctx = AtomizeContext {
            relationships: rels,
            ..AtomizeContext::for_test()
        };
        let buckets = atomize_category(&r, &envs, &ctx, "news_interests", 100);
        let ids: Vec<&str> = buckets[0]
            .source_mail_ids
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(ids[0], "m1");
    }
}
