//! `relationships.md` builder — distills 6 months of mail traffic into
//! a short markdown document that the briefing pipeline reads to decide
//! who to name inline vs cluster into the long tail.
//!
//! ## Tiering
//!
//! Each contact lands in one of four tiers. The thresholds are
//! deliberately conservative: a noisy "Close" tier ruins the briefing
//! ("Marcel ready to commit. Stripe receipt seen.") so we'd rather
//! under-promote than over-promote.
//!
//! | Tier    | Inbound | Outbound | Last seen | Bulk |
//! |---------|---------|----------|-----------|------|
//! | Close   | ≥ 6     | ≥ 3      | ≤ 30 d    | no   |
//! | Peer    | ≥ 3     | ≥ 1      | ≤ 90 d    | no   |
//! | Tracked | ≥ 1     | -        | ≤ 180 d   | no   |
//! | Vendor  | any     | -        | -         | yes  |
//!
//! Senders below `Tracked` simply don't appear — they'll show up in the
//! briefing's grouped tail when relevant.
//!
//! ## Output
//!
//! Stable markdown so the upstream LLM and the runtime atomize pre-pass
//! both see the same shape. Names alphabetised within each tier so a
//! rebuild yields the same bytes when nothing changed.
//!
//! ## Caching
//!
//! Stored in `cached_doc(kind='relationships', version=N, markdown,
//! inputs_hash)`. The builder skips work if `inputs_hash` matches the
//! latest row.

use std::collections::BTreeMap;

use blake3::Hasher;
use sqlx::SqlitePool;

#[derive(Debug, thiserror::Error)]
pub enum RelDocError {
    #[error("db: {0}")]
    Db(#[from] sqlx::Error),
}

#[derive(Debug, Clone)]
pub struct RelationshipsDoc {
    pub markdown: String,
    pub version: i64,
    pub generated_at_unix: i64,
    pub inputs_hash: String,
    pub contacts_total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Close,
    Peer,
    Tracked,
    Vendor,
}

impl Tier {
    fn header(self) -> &'static str {
        match self {
            Self::Close => "## Close",
            Self::Peer => "## Peers",
            Self::Tracked => "## Tracked",
            Self::Vendor => "## Vendors",
        }
    }
}

#[derive(Debug, Clone)]
struct ContactStats {
    address: String, // lower
    display: String, // best display name seen
    inbound: i64,
    outbound: i64,
    last_seen_unix: i64,
    is_bulk_dominant: bool,
    /// Number of distinct threads we've shared.
    threads: i64,
}

/// Build (or rebuild) `relationships.md` for a tenant. Uses the last
/// 180 days of `message_envelope` rows. Returns the doc plus a flag
/// indicating whether the cache was hit.
pub async fn build(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<(RelationshipsDoc, /* cache_hit */ bool), RelDocError> {
    let stats = aggregate_stats(pool, now_unix).await?;
    let hash = inputs_hash(&stats);

    // Cache hit?
    if let Some(latest) = latest_cached(pool).await? {
        if latest.inputs_hash == hash {
            return Ok((latest, true));
        }
    }

    // Render and persist.
    let md = render_markdown(&stats, now_unix);
    let next_version = next_version(pool).await?;
    sqlx::query(
        r"INSERT INTO cached_doc (kind, version, markdown, generated_at_unix, inputs_hash)
          VALUES ('relationships', ?, ?, ?, ?)",
    )
    .bind(next_version)
    .bind(&md)
    .bind(now_unix)
    .bind(&hash)
    .execute(pool)
    .await?;

    Ok((
        RelationshipsDoc {
            markdown: md,
            version: next_version,
            generated_at_unix: now_unix,
            inputs_hash: hash,
            contacts_total: stats.len(),
        },
        false,
    ))
}

/// Read the latest cached doc without rebuilding. Returns `None` when
/// no doc has been built yet.
pub async fn latest(pool: &SqlitePool) -> Result<Option<RelationshipsDoc>, RelDocError> {
    Ok(latest_cached(pool).await?)
}

/// One contact ready to drop into the briefing pipeline's
/// [`AtomizeContext`]. Lower-case address keys, voice-tag display, and
/// a tier label the briefings crate can parse without depending on
/// gateway types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtomizeContact {
    pub address: String,
    pub voice_tag: String,
    /// One of `"close"`, `"peer"`, `"tracked"`, `"vendor"`. Stable
    /// across crates.
    pub tier: &'static str,
}

