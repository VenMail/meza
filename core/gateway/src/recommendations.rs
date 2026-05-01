//! Recommendations engine — produces a single `RecommendedAction`
//! per inbound mail when the engine has enough confidence.
//!
//! ## Design
//!
//! Pure function. Takes the same fact set the briefing pipeline
//! already holds — Pass 1 ranked email, the relationships.md tier of
//! the sender, the memory.md open-thread set — and returns
//! `Option<RecommendedAction>`. The caller wires the action to the
//! `RecommendedActionCard` UI in Flutter.
//!
//! No LLM call in v1. Body drafts are deterministic templates. A
//! follow-up commit plugs in a tiny LLM polish step keyed on
//! `(kind, sender, atom)`; the function signature stays stable.
//!
//! ## Confidence calibration
//!
//! * **High** — known close-tier sender + explicit ask in subject; or
//!   known peer + active thread + action_needed.
//! * **Medium** — known peer with action_needed but no explicit ask.
//! * **Low** — unknown sender (suppressed unless user opens the bucket).
//!
//! Confidence drives whether the body draft is rendered eagerly. The
//! UI only auto-shows high; medium becomes a chip the user taps to
//! materialize the body.

use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecommendedAction {
    pub kind: RecommendedActionKind,
    /// Plain-language verb shown as the card header
    /// ("Reply to George", "Decline politely").
    pub verb_label: String,
    /// 1–3 sentence draft body. `None` for non-prose actions
    /// (archive, snooze, unsubscribe).
    pub body_draft: Option<String>,
    /// Why this action was suggested. Surfaced behind the "Why?"
    /// disclosure for auditability.
    pub rationale: String,
    pub confidence: Confidence,
    /// Calendar payload when the action is a meeting accept / propose.
    /// Lets the client call `/v1/calendar/insert` (or
    /// `/v1/calendar/respond`) without re-parsing the source `.ics`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_payload: Option<CalendarPayload>,
}

/// Calendar-side payload attached to meeting-shaped actions so the
/// client can RSVP or insert without re-parsing the source `.ics`.
/// All times are Unix seconds, UTC.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarPayload {
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub start_unix: i64,
    pub end_unix: i64,
    pub organizer_email: Option<String>,
    pub attendees: Vec<String>,
    /// When the original `.ics` carried a UID we plumb it through so
    /// the RSVP path can target the existing event instead of
    /// inserting a duplicate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ical_uid: Option<String>,
}

/// What we know about the sender from `relationships.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SenderTier {
    Close,
    Peer,
    Tracked,
    Vendor,
    Unknown,
}

/// Inputs the engine consults. Constructed by the gateway from
/// existing crate outputs — no new IO requested here.
#[derive(Debug, Clone)]
pub struct RecoContext<'a> {
    pub sender_address: &'a str,
    pub sender_voice_tag: Option<&'a str>, // "Marcel" not "Marcel Renoir"
    pub sender_tier: SenderTier,
    pub subject: &'a str,
    pub snippet: &'a str,
    pub urgency: &'a str, // from Pass 1: "high" | "normal" | "low"
    pub action_needed: bool,
    pub is_bulk: bool,
    pub has_unsubscribe_url: bool,
    pub thread_has_open_ask: bool, // from memory.md
    pub responder_count: u32,      // 1 = direct, ≥2 = replyAll candidate
    pub looks_like_meeting: bool,  // pre-classified by atomize intent
    /// When the source mail attached a parsed `.ics`, the engine
    /// upgrades from ProposeTime to AcceptMeeting and pipes the event
    /// straight through to the client so the RSVP can fire without a
    /// second round-trip.
    pub calendar_invite: Option<CalendarInviteHint>,
}

/// Subset of [`crate::briefings`]-side `IcsEvent` the recommendations
/// engine actually needs. Cheap to clone, owns its strings so the
/// caller can drop the parser early.
#[derive(Debug, Clone)]
pub struct CalendarInviteHint {
    pub summary: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start_unix: i64,
    pub end_unix: i64,
    pub organizer_email: Option<String>,
    pub attendees: Vec<String>,
    pub ical_uid: Option<String>,
}

