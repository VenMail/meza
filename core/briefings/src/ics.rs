//! Tolerant iCalendar (`.ics`, RFC 5545) parser scoped to the fields
//! the briefing pipeline + recommended-action engine actually need.
//!
//! We deliberately do **not** depend on a full iCalendar crate — those
//! drag in years of spec edge-cases we don't ship UI for, and they
//! tend to choke on the malformed real-world payloads that show up in
//! Outlook, Apple, Google, and Zoom invites. This parser does the
//! line-unfolding + property extraction in ~100 lines and returns the
//! best-effort `IcsEvent` for every well-formed-enough `VEVENT`.
//!
//! The output is deterministic and side-effect free; it's meant to be
//! fed directly into the recommended-action card ("Accept invite to
//! ${summary} on ${start}"), and into the `core/gateway` calendar
//! bridge to construct the `iCalUID` for idempotent RSVP.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IcsEvent {
    pub uid: Option<String>,
    pub summary: Option<String>,
    pub description: Option<String>,
    pub location: Option<String>,
    pub organizer_email: Option<String>,
    pub attendee_emails: Vec<String>,
    /// Unix seconds, UTC. `None` for floating / undefined times.
    pub start_unix: Option<i64>,
    pub end_unix: Option<i64>,
    /// Verbatim `METHOD` from the calendar wrapper (e.g. `REQUEST`,
    /// `CANCEL`, `REPLY`). Lower-cased.
    pub method: Option<String>,
}

impl IcsEvent {
    pub fn is_request(&self) -> bool {
        matches!(self.method.as_deref(), Some("request") | None)
    }

    pub fn is_cancel(&self) -> bool {
        matches!(self.method.as_deref(), Some("cancel"))
    }
}

/// Parse the first `VEVENT` block found in the input. Returns `None`
/// when the input has no event or is so mangled the parser can't
/// extract a usable summary or start time.
pub fn parse(input: &str) -> Option<IcsEvent> {
    let lines = unfold_lines(input);
    let mut method: Option<String> = None;
    let mut in_event = false;
    let mut event = IcsEvent::default();

    for raw in &lines {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }

        // Capture the calendar METHOD before VEVENT opens.
        if !in_event {
            if let Some((name, _params, value)) = split_property(line) {
                if name.eq_ignore_ascii_case("METHOD") {
                    method = Some(value.to_ascii_lowercase());
                }
            }
        }

        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            in_event = true;
            continue;
        }
        if line.eq_ignore_ascii_case("END:VEVENT") {
            event.method = method.clone();
            return finalize(event);
        }

        if !in_event {
            continue;
        }

        let Some((name, params, value)) = split_property(line) else {
            continue;
        };
        match name.to_ascii_uppercase().as_str() {
            "UID" => event.uid = Some(value.to_owned()),
            "SUMMARY" => event.summary = Some(unescape_text(value)),
            "DESCRIPTION" => event.description = Some(unescape_text(value)),
            "LOCATION" => event.location = Some(unescape_text(value)),
            "ORGANIZER" => {
                if let Some(email) = mailto_address(value) {
                    event.organizer_email = Some(email);
                }
            }
            "ATTENDEE" => {
                if let Some(email) = mailto_address(value) {
                    event.attendee_emails.push(email);
                }
            }
            "DTSTART" => event.start_unix = parse_dt(value, &params),
            "DTEND" => event.end_unix = parse_dt(value, &params),
            _ => {}
        }
    }
    None
}

fn finalize(event: IcsEvent) -> Option<IcsEvent> {
    if event.summary.is_none() && event.start_unix.is_none() {
        return None;
    }
    Some(event)
}

/// RFC 5545 §3.1: a logical line that begins with whitespace continues
/// the previous line. Reverse the folding before parsing.
fn unfold_lines(input: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in input.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = out.last_mut() {
                last.push_str(&line[1..]);
                continue;
            }
        }
        out.push(line.to_owned());
    }
    out
}

/// Split a property line into `(name, params, value)`. Parameters live
/// between the name and the first un-quoted `:`; we collect them as
/// case-insensitive `HashMap` for downstream lookup (`TZID`, `VALUE`).
fn split_property(line: &str) -> Option<(&str, HashMap<String, String>, &str)> {
    let bytes = line.as_bytes();
    let mut in_quote = false;
    let mut colon_idx: Option<usize> = None;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_quote = !in_quote,
            b':' if !in_quote => {
                colon_idx = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon_idx?;
    let head = &line[..colon];
    let value = &line[colon + 1..];
    let mut parts = head.split(';');
    let name = parts.next()?;
    let mut params = HashMap::new();
    for p in parts {
        if let Some((k, v)) = p.split_once('=') {
            params.insert(k.to_ascii_uppercase(), v.trim_matches('"').to_owned());
        }
    }
    Some((name, params, value))
}

fn mailto_address(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let prefix = "mailto:";
    if !lower.starts_with(prefix) {
        return None;
    }
    let rest = &value[prefix.len()..];
    Some(rest.trim().to_ascii_lowercase())
}

/// Parse `DTSTART` / `DTEND`. Handles three common forms:
///
/// * `19980119T070000Z` — UTC.
/// * `19980119T020000` with `TZID=America/Los_Angeles` — needs offset
///   resolution; v1 best-effort treats as UTC and logs.
/// * `19980118` — date-only ("DATE"); start of day UTC.
fn parse_dt(value: &str, _params: &HashMap<String, String>) -> Option<i64> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }

    // Date-only.
    if v.len() == 8 && v.chars().all(|c| c.is_ascii_digit()) {
        let y: i64 = v[0..4].parse().ok()?;
        let mo: u32 = v[4..6].parse().ok()?;
        let d: u32 = v[6..8].parse().ok()?;
        return ymd_hms_to_unix(y, mo, d, 0, 0, 0);
    }

    // Date-time forms have at least YYYYMMDDTHHMMSS = 15 chars.
    let utc = v.ends_with('Z');
    let core = if utc { &v[..v.len() - 1] } else { v };
    if core.len() < 15 || core.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let y: i64 = core[0..4].parse().ok()?;
    let mo: u32 = core[4..6].parse().ok()?;
    let d: u32 = core[6..8].parse().ok()?;
    let h: u32 = core[9..11].parse().ok()?;
    let mi: u32 = core[11..13].parse().ok()?;
    let s: u32 = core[13..15].parse().ok()?;
    ymd_hms_to_unix(y, mo, d, h, mi, s)
}

