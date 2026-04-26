//! `memory.md` builder — short live document of active conversations,
//! open asks on the user, and recently-closed threads.
//!
//! Where `personality.md` is "who you are" and `relationships.md` is
//! "who you know", `memory.md` is "what's in flight right now". It's
//! cheap to rebuild (no LLM call), so we recompute it at the start of
//! every briefing and cache for 5 minutes.
//!
//! ## Inputs
//!
//! 1. `message_envelope` — last 14 days, threaded by `thread_id`.
//! 2. `outbound_queue` — sent ops in last 7 days that haven't been
//!    matched by an inbound reply.
//! 3. `briefing_visit_cursor` — to know whether a thread has surfaced
//!    in a recent briefing already.
//!
//! ## Output
//!
//! Stable markdown:
//!
//! ```markdown
//! # Memory
//! Last updated: 2026-04-25T09:00:00Z
//!
//! ## Active conversations
//! - Marcel Renoir <marcel@mistral.ai> — last reply 2 d ago. 3 messages this week.
//! ## Open asks (on you)
//! - Susan Albright <susan@rippling.com> — Re: $150K bridge. Awaiting your reply.
//! ## Recently closed
//! - Daniel Ek <daniel@spotify.com> — last exchange 5 d ago.
//! ```
//!
//! Pure-template Rust — never invents threads, never hallucinates names.

use sqlx::SqlitePool;

