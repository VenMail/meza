//! Fetch a URL and extract readable article text.
//!
//! Skips known tracker/unsubscribe patterns. Tries CSS selectors for
//! article content before falling back to all `<p>` tags.

use scraper::{Html, Selector};

const MAX_CHARS: usize = 3000;
const TIMEOUT_SECS: u64 = 6;

/// Fetch `url` and return the readable text body, or `None` on failure.
pub async fn fetch(client: &reqwest::Client, url: &str) -> Option<String> {
    if is_junk_url(url) {
        return None;
    }

    let resp = client
        .get(url)
        .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
        .header("User-Agent", "Mozilla/5.0 (compatible; Mezaam/1.0)")
        .send()
        .await
        .ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let html = resp.text().await.ok()?;
    let text = extract_readable(&html)?;

    if text.trim().len() < 80 {
        return None;
    }

    Some(truncate_chars(&text, MAX_CHARS))
}

// ── Skip patterns ─────────────────────────────────────────────────────────────

fn is_junk_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    // Unsubscribe / track / pixel links
    lower.contains("unsubscribe")
        || lower.contains("optout")
        || lower.contains("opt-out")
        || lower.contains("track.")
        || lower.contains("/track/")
        || lower.contains("click.")
        || lower.contains("beacon")
        || lower.contains("pixel")
        // Social media redirects — don't scrape social
        || lower.contains("twitter.com")
        || lower.contains("x.com/")
        || lower.contains("linkedin.com")
        || lower.contains("facebook.com")
        || lower.contains("instagram.com")
        // Auth / login pages
        || lower.contains("/login")
        || lower.contains("/signin")
        || lower.contains("/auth")
}

// ── Readability extraction ────────────────────────────────────────────────────

fn extract_readable(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);

    // 1. Try semantic article/main containers
    let article_sel =
        Selector::parse("article, main, [role=main], .article, .post-content, .entry-content")
            .ok()?;
    for elem in doc.select(&article_sel) {
        let text = elem_text(&elem);
        if text.len() > 200 {
            return Some(text);
        }
    }

    // 2. Collect all <p> tags with meaningful content
    let p_sel = Selector::parse("p").ok()?;
    let paragraphs: Vec<String> = doc
        .select(&p_sel)
        .map(|e| elem_text(&e))
        .filter(|t| t.len() > 80)
        .collect();
    if !paragraphs.is_empty() {
        return Some(paragraphs.join("\n\n"));
    }

    // 3. Fallback: body text
    let body_sel = Selector::parse("body").ok()?;
    if let Some(body) = doc.select(&body_sel).next() {
        let text = elem_text(&body);
        if text.len() > 80 {
            return Some(text);
        }
    }

    None
}

fn elem_text(elem: &scraper::ElementRef<'_>) -> String {
    let raw: String = elem.text().collect::<Vec<_>>().join(" ");
    // Collapse whitespace
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ── Utility ───────────────────────────────────────────────────────────────────

fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let mut end = 0;
    let mut count = 0;
    for (i, _) in s.char_indices() {
        if count == n {
            end = i;
            break;
        }
        count += 1;
    }
    s[..end].to_owned()
}