/// Convert a Gregorian (Y, M, D, h, m, s) tuple to Unix seconds. UTC.
fn ymd_hms_to_unix(y: i64, m: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<i64> {
    if !(1..=12).contains(&m) || d == 0 || d > 31 || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Howard Hinnant's days_from_civil: days since 1970-01-01.
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 {
        y_adj / 400
    } else {
        (y_adj - 399) / 400
    };
    let yoe = (y_adj - era * 400) as u64;
    let m_u = m as u64;
    let doy = (153 * (if m_u > 2 { m_u - 3 } else { m_u + 9 }) + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    Some(days * 86_400 + (h as i64) * 3600 + (mi as i64) * 60 + s as i64)
}

/// RFC 5545 §3.3.11 escape rules for TEXT values.
fn unescape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(';') => out.push(';'),
                Some(',') => out.push(','),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Render the parsed event into a single line for inclusion in the
/// briefing pipeline's snippet stream. Cheap, deterministic, no LLM.
pub fn render_for_brief(event: &IcsEvent) -> String {
    let summary = event.summary.as_deref().unwrap_or("(no title)");
    let start = event
        .start_unix
        .map(format_iso8601_z)
        .unwrap_or_else(|| "(time unknown)".to_owned());
    let end = event
        .end_unix
        .map(format_iso8601_z)
        .unwrap_or_else(|| "(open)".to_owned());
    let organizer = event
        .organizer_email
        .as_deref()
        .unwrap_or("(unknown organizer)");
    format!("[Calendar invite] {summary} — {start} → {end}, organised by {organizer}")
}

fn format_iso8601_z(unix: i64) -> String {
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

    const SAMPLE: &str = "\
BEGIN:VCALENDAR
PRODID:-//Mezaam Test//EN
VERSION:2.0
METHOD:REQUEST
BEGIN:VEVENT
UID:abc-123@example.com
DTSTART:20260425T140000Z
DTEND:20260425T150000Z
SUMMARY:Coffee with Marcel
DESCRIPTION:Quick catchup
LOCATION:Blue Bottle\\, SF
ORGANIZER:mailto:marcel@mistral.ai
ATTENDEE:mailto:garry@ycombinator.com
ATTENDEE:mailto:marcel@mistral.ai
END:VEVENT
END:VCALENDAR
";

    #[test]
    fn parses_a_typical_request_invite() {
        let e = parse(SAMPLE).expect("parsed");
        assert_eq!(e.summary.as_deref(), Some("Coffee with Marcel"));
        assert_eq!(e.location.as_deref(), Some("Blue Bottle, SF"));
        assert_eq!(e.organizer_email.as_deref(), Some("marcel@mistral.ai"));
        assert_eq!(e.attendee_emails.len(), 2);
        assert_eq!(e.method.as_deref(), Some("request"));
        assert!(e.is_request());
    }

    #[test]
    fn dtstart_utc_round_trip() {
        let e = parse(SAMPLE).expect("parsed");
        // 2026-04-25T14:00:00Z = 1777125600
        // 2026-04-25T15:00:00Z = 1777129200
        assert_eq!(e.start_unix, Some(1_777_125_600));
        assert_eq!(e.end_unix, Some(1_777_129_200));
    }

    #[test]
    fn unfolds_continuation_lines() {
        let raw = "\
BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART:20260101T090000Z
SUMMARY:Long descrip
 tion that is folded
END:VEVENT
END:VCALENDAR
";
        let e = parse(raw).expect("parsed");
        assert_eq!(
            e.summary.as_deref(),
            Some("Long description that is folded")
        );
    }

    #[test]
    fn date_only_dtstart_resolves_to_midnight_utc() {
        let raw = "\
BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART;VALUE=DATE:20260425
SUMMARY:All-day event
END:VEVENT
END:VCALENDAR
";
        let e = parse(raw).expect("parsed");
        // 2026-04-25T00:00:00Z = 1777075200
        assert_eq!(e.start_unix, Some(1_777_075_200));
    }

    #[test]
    fn cancel_method_classified() {
        let raw = SAMPLE.replace("METHOD:REQUEST", "METHOD:CANCEL");
        let e = parse(&raw).expect("parsed");
        assert!(e.is_cancel());
        assert!(!e.is_request());
    }

    #[test]
    fn rejects_event_with_no_summary_and_no_start() {
        let raw = "\
BEGIN:VCALENDAR
BEGIN:VEVENT
UID:empty@x.com
END:VEVENT
END:VCALENDAR
";
        assert!(parse(raw).is_none());
    }

    #[test]
    fn malformed_property_is_ignored() {
        let raw = "\
BEGIN:VCALENDAR
BEGIN:VEVENT
DTSTART:20260101T090000Z
nonsense without a colon
SUMMARY:Resilient
END:VEVENT
END:VCALENDAR
";
        let e = parse(raw).expect("parsed");
        assert_eq!(e.summary.as_deref(), Some("Resilient"));
    }
}