/// Public entry point. Returns `None` when the engine has nothing
/// useful to suggest (the most common case, by design).
pub fn recommend(ctx: &RecoContext<'_>) -> Option<RecommendedAction> {
    // Bulk mail with an unsubscribe target — quick win.
    if ctx.is_bulk && ctx.has_unsubscribe_url {
        return Some(unsubscribe_action(ctx));
    }
    if ctx.is_bulk {
        return Some(archive_action(ctx, "Bulk mail you've already absorbed"));
    }

    // Meeting requests — accept-or-propose flow. A parsed `.ics` is a
    // strong signal even when the subject doesn't look meeting-shaped,
    // so the calendar_invite path bypasses the looks_like_meeting
    // heuristic entirely.
    let has_invite = ctx.calendar_invite.is_some();
    if (ctx.looks_like_meeting || has_invite)
        && matches!(
            ctx.sender_tier,
            SenderTier::Close | SenderTier::Peer | SenderTier::Tracked
        )
    {
        return Some(meeting_action(ctx));
    }

    // Action-needed mail from people we know.
    if ctx.action_needed
        && matches!(
            ctx.sender_tier,
            SenderTier::Close | SenderTier::Peer | SenderTier::Tracked
        )
    {
        return Some(reply_action(ctx));
    }

    // Pitch-shaped mail from unknown senders — suggest a polite decline.
    if matches!(ctx.sender_tier, SenderTier::Unknown) && looks_like_pitch(ctx.subject) {
        return Some(decline_action(ctx));
    }

    None
}

// ── Action builders ──────────────────────────────────────────────────────────

fn unsubscribe_action(ctx: &RecoContext<'_>) -> RecommendedAction {
    RecommendedAction {
        kind: RecommendedActionKind::Unsubscribe,
        verb_label: format!("Unsubscribe from {}", domain_of(ctx.sender_address)),
        body_draft: None,
        rationale: "Bulk sender carrying a List-Unsubscribe header. \
                    One tap removes it from your inbox without a reply."
            .into(),
        confidence: Confidence::High,
        calendar_payload: None,
    }
}

fn archive_action(ctx: &RecoContext<'_>, reason: &str) -> RecommendedAction {
    RecommendedAction {
        kind: RecommendedActionKind::Archive,
        verb_label: format!("Archive — {}", domain_of(ctx.sender_address)),
        body_draft: None,
        rationale: format!("{reason}. Already triaged into the news category."),
        confidence: Confidence::Medium,
        calendar_payload: None,
    }
}

fn meeting_action(ctx: &RecoContext<'_>) -> RecommendedAction {
    let voice = ctx
        .sender_voice_tag
        .unwrap_or_else(|| local_part(ctx.sender_address));
    // When the source mail carried a parsed `.ics`, prefer Accept and
    // attach the payload so the client can RSVP straight to the
    // existing event. Without an `.ics` we fall back to ProposeTime,
    // which inserts a fresh tentative event with two suggested slots.
    let (kind, verb, body, calendar_payload) = match &ctx.calendar_invite {
        Some(inv) => (
            RecommendedActionKind::AcceptMeeting,
            format!("Accept invite from {voice}"),
            Some(format!(
                "{voice}, locked in. See you on {}.",
                short_date_label(inv.start_unix)
            )),
            Some(CalendarPayload {
                summary: inv.summary.clone(),
                description: inv.description.clone(),
                location: inv.location.clone(),
                start_unix: inv.start_unix,
                end_unix: inv.end_unix,
                organizer_email: inv.organizer_email.clone(),
                attendees: inv.attendees.clone(),
                source_ical_uid: inv.ical_uid.clone(),
            }),
        ),
        None => (
            RecommendedActionKind::ProposeTime,
            format!("Propose times to {voice}"),
            Some(format!(
                "{voice}, happy to grab time. \
                 Does Tuesday or Thursday afternoon work, or shall I pull up your calendar?"
            )),
            None,
        ),
    };
    RecommendedAction {
        kind,
        verb_label: verb,
        body_draft: body,
        rationale: format!(
            "{voice} is in your relationships.md as a peer or close contact \
             and the message reads as a meeting request."
        ),
        confidence: Confidence::High,
        calendar_payload,
    }
}

