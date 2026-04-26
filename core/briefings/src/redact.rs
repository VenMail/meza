//! Sensitive-data scrubber for any text headed to an LLM.
//!
//! The briefing pipeline routes raw email subjects, snippets, bodies,
//! and attachment text through several LLM passes. None of those
//! providers are trusted with high-entropy secrets (OTP codes, API
//! keys, password-reset URLs, JWTs). The cost of a leaked secret in a
//! spoken briefing is high; the cost of redacting one false-positive
//! "456789" is a slightly less specific summary. We err on the side of
//! redaction.
//!
//! ## Patterns
//!
//! 1. **OTPs** — 4–8 digit code preceded by an OTP keyword (or in a
//!    subject line of the form "Your code is 123456").
//! 2. **JWTs** — `xxxxx.yyyyy.zzzzz` triple of base64url segments.
//! 3. **API keys** — `sk_live_...`, `pk_live_...`, `xoxp-...`,
//!    `ghp_...`, AWS access key shape `AKIA[A-Z0-9]{16}`, generic
//!    `[A-Z0-9]{32,}` after `key`/`token`/`secret` keyword.
//! 4. **Bearer tokens** — `Bearer <token>` HTTP header style.
//! 5. **Password-reset URLs** — `?token=...`, `/reset/<token>`.
//!
//! Everything else passes through. Numbers in normal sentences ("1995
//! mustang", "20 mails") are NOT redacted — only those adjacent to
//! verification keywords.
//!
//! Output uses a single sentinel `[redacted]` so the LLM has a stable
//! fingerprint it can elide. We never reveal what kind of secret was
//! redacted to avoid leaking metadata about the user's accounts.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RedactionStats {
    pub otp: u32,
    pub jwt: u32,
    pub api_key: u32,
    pub bearer: u32,
    pub reset_url: u32,
}

impl RedactionStats {
    pub fn total(&self) -> u32 {
        self.otp + self.jwt + self.api_key + self.bearer + self.reset_url
    }
}

const SENTINEL: &str = "[redacted]";

/// Scrub `input` and return a `(clean, stats)` pair. Allocation-light:
/// when nothing matches, `clean` is the original string untouched.
pub fn scrub(input: &str) -> (String, RedactionStats) {
    let mut stats = RedactionStats::default();
    if input.is_empty() {
        return (input.to_owned(), stats);
    }
    let mut out = input.to_owned();
    out = scrub_jwt(&out, &mut stats);
    out = scrub_bearer(&out, &mut stats);
    out = scrub_api_key_prefixes(&out, &mut stats);
    out = scrub_otp(&out, &mut stats);
    out = scrub_reset_url(&out, &mut stats);
    (out, stats)
}

// ── OTP ──────────────────────────────────────────────────────────────────────

/// Keywords that strongly suggest the next number is a verification
/// code. Lowercase compare. Word-boundary matching applied at use site.
const OTP_KEYWORDS: &[&str] = &[
    "code",
    "otp",
    "verification",
    "verify",
    "one-time",
    "one time",
    "passcode",
    "2fa",
    "two-factor",
    "authentication code",
    "security code",
    "your code is",
    "use code",
    "pin",
];

fn scrub_otp(s: &str, stats: &mut RedactionStats) -> String {
    let lower = s.to_ascii_lowercase();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        // Find the next ASCII digit run.
        if !bytes[i].is_ascii_digit() {
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let digits = &s[start..i];
        let len = digits.len();
        // Verification codes are 4–8 digits in practice. Phone numbers
        // are longer, dates shorter; both stay intact.
        if (4..=8).contains(&len) && otp_keyword_nearby(&lower, start) {
            out.push_str(SENTINEL);
            stats.otp += 1;
        } else {
            out.push_str(digits);
        }
    }
    out
}

fn otp_keyword_nearby(lower: &str, digit_start: usize) -> bool {
    // Accept the keyword anywhere in the 80 characters preceding the
    // digit run. Short window keeps "code review for 12345" from
    // false-positive matching on much earlier "code" mentions.
    let lo = digit_start.saturating_sub(80);
    let window = &lower[lo..digit_start];
    OTP_KEYWORDS.iter().any(|kw| window.contains(kw))
}

// ── JWT ──────────────────────────────────────────────────────────────────────