/// Aggregate the live mail history into the contact list the briefing
/// pipeline consumes. Senders below `Tracked` are dropped — they'd
/// only add noise.
pub async fn aggregate_for_atomize(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<Vec<AtomizeContact>, RelDocError> {
    let stats = aggregate_stats(pool, now_unix).await?;
    let mut out = Vec::with_capacity(stats.len());
    for s in &stats {
        let Some(tier) = classify_tier(s, now_unix) else {
            continue;
        };
        let label: &'static str = match tier {
            Tier::Close => "close",
            Tier::Peer => "peer",
            Tier::Tracked => "tracked",
            Tier::Vendor => "vendor",
        };
        out.push(AtomizeContact {
            address: s.address.clone(),
            voice_tag: s.display.clone(),
            tier: label,
        });
    }
    Ok(out)
}

async fn latest_cached(pool: &SqlitePool) -> Result<Option<RelationshipsDoc>, RelDocError> {
    let row: Option<(i64, String, i64, String)> = sqlx::query_as(
        r"SELECT version, markdown, generated_at_unix, inputs_hash
          FROM cached_doc
          WHERE kind = 'relationships'
          ORDER BY version DESC
          LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(v, md, gen, h)| RelationshipsDoc {
        version: v,
        markdown: md,
        generated_at_unix: gen,
        inputs_hash: h,
        contacts_total: 0, // unknown without re-aggregating; fine.
    }))
}

async fn next_version(pool: &SqlitePool) -> Result<i64, RelDocError> {
    let cur: Option<(i64,)> =
        sqlx::query_as("SELECT MAX(version) FROM cached_doc WHERE kind = 'relationships'")
            .fetch_optional(pool)
            .await?;
    Ok(cur.map(|(v,)| v.saturating_add(1)).unwrap_or(1))
}

const WINDOW_SECS: i64 = 180 * 86_400;