fn reply_action(ctx: &RecoContext<'_>) -> RecommendedAction {
    let voice = ctx
        .sender_voice_tag
        .unwrap_or_else(|| local_part(ctx.sender_address));
    let kind = if ctx.responder_count >= 3 {
        RecommendedActionKind::ReplyAll
    } else {
        RecommendedActionKind::Reply
    };
    let confidence = if matches!(ctx.sender_tier, SenderTier::Close) && ctx.thread_has_open_ask {
        Confidence::High
    } else if matches!(ctx.sender_tier, SenderTier::Close | SenderTier::Peer) {
        Confidence::Medium
    } else {
        Confidence::Low
    };
    RecommendedAction {
        kind,
        verb_label: match kind {
            RecommendedActionKind::ReplyAll => format!("Reply all — including {voice}"),
            _ => format!("Reply to {voice}"),
        },
        body_draft: Some(default_reply_body(voice)),
        rationale: rationale_for_reply(ctx),
        confidence,
        calendar_payload: None,
    }
}

fn decline_action(ctx: &RecoContext<'_>) -> RecommendedAction {
    let domain = domain_of(ctx.sender_address);
    RecommendedAction {
        kind: RecommendedActionKind::Decline,
        verb_label: format!("Decline politely — {domain}"),
        body_draft: Some(
            "Thanks for reaching out. I'll review and revert if we're a fit. \
             For now I'm pacing intros conservatively."
                .into(),
        ),
        rationale: "Cold pitch from an unknown sender — a templated decline keeps \
                    the relationship warm without committing your time."
            .into(),
        confidence: Confidence::Medium,
        calendar_payload: None,
    }
}

fn rationale_for_reply(ctx: &RecoContext<'_>) -> String {
    match (ctx.sender_tier, ctx.thread_has_open_ask) {
        (SenderTier::Close, true) => {
            "Close contact in an active thread that's waiting on your reply.".into()
        }
        (SenderTier::Close, false) => {
            "Close contact flagged action-needed by Pass 1 triage.".into()
        }
        (SenderTier::Peer, true) => "Peer with an open ask still pending on you.".into(),
        _ => "Tracked contact with an action-needed signal.".into(),
    }
}

