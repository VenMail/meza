//! MIME body extraction from Gmail `format=full` message JSON.
//!
//! No HTTP — takes the already-fetched `serde_json::Value` and returns
//! clean plain text capped at 4 000 chars. Cap was 2 000 but real test
//! inboxes had substantive content clipped mid-paragraph; 4 000 holds
//! almost every long personal email at the cost of ~2 KB per item.

use base64::{engine::general_purpose, Engine as _};
use serde_json::Value;

const BODY_CHAR_CAP: usize = 4000;

/// Extract clean body text from a Gmail `format=full` message value.
/// Returns an empty string if nothing readable is found.
pub fn extract_body(msg: &Value) -> String {
    let payload = &msg["payload"];
    let raw = extract_mime_part(payload).unwrap_or_default();
    let stripped = strip_reply_chain(&raw);
    let collapsed = collapse_blank_runs(stripped);
    let full_len = collapsed.chars().count();
    let out = truncate_chars(&collapsed, BODY_CHAR_CAP);
    if full_len > BODY_CHAR_CAP {
        tracing::debug!(
            original = full_len,
            cap = BODY_CHAR_CAP,
            "body_extract: clipped mail body",
        );
    }
    out
}

/// Walk the MIME part tree recursively.
/// Preference order: text/plain > text/html > nothing.
fn extract_mime_part(part: &Value) -> Option<String> {
    // Skip attachment parts (have non-empty filename)
    if part["filename"].as_str().map_or(false, |f| !f.is_empty()) {
        return None;
    }

    let mime = part["mimeType"].as_str().unwrap_or("");

    if mime == "text/plain" {
        return decode_body_data(&part["body"]["data"]);
    }

    if mime == "text/html" {
        return decode_body_data(&part["body"]["data"]).map(|h| strip_html(&h));
    }

    if mime.starts_with("multipart/") {
        let parts = part["parts"].as_array()?;

        // Collect plain text from all sub-parts first
        let plain: Vec<String> = parts
            .iter()
            .filter_map(|p| {
                let pm = p["mimeType"].as_str().unwrap_or("");
                if pm == "text/plain" || pm.starts_with("multipart/") {
                    extract_mime_part(p)
                } else {
                    None
                }
            })
            .collect();
        if !plain.is_empty() {
            return Some(plain.join("\n"));
        }

        // Fall back to HTML
        let html: Vec<String> = parts
            .iter()
            .filter_map(|p| {
                let pm = p["mimeType"].as_str().unwrap_or("");
                if pm == "text/html" {
                    extract_mime_part(p)
                } else {
                    None
                }
            })
            .collect();
        if !html.is_empty() {
            return Some(html.join("\n"));
        }
    }

    None
}