async fn aggregate_stats(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<Vec<ContactStats>, RelDocError> {
    let cutoff = now_unix.saturating_sub(WINDOW_SECS);

    // SQLite + sqlx doesn't love MAX-of-text arbitrarily, so we
    // aggregate counts here and pick a representative display name in
    // a second pass to keep the SQL straightforward.
    let rows: Vec<(String, i64, i64, i64, i64, i64)> = sqlx::query_as(
        r"SELECT
              from_address,
              SUM(CASE WHEN is_outbound = 0 THEN 1 ELSE 0 END) AS inbound,
              SUM(CASE WHEN is_outbound = 1 THEN 1 ELSE 0 END) AS outbound,
              MAX(received_at_unix) AS last_seen,
              SUM(CASE WHEN is_bulk = 1 THEN 1 ELSE 0 END) AS bulk_count,
              COUNT(DISTINCT thread_id) AS thread_count
          FROM message_envelope
          WHERE received_at_unix >= ?
            AND from_address <> ''
          GROUP BY from_address",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;

    if rows.is_empty() {
        return Ok(Vec::new());
    }

    // For display name, take the most-recent envelope's from-address as
    // a placeholder. (We don't currently persist `from_display`. When
    // that field lands the SELECT just adds it.)
    let mut out: Vec<ContactStats> = Vec::with_capacity(rows.len());
    for (addr, inbound, outbound, last_seen, bulk, threads) in rows {
        let total = inbound + outbound;
        let is_bulk_dominant = total > 0 && bulk * 2 > total; // >50%.
        let display = display_from_address(&addr);
        out.push(ContactStats {
            address: addr,
            display,
            inbound,
            outbound,
            last_seen_unix: last_seen,
            is_bulk_dominant,
            threads,
        });
    }
    Ok(out)
}

fn classify_tier(s: &ContactStats, now_unix: i64) -> Option<Tier> {
    if s.is_bulk_dominant {
        return Some(Tier::Vendor);
    }
    let days_ago = (now_unix - s.last_seen_unix) / 86_400;
    if s.inbound >= 6 && s.outbound >= 3 && days_ago <= 30 {
        return Some(Tier::Close);
    }
    if s.inbound >= 3 && s.outbound >= 1 && days_ago <= 90 {
        return Some(Tier::Peer);
    }
    if s.inbound >= 1 && days_ago <= 180 {
        return Some(Tier::Tracked);
    }
    None
}

fn render_markdown(stats: &[ContactStats], now_unix: i64) -> String {
    // Group by tier (BTreeMap keeps the order stable across runs).
    let mut grouped: BTreeMap<u8, Vec<&ContactStats>> = BTreeMap::new();
    for s in stats {
        if let Some(tier) = classify_tier(s, now_unix) {
            grouped.entry(tier_order(tier)).or_default().push(s);
        }
    }

    let mut out = String::with_capacity(8_192);
    out.push_str("# Relationships\n\n");
    out.push_str(&format!("Last rebuilt: {}\n", format_iso8601_z(now_unix),));
    let total: usize = grouped.values().map(Vec::len).sum();
    out.push_str(&format!(
        "Built from: last 180 days, {total} contacts retained.\n\n",
    ));

    for tier in [Tier::Close, Tier::Peer, Tier::Tracked, Tier::Vendor] {
        let key = tier_order(tier);
        let Some(items) = grouped.get(&key) else {
            continue;
        };
        if items.is_empty() {
            continue;
        }
        let mut sorted = items.clone();
        sorted.sort_by(|a, b| a.address.cmp(&b.address));
        out.push_str(tier.header());
        out.push('\n');
        for s in sorted {
            out.push_str(&format_contact_line(s, tier, now_unix));
            out.push('\n');
        }
        out.push('\n');
    }

    out
}

fn format_contact_line(s: &ContactStats, tier: Tier, now_unix: i64) -> String {
    let days = (now_unix - s.last_seen_unix) / 86_400;
    let cadence = match tier {
        Tier::Close => "frequent contact",
        Tier::Peer => "regular contact",
        Tier::Tracked => "occasional contact",
        Tier::Vendor => "bulk / vendor",
    };
    format!(
        "- {display} <{addr}> — {cadence}; {inb} in / {outb} out / {threads} threads; last seen {days}d ago",
        display = s.display,
        addr    = s.address,
        cadence = cadence,
        inb     = s.inbound,
        outb    = s.outbound,
        threads = s.threads,
        days    = days,
    )
}

fn tier_order(t: Tier) -> u8 {
    match t {
        Tier::Close => 0,
        Tier::Peer => 1,
        Tier::Tracked => 2,
        Tier::Vendor => 3,
    }
}

fn display_from_address(addr: &str) -> String {
    // Local part as the placeholder: "marcel" for "marcel@mistral.ai".
    // Strip plus-suffix and capitalize first letter.
    let local = addr.split('@').next().unwrap_or(addr);
    let local = local.split('+').next().unwrap_or(local);
    let mut chars = local.chars();
    match chars.next() {
        Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn inputs_hash(stats: &[ContactStats]) -> String {
    let mut h = Hasher::new();
    let mut sorted: Vec<&ContactStats> = stats.iter().collect();
    sorted.sort_by(|a, b| a.address.cmp(&b.address));
    for s in sorted {
        h.update(s.address.as_bytes());
        h.update(&s.inbound.to_le_bytes());
        h.update(&s.outbound.to_le_bytes());
        h.update(&s.last_seen_unix.to_le_bytes());
        h.update(if s.is_bulk_dominant { b"\x01" } else { b"\x00" });
    }
    h.finalize().to_hex().to_string()
}

/// Tiny ISO-8601 formatter with `Z` suffix. Avoids a chrono/time dep.
pub(crate) fn format_iso8601_z(unix: i64) -> String {
    let z = unix.div_euclid(86_400) + 719_468;
    let secs = unix.rem_euclid(86_400);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;

    let era = if z >= 0 {
        z / 146_097
    } else {
        (z - 146_096) / 146_097
    };
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    if mo <= 2 {
        y += 1;
    }
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs(addr: &str, inb: i64, outb: i64, days_ago: i64, bulk: bool, now: i64) -> ContactStats {
        ContactStats {
            address: addr.into(),
            display: display_from_address(addr),
            inbound: inb,
            outbound: outb,
            last_seen_unix: now - days_ago * 86_400,
            is_bulk_dominant: bulk,
            threads: inb + outb,
        }
    }

    #[test]
    fn close_tier_for_frequent_recent_contacts() {
        let now = 1_700_000_000;
        let s = cs("marcel@mistral.ai", 10, 5, 3, false, now);
        assert_eq!(classify_tier(&s, now), Some(Tier::Close));
    }

    #[test]
    fn peer_tier_for_moderate_recent_contacts() {
        let now = 1_700_000_000;
        let s = cs("leon@a16z.com", 4, 2, 30, false, now);
        assert_eq!(classify_tier(&s, now), Some(Tier::Peer));
    }

    #[test]
    fn vendor_tier_overrides_volume() {
        let now = 1_700_000_000;
        let s = cs("billing@stripe.com", 50, 0, 5, true, now);
        assert_eq!(classify_tier(&s, now), Some(Tier::Vendor));
    }

    #[test]
    fn dropped_when_too_quiet() {
        let now = 1_700_000_000;
        let s = cs("ghost@x.com", 1, 0, 200, false, now);
        assert_eq!(classify_tier(&s, now), None);
    }

    #[test]
    fn markdown_is_stable_across_runs() {
        let now = 1_700_000_000;
        let stats = vec![
            cs("marcel@mistral.ai", 10, 5, 3, false, now),
            cs("leon@a16z.com", 4, 2, 30, false, now),
            cs("ghost@x.com", 1, 0, 200, false, now),
            cs("billing@stripe.com", 50, 0, 5, true, now),
        ];
        let m1 = render_markdown(&stats, now);
        let m2 = render_markdown(&stats, now);
        assert_eq!(m1, m2);
        assert!(m1.contains("## Close"));
        assert!(m1.contains("## Peers"));
        assert!(m1.contains("## Vendors"));
        assert!(!m1.contains("ghost@x.com"));
    }

    #[test]
    fn inputs_hash_stable_across_reorder() {
        let now = 1_700_000_000;
        let a = vec![
            cs("a@x.com", 1, 1, 5, false, now),
            cs("b@x.com", 2, 1, 5, false, now),
        ];
        let b = vec![
            cs("b@x.com", 2, 1, 5, false, now),
            cs("a@x.com", 1, 1, 5, false, now),
        ];
        assert_eq!(inputs_hash(&a), inputs_hash(&b));
    }

    #[test]
    fn iso8601_format_known_value() {
        // 2025-04-25T09:00:00Z = 1745571600.
        assert_eq!(format_iso8601_z(1_745_571_600), "2025-04-25T09:00:00Z");
        // 2026-04-25T09:00:00Z = 1745571600 + 365 days.
        assert_eq!(
            format_iso8601_z(1_745_571_600 + 365 * 86_400),
            "2026-04-25T09:00:00Z"
        );
    }
}
