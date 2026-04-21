//! Social network detection from email headers and notification patterns.
//!
//! Strategy:
//!   1. Scan "from" domain against a known-platform table.
//!   2. Classify notification subject lines to infer activity level.
//!   3. Extract profile URL hints from email signatures (best-effort regex).
//!
//! Nothing here contacts social platforms. All input is email text that has
//! already passed on-device PII redaction.

use std::collections::HashMap;

use crate::types::{SocialPlatform, SocialPlatformKind, SocialPresence};
use mezaam_proto::UserId;

/// One email's worth of signals: sender domain + redacted subject.
#[derive(Debug, Clone)]
pub struct EmailSignal {
    pub from_domain: String,
    pub subject_lower: String,
    /// Redacted signature text (may be empty if absent or fully redacted).
    pub signature_snippet: String,
}

/// Detect social platform presence from a batch of email signals.
///
/// Returns a [`SocialPresence`] with platform-level activity estimates.
/// Does not call any external service.
pub fn detect(user_id: UserId, signals: &[EmailSignal], now_unix: i64) -> SocialPresence {
    let mut platform_scores: HashMap<SocialPlatformKind, (u32, Option<String>)> = HashMap::new();

    for sig in signals {
        let kind = domain_to_platform(&sig.from_domain);
        let activity = score_notification_subject(&sig.subject_lower, kind);
        let url_hint = extract_profile_url(&sig.signature_snippet, kind);

        let entry = platform_scores.entry(kind).or_insert((0, None));
        entry.0 += activity;
        if entry.1.is_none() {
            entry.1 = url_hint;
        }
    }

    let platforms = platform_scores
        .into_iter()
        .map(|(kind, (score, url_hint))| SocialPlatform {
            kind,
            activity_level: score_to_level(score),
            profile_url_hint: url_hint,
        })
        .collect();

    SocialPresence {
        user_id,
        platforms,
        scanned_at_unix: now_unix,
    }
}

fn domain_to_platform(domain: &str) -> SocialPlatformKind {
    // Match on known notification sender domains.
    match domain {
        d if d.contains("linkedin.com") => SocialPlatformKind::LinkedIn,
        d if d.contains("twitter.com") || d.contains("x.com") => SocialPlatformKind::Twitter,
        d if d.contains("github.com") || d.contains("githubusercontent.com") => {
            SocialPlatformKind::GitHub
        }
        d if d.contains("substack.com") => SocialPlatformKind::Substack,
        d if d.contains("medium.com") => SocialPlatformKind::Medium,
        d if d.contains("youtube.com") || d.contains("youtubemail.com") => {
            SocialPlatformKind::YouTube
        }
        d if d.contains("instagram.com") => SocialPlatformKind::Instagram,
        d if d.contains("tiktok.com") => SocialPlatformKind::TikTok,
        d if d.contains("bsky.app") || d.contains("blueskyweb.xyz") => {
            SocialPlatformKind::Bluesky
        }
        _ => SocialPlatformKind::Other,
    }
}

/// Assign a raw score (higher = more active) from the notification subject.
/// LinkedIn "X people reacted to your post" = more active than "Someone
/// viewed your profile".
fn score_notification_subject(subject: &str, kind: SocialPlatformKind) -> u32 {
    let s = subject;
    match kind {
        SocialPlatformKind::LinkedIn => {
            if s.contains("reacted to your") || s.contains("commented on your") {
                3
            } else if s.contains("viewed your profile") || s.contains("connection") {
                1
            } else {
                1
            }
        }
        SocialPlatformKind::Twitter => {
            if s.contains("retweeted") || s.contains("replied") || s.contains("liked your") {
                3
            } else if s.contains("followed") || s.contains("direct message") {
                2
            } else {
                1
            }
        }
        SocialPlatformKind::GitHub => {
            if s.contains("pull request") || s.contains("pushed to") || s.contains("merged") {
                3
            } else if s.contains("starred") || s.contains("forked") {
                2
            } else {
                1
            }
        }
        SocialPlatformKind::Substack => {
            if s.contains("new subscriber") || s.contains("comment on your") {
                3
            } else {
                1
            }
        }
        _ => 1,
    }
}

fn score_to_level(raw: u32) -> u8 {
    match raw {
        0 => 0,
        1..=3 => 1,
        _ => 2,
    }
}

/// Best-effort extraction of a profile URL from an email signature snippet.
/// Returns None if no recognizable URL pattern is found.
fn extract_profile_url(snippet: &str, kind: SocialPlatformKind) -> Option<String> {
    let prefix = match kind {
        SocialPlatformKind::LinkedIn => "linkedin.com/in/",
        SocialPlatformKind::Twitter => "twitter.com/",
        SocialPlatformKind::GitHub => "github.com/",
        SocialPlatformKind::Substack => ".substack.com",
        _ => return None,
    };
    let lower = snippet.to_lowercase();
    let pos = lower.find(prefix)?;
    // Walk forward to a whitespace or end boundary.
    let rest = &snippet[pos..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '>' || c == '"' || c == '\'')
        .unwrap_or(rest.len().min(80));
    Some(format!("https://{}", &rest[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uid() -> UserId {
        UserId::new()
    }

    #[test]
    fn linkedin_notification_classified() {
        let signals = vec![EmailSignal {
            from_domain: "notifications@linkedin.com".into(),
            subject_lower: "someone reacted to your post".into(),
            signature_snippet: String::new(),
        }];
        let presence = detect(uid(), &signals, 0);
        let li = presence
            .platforms
            .iter()
            .find(|p| p.kind == SocialPlatformKind::LinkedIn);
        assert!(li.is_some(), "LinkedIn not detected");
        // Single reaction email → raw score 3 → occasional (level 1).
        // Level 2 requires score > 3 (multiple high-signal emails).
        assert_eq!(li.unwrap().activity_level, 1);
    }

    #[test]
    fn github_pull_request_email_is_active() {
        let signals = vec![
            EmailSignal {
                from_domain: "noreply@github.com".into(),
                subject_lower: "pull request merged in repo".into(),
                signature_snippet: String::new(),
            },
            EmailSignal {
                from_domain: "noreply@github.com".into(),
                subject_lower: "you pushed to main".into(),
                signature_snippet: String::new(),
            },
        ];
        let presence = detect(uid(), &signals, 0);
        let gh = presence
            .platforms
            .iter()
            .find(|p| p.kind == SocialPlatformKind::GitHub);
        assert_eq!(gh.unwrap().activity_level, 2);
    }

    #[test]
    fn profile_url_extracted_from_signature() {
        let url = extract_profile_url(
            "Connect on LinkedIn: linkedin.com/in/jdoe  |  twitter.com/jdoe",
            SocialPlatformKind::LinkedIn,
        );
        assert_eq!(url.as_deref(), Some("https://linkedin.com/in/jdoe"));
    }
}