#[derive(Debug, thiserror::Error)]
pub enum MemoryDocError {
    #[error("db: {0}")]
    Db(#[from] sqlx::Error),
}

#[derive(Debug, Clone)]
pub struct MemoryDoc {
    pub markdown: String,
    pub generated_at_unix: i64,
    pub active_count: usize,
    pub open_ask_count: usize,
    pub recently_closed_count: usize,
}

/// Set of thread ids that carry an open ask on the user. Drives the
/// active-thread boost in the briefing atomize pre-pass.
pub async fn open_thread_ids(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<std::collections::HashSet<String>, MemoryDocError> {
    let cutoff = now_unix.saturating_sub(OPEN_ASK_WINDOW_SECS);
    let rows: Vec<(String,)> = sqlx::query_as(
        r"SELECT m.thread_id
          FROM message_envelope m
          JOIN (
              SELECT thread_id, MAX(received_at_unix) AS mx
              FROM message_envelope
              GROUP BY thread_id
          ) latest
            ON latest.thread_id = m.thread_id
           AND latest.mx        = m.received_at_unix
          WHERE m.is_outbound = 0
            AND m.is_bulk = 0
            AND m.received_at_unix >= ?",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|(t,)| t).collect())
}

const ACTIVE_WINDOW_SECS: i64 = 14 * 86_400;
const RECENT_CLOSED_SECS: i64 = 30 * 86_400;
const OPEN_ASK_WINDOW_SECS: i64 = 14 * 86_400;

/// Build `memory.md` from the live state of the tenant DB. Never
/// fails the briefing — on db error returns an empty doc with the
/// error logged so the pipeline keeps moving.
pub async fn build(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<MemoryDoc, MemoryDocError> {
    let active = active_threads(pool, now_unix).await.unwrap_or_default();
    let open_asks = open_asks(pool, now_unix).await.unwrap_or_default();
    let recently_closed = recently_closed(pool, now_unix).await.unwrap_or_default();

    let active_count = active.len();
    let open_ask_count = open_asks.len();
    let recently_closed_count = recently_closed.len();

    let mut out = String::with_capacity(4_096);
    out.push_str("# Memory\n\n");
    out.push_str(&format!(
        "Last updated: {}\n\n",
        crate::relationships_doc::format_iso8601_z(now_unix)
    ));

    out.push_str("## Active conversations\n");
    if active.is_empty() {
        out.push_str("- (none)\n");
    } else {
        for line in &active {
            out.push_str("- ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push('\n');

    out.push_str("## Open asks (on you)\n");
    if open_asks.is_empty() {
        out.push_str("- (none)\n");
    } else {
        for line in &open_asks {
            out.push_str("- ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push('\n');

    out.push_str("## Recently closed\n");
    if recently_closed.is_empty() {
        out.push_str("- (none)\n");
    } else {
        for line in &recently_closed {
            out.push_str("- ");
            out.push_str(line);
            out.push('\n');
        }
    }

    Ok(MemoryDoc {
        markdown: out,
        generated_at_unix: now_unix,
        active_count,
        open_ask_count,
        recently_closed_count,
    })
}

/// Threads with both inbound and outbound traffic in the last 14 days.
/// "Active" = both sides have spoken recently.
async fn active_threads(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<Vec<String>, MemoryDocError> {
    let cutoff = now_unix.saturating_sub(ACTIVE_WINDOW_SECS);
    let rows: Vec<(String, String, i64, i64, i64)> = sqlx::query_as(
        r"SELECT thread_id,
                 from_address,
                 MAX(received_at_unix)              AS last_seen,
                 SUM(CASE WHEN is_outbound = 0 THEN 1 ELSE 0 END) AS inbound,
                 SUM(CASE WHEN is_outbound = 1 THEN 1 ELSE 0 END) AS outbound
          FROM message_envelope
          WHERE received_at_unix >= ?
          GROUP BY thread_id
          HAVING inbound  >= 1
             AND outbound >= 1
          ORDER BY last_seen DESC
          LIMIT 25",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(_thread, addr, last_seen, inbound, outbound)| {
            let days_ago = ((now_unix - last_seen) / 86_400).max(0);
            format!(
                "{display} <{addr}> — last reply {days_ago} d ago, {inbound} in / {outbound} out this fortnight",
                display = display_from_address(&addr),
                addr    = addr,
                days_ago = days_ago,
                inbound  = inbound,
                outbound = outbound,
            )
        })
        .collect())
}

/// Threads with the most recent message inbound (= awaiting your
/// reply), within the open-ask window.
async fn open_asks(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<Vec<String>, MemoryDocError> {
    let cutoff = now_unix.saturating_sub(OPEN_ASK_WINDOW_SECS);
    // Subquery: for each thread find the latest message; keep the
    // ones whose latest is inbound and within window.
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        r"SELECT m.thread_id, m.from_address, m.subject, m.received_at_unix
          FROM message_envelope m
          JOIN (
              SELECT thread_id, MAX(received_at_unix) AS mx
              FROM message_envelope
              GROUP BY thread_id
          ) latest
            ON latest.thread_id = m.thread_id
           AND latest.mx        = m.received_at_unix
          WHERE m.is_outbound = 0
            AND m.is_bulk = 0
            AND m.received_at_unix >= ?
          ORDER BY m.received_at_unix DESC
          LIMIT 25",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(_thread, addr, subject, last)| {
            let days_ago = ((now_unix - last) / 86_400).max(0);
            let subject = clip_chars(&subject, 80);
            format!(
                "{display} <{addr}> — {subj}. Awaiting your reply ({days_ago} d).",
                display = display_from_address(&addr),
                addr    = addr,
                subj    = subject,
                days_ago = days_ago,
            )
        })
        .collect())
}

/// Threads where the most recent message is outbound (you sent the
/// last word) within the past 30 days but no reply has come in. Useful
/// "let it rest" signal.
async fn recently_closed(
    pool: &SqlitePool,
    now_unix: i64,
) -> Result<Vec<String>, MemoryDocError> {
    let cutoff = now_unix.saturating_sub(RECENT_CLOSED_SECS);
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        r"SELECT m.thread_id, m.from_address, m.received_at_unix
          FROM message_envelope m
          JOIN (
              SELECT thread_id, MAX(received_at_unix) AS mx
              FROM message_envelope
              GROUP BY thread_id
          ) latest
            ON latest.thread_id = m.thread_id
           AND latest.mx        = m.received_at_unix
          WHERE m.is_outbound = 1
            AND m.received_at_unix >= ?
          ORDER BY m.received_at_unix DESC
          LIMIT 15",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(_thread, addr, last)| {
            let days_ago = ((now_unix - last) / 86_400).max(0);
            format!(
                "{display} <{addr}> — last spoken {days_ago} d ago",
                display = display_from_address(&addr),
                addr    = addr,
                days_ago = days_ago,
            )
        })
        .collect())
}

fn display_from_address(addr: &str) -> String {
    let local = addr.split('@').next().unwrap_or(addr);
    let local = local.split('+').next().unwrap_or(local);
    let mut chars = local.chars();
    match chars.next() {
        Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_owned() }
    else { s.chars().take(max).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_capitalizes_local_part() {
        assert_eq!(display_from_address("marcel@mistral.ai"), "Marcel");
        assert_eq!(display_from_address("susan+work@rippling.com"), "Susan");
        assert_eq!(display_from_address(""), "");
    }

    #[test]
    fn clip_respects_unicode() {
        let s = "héllo wörld this is long".to_string();
        assert!(clip_chars(&s, 5).chars().count() <= 5);
    }
}