fn decode_body_data(data: &Value) -> Option<String> {
    let s = data.as_str()?;
    if s.is_empty() {
        return None;
    }
    // Gmail uses URL-safe base64. Try without padding, then with.
    let bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .or_else(|_| general_purpose::URL_SAFE.decode(s))
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Collect `AttachmentRef` entries from a full Gmail message.
/// Called alongside `extract_body` so we discover attachments in one pass.
pub fn collect_attachments(
    msg: &Value,
    out: &mut Vec<crate::types::AttachmentRef>,
) {
    let message_id = msg["id"].as_str().unwrap_or("").to_owned();
    collect_attachments_from_part(&msg["payload"], &message_id, out);
}

fn collect_attachments_from_part(
    part: &Value,
    message_id: &str,
    out: &mut Vec<crate::types::AttachmentRef>,
) {
    let filename = part["filename"].as_str().unwrap_or("");
    let mime = part["mimeType"].as_str().unwrap_or("");
    let attachment_id = part["body"]["attachmentId"].as_str().unwrap_or("");

    if !filename.is_empty() && !attachment_id.is_empty() {
        let lower_mime = mime.to_lowercase();
        // Only PDF, DOCX, PPTX
        let keep = lower_mime.contains("pdf")
            || lower_mime.contains("wordprocessingml")
            || lower_mime.contains("presentationml")
            || lower_mime.contains("openxmlformats")
            || filename.ends_with(".pdf")
            || filename.ends_with(".docx")
            || filename.ends_with(".pptx");
        if keep {
            out.push(crate::types::AttachmentRef {
                message_id: message_id.to_owned(),
                attachment_id: attachment_id.to_owned(),
                mime_type: mime.to_owned(),
                filename: filename.to_owned(),
            });
        }
    }

    // Recurse into sub-parts
    if let Some(parts) = part["parts"].as_array() {
        for p in parts {
            collect_attachments_from_part(p, message_id, out);
        }
    }
}

// ── HTML stripping ────────────────────────────────────────────────────────────

fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut in_script = false;
    let mut tag_buf = String::new();

    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag_buf.clear();
            }
            '>' => {
                let tag = tag_buf.trim().to_lowercase();
                if tag.starts_with("script") {
                    in_script = true;
                } else if tag.starts_with("/script") {
                    in_script = false;
                }
                // Block-level tags → newline
                let block_tag = tag.trim_start_matches('/');
                if matches!(
                    block_tag,
                    "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr"
                ) {
                    out.push('\n');
                }
                in_tag = false;
                tag_buf.clear();
            }
            _ if in_tag => {
                if tag_buf.len() < 32 {
                    tag_buf.push(c);
                }
            }
            _ if !in_script => {
                out.push(c);
            }
            _ => {}
        }
    }

    // Decode common HTML entities
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

// ── Reply-chain stripping ─────────────────────────────────────────────────────

fn strip_reply_chain(text: &str) -> &str {
    const MARKERS: &[&str] = &[
        "\nOn ",
        "\r\nOn ",
        "\n-----Original Message-----",
        "\n________________________________",
        "\n-- \n",
        "\n--\n",
        "\nFrom:",
        "\n>",
    ];

    let mut end = text.len();
    for marker in MARKERS {
        // Only cut at ">" if it starts a run of 3+ consecutive quoted lines
        if *marker == "\n>" {
            let mut consecutive = 0u32;
            let mut pos = 0usize;
            let mut run_start = 0usize;
            for line in text.lines() {
                let line_end = pos + line.len() + 1; // +1 for newline
                if line.starts_with('>') {
                    if consecutive == 0 {
                        run_start = pos;
                    }
                    consecutive += 1;
                    if consecutive >= 3 {
                        end = end.min(run_start);
                        break;
                    }
                } else {
                    consecutive = 0;
                }
                pos = line_end;
            }
        } else if let Some(p) = text.find(marker) {
            end = end.min(p);
        }
    }

    &text[..end]
}

// ── Whitespace normalisation ──────────────────────────────────────────────────

fn collapse_blank_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_count = 0u32;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank_count += 1;
            if blank_count <= 2 {
                out.push('\n');
            }
        } else {
            blank_count = 0;
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim().to_owned()
}

// ── UTF-8-safe truncation ─────────────────────────────────────────────────────

fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let mut end = 0;
    let mut count = 0;
    for (i, _c) in s.char_indices() {
        if count == n {
            end = i;
            break;
        }
        count += 1;
    }
    s[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_reply_chain_on_marker() {
        let text = "Hello world\nOn Mon, 1 Jan 2024, Alice wrote:\n> some old stuff";
        let cut = strip_reply_chain(text);
        assert_eq!(cut, "Hello world");
    }

    #[test]
    fn html_strip_basic() {
        let html = "<p>Hello <b>world</b></p>";
        let out = strip_html(html);
        assert!(out.contains("Hello"));
        assert!(out.contains("world"));
        assert!(!out.contains('<'));
    }

    #[test]
    fn truncate_chars_safe() {
        let s = "hello world";
        assert_eq!(truncate_chars(s, 5), "hello");
        // Unicode safe
        let s2 = "café";
        assert_eq!(truncate_chars(s2, 3).chars().count(), 3);
    }
}