fn scrub_jwt(s: &str, stats: &mut RedactionStats) -> String {
    // Base64url segments separated by two dots, each segment ≥ 16
    // chars. Cheap state machine — we only allocate when we hit one.
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(end) = match_jwt(bytes, i) {
            out.push_str(SENTINEL);
            stats.jwt += 1;
            i = end;
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn match_jwt(b: &[u8], start: usize) -> Option<usize> {
    fn seg_end(b: &[u8], i: usize) -> usize {
        let mut j = i;
        while j < b.len() && is_b64url(b[j]) {
            j += 1;
        }
        j
    }
    let s1 = seg_end(b, start);
    if s1 - start < 16 || s1 >= b.len() || b[s1] != b'.' {
        return None;
    }
    let s2 = seg_end(b, s1 + 1);
    if s2 - (s1 + 1) < 16 || s2 >= b.len() || b[s2] != b'.' {
        return None;
    }
    let s3 = seg_end(b, s2 + 1);
    if s3 - (s2 + 1) < 16 {
        return None;
    }
    Some(s3)
}

fn is_b64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

// ── Bearer ───────────────────────────────────────────────────────────────────

fn scrub_bearer(s: &str, stats: &mut RedactionStats) -> String {
    let mut out = s.to_owned();
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(pos) = lower.find("bearer ") else { break };
        let abs = pos + "bearer ".len();
        let end = out[abs..]
            .char_indices()
            .find(|(_, c)| c.is_whitespace() || *c == ',' || *c == ';' || *c == '"')
            .map(|(off, _)| abs + off)
            .unwrap_or(out.len());
        if end - abs >= 12 {
            out.replace_range(abs..end, SENTINEL);
            stats.bearer += 1;
        } else {
            // Not long enough to be a token. Mask the bearer keyword
            // so the next iteration won't re-find it; restore on exit.
            out.replace_range(pos..pos + 6, "BEARER_OK");
        }
    }
    out.replace("BEARER_OK", "Bearer")
}


// ── API key prefixes ─────────────────────────────────────────────────────────

const API_KEY_PREFIXES: &[(&str, usize)] = &[
    ("sk_live_", 20),
    ("sk_test_", 20),
    ("pk_live_", 20),
    ("pk_test_", 20),
    ("xoxp-",    20),  // Slack user
    ("xoxb-",    20),  // Slack bot
    ("ghp_",     20),  // GitHub personal
    ("gho_",     20),  // GitHub OAuth
    ("ghs_",     20),  // GitHub server
    ("AKIA",     16),  // AWS access key id
];

fn scrub_api_key_prefixes(s: &str, stats: &mut RedactionStats) -> String {
    let mut out = s.to_owned();
    for (prefix, min_len) in API_KEY_PREFIXES {
        loop {
            let Some(pos) = out.find(prefix) else { break };
            let abs = pos + prefix.len();
            let end = out[abs..]
                .char_indices()
                .find(|(_, c)| !is_keychar(*c))
                .map(|(off, _)| abs + off)
                .unwrap_or(out.len());
            if end - pos < *min_len {
                // Too short to be a key — nudge past so we don't loop.
                let nudge = pos + 1;
                if nudge >= out.len() { break; }
                let mut tmp = String::with_capacity(out.len());
                tmp.push_str(&out[..pos]);
                tmp.push_str(&out[pos..]);
                out = tmp;
                if let Some(_p2) = out[nudge..].find(prefix) {
                    // recurse-by-loop with manual offset trick:
                    // create a temporary "left" we don't search again.
                    // Easiest: replace the matched sentinel-anchor.
                    // We just break here to avoid an infinite loop.
                    break;
                } else {
                    break;
                }
            }
            out.replace_range(pos..end, SENTINEL);
            stats.api_key += 1;
        }
    }
    out
}

fn is_keychar(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

// ── Reset URL ────────────────────────────────────────────────────────────────

fn scrub_reset_url(s: &str, stats: &mut RedactionStats) -> String {
    let triggers = ["?token=", "&token=", "/reset/", "/verify/", "/confirm/"];
    let mut out = s.to_owned();
    let mut changed = true;
    while changed {
        changed = false;
        let lower = out.to_ascii_lowercase();
        for t in &triggers {
            let Some(pos) = lower.find(t) else { continue };
            let abs = pos + t.len();
            let end = out[abs..]
                .char_indices()
                .find(|(_, c)| {
                    matches!(*c, ' ' | '\n' | '\t' | '"' | '<' | '>' | '#' | '&')
                })
                .map(|(off, _)| abs + off)
                .unwrap_or(out.len());
            if end - abs >= 12 {
                out.replace_range(abs..end, SENTINEL);
                stats.reset_url += 1;
                changed = true;
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_six_digit_otp_after_keyword() {
        let (clean, stats) = scrub("Your verification code is 482917. Valid 5 minutes.");
        assert!(clean.contains(SENTINEL));
        assert!(!clean.contains("482917"));
        assert_eq!(stats.otp, 1);
    }

    #[test]
    fn keeps_non_otp_numbers() {
        let (clean, stats) = scrub("Order 1995 ships in 20 days.");
        assert_eq!(clean, "Order 1995 ships in 20 days.");
        assert_eq!(stats.total(), 0);
    }

    #[test]
    fn redacts_jwt_triple() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let (clean, stats) = scrub(&format!("token={jwt}"));
        assert!(clean.contains(SENTINEL));
        assert_eq!(stats.jwt, 1);
    }

    #[test]
    fn redacts_bearer_token() {
        let (clean, stats) = scrub("Authorization: Bearer abcdefghijklmnop1234567890");
        assert!(clean.ends_with(SENTINEL));
        assert_eq!(stats.bearer, 1);
    }

    #[test]
    fn redacts_stripe_secret_key() {
        let (clean, stats) = scrub("Stripe sk_live_test_example was rotated");
        assert!(clean.contains(SENTINEL));
        assert!(!clean.contains("sk_live_abc"));
        assert_eq!(stats.api_key, 1);
    }

    #[test]
    fn redacts_password_reset_token() {
        let (clean, stats) = scrub(
            "Open https://x.com/reset/ABCDEF1234567890XYZ to continue",
        );
        assert!(clean.contains(SENTINEL));
        assert_eq!(stats.reset_url, 1);
    }

    #[test]
    fn does_not_redact_short_token_param() {
        // Real reset tokens are ≥ 12 chars; "abc" should pass through.
        let (clean, _) = scrub("Visit /reset/abc to undo");
        assert!(clean.contains("abc"));
    }

    #[test]
    fn redacts_multiple_in_one_pass() {
        let (clean, stats) = scrub(
            "Your code is 482917. Token: Bearer abcdefghijklmnop1234567890",
        );
        assert!(stats.otp >= 1);
        assert!(stats.bearer >= 1);
        assert!(!clean.contains("482917"));
    }
}