fn default_reply_body(voice: &str) -> String {
    format!("{voice}, got this — let me get back to you with specifics shortly.")
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn domain_of(addr: &str) -> String {
    addr.split('@').nth(1).unwrap_or("unknown").to_owned()
}

fn local_part(addr: &str) -> &str {
    addr.split('@').next().unwrap_or(addr)
}

fn short_date_label(unix: i64) -> String {
    // Reduced civil-from-days routine — we only need month + day for
    // the "See you on Apr 25" body, never the year.
    let z = unix.div_euclid(86_400) + 719_468;
    let era = if z >= 0 {
        z / 146_097
    } else {
        (z - 146_096) / 146_097
    };
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    const MON: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{} {}", MON[(mo as usize) - 1], d)
}

fn looks_like_pitch(subject: &str) -> bool {
    let s = subject.to_ascii_lowercase();
    s.contains("pitch")
        || s.contains("deck")
        || s.contains("partnership")
        || s.contains("opportunity")
        || s.contains("intro from")
        || s.contains("investment thesis")
        || s.contains("yc ")
        || s.contains("application")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(action_needed: bool) -> RecoContext<'static> {
        RecoContext {
            sender_address: "marcel@mistral.ai",
            sender_voice_tag: Some("Marcel"),
            sender_tier: SenderTier::Close,
            subject: "Re: Founder fellowship",
            snippet: "Ready to commit",
            urgency: "high",
            action_needed,
            is_bulk: false,
            has_unsubscribe_url: false,
            thread_has_open_ask: true,
            responder_count: 2,
            looks_like_meeting: false,
            calendar_invite: None,
        }
    }

    #[test]
    fn close_with_open_ask_yields_high_confidence_reply() {
        let r = recommend(&ctx(true)).unwrap();
        assert!(matches!(r.kind, RecommendedActionKind::Reply));
        assert!(matches!(r.confidence, Confidence::High));
        assert!(r.verb_label.contains("Marcel"));
        assert!(r.body_draft.is_some());
    }

    #[test]
    fn no_action_when_no_action_needed_and_no_special_signals() {
        let mut c = ctx(false);
        c.thread_has_open_ask = false;
        assert!(recommend(&c).is_none());
    }

    #[test]
    fn meeting_request_proposes_times() {
        let mut c = ctx(false);
        c.looks_like_meeting = true;
        let r = recommend(&c).unwrap();
        assert!(matches!(r.kind, RecommendedActionKind::ProposeTime));
        assert!(r
            .body_draft
            .unwrap()
            .to_ascii_lowercase()
            .contains("tuesday"));
    }

    #[test]
    fn bulk_with_unsubscribe_picks_unsubscribe() {
        let mut c = ctx(false);
        c.is_bulk = true;
        c.has_unsubscribe_url = true;
        c.sender_tier = SenderTier::Vendor;
        let r = recommend(&c).unwrap();
        assert!(matches!(r.kind, RecommendedActionKind::Unsubscribe));
    }

    #[test]
    fn unknown_pitch_yields_polite_decline() {
        let c = RecoContext {
            sender_address: "founder@flutterwave.com",
            sender_voice_tag: None,
            sender_tier: SenderTier::Unknown,
            subject: "YC W26 application — quick intro",
            snippet: "",
            urgency: "normal",
            action_needed: false,
            is_bulk: false,
            has_unsubscribe_url: false,
            thread_has_open_ask: false,
            responder_count: 1,
            looks_like_meeting: false,
            calendar_invite: None,
        };
        let r = recommend(&c).unwrap();
        assert!(matches!(r.kind, RecommendedActionKind::Decline));
    }

    #[test]
    fn ics_invite_upgrades_meeting_to_accept_with_payload() {
        let mut c = ctx(false);
        c.calendar_invite = Some(CalendarInviteHint {
            summary: "Coffee with Marcel".into(),
            description: None,
            location: Some("Blue Bottle".into()),
            start_unix: 1_777_125_600,
            end_unix: 1_777_129_200,
            organizer_email: Some("marcel@mistral.ai".into()),
            attendees: vec!["garry@yc.com".into()],
            ical_uid: Some("uid-abc".into()),
        });
        let r = recommend(&c).unwrap();
        assert!(matches!(r.kind, RecommendedActionKind::AcceptMeeting));
        let cal = r.calendar_payload.as_ref().expect("payload attached");
        assert_eq!(cal.summary, "Coffee with Marcel");
        assert_eq!(cal.start_unix, 1_777_125_600);
        assert_eq!(cal.source_ical_uid.as_deref(), Some("uid-abc"));
    }

    #[test]
    fn meeting_without_ics_falls_back_to_propose() {
        let mut c = ctx(false);
        c.looks_like_meeting = true;
        let r = recommend(&c).unwrap();
        assert!(matches!(r.kind, RecommendedActionKind::ProposeTime));
        assert!(r.calendar_payload.is_none());
    }

    #[test]
    fn three_responders_uses_reply_all() {
        let mut c = ctx(true);
        c.responder_count = 3;
        let r = recommend(&c).unwrap();
        assert!(matches!(r.kind, RecommendedActionKind::ReplyAll));
    }
}
