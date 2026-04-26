//! Extract plain text from PDF, DOCX, and PPTX attachment bytes.
//!
//! No HTTP — takes raw bytes returned by the Gmail attachments API and
//! returns plain text truncated to `MAX_CHARS` chars.

use std::io::Read;

const MAX_CHARS: usize = 3000;

/// Extract text from attachment bytes.
/// `mime_type` and `filename` used to choose the extraction path.
/// Returns `None` if the format is unsupported or extraction fails.
pub fn extract(bytes: &[u8], mime_type: &str, filename: &str) -> Option<String> {
    let mt = mime_type.to_lowercase();
    let name = filename.to_lowercase();

    if mt.contains("pdf") || name.ends_with(".pdf") {
        extract_pdf(bytes)
    } else if mt.contains("wordprocessingml") || name.ends_with(".docx") {
        extract_docx(bytes)
    } else if mt.contains("presentationml") || name.ends_with(".pptx") {
        extract_pptx(bytes)
    } else if mt.contains("text/calendar") || name.ends_with(".ics") {
        extract_ics(bytes)
    } else {
        None
    }
}

/// Calendar invite — render the parsed event as a single-line summary
/// the briefing pipeline can splice into the LLM input alongside the
/// rest of the email body. Round-tripping through `crate::ics::parse`
/// also picks up the `iCalUID`, `DTSTART`, and organizer for the
/// recommendations engine to consume separately.
fn extract_ics(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let event = crate::ics::parse(text)?;
    Some(crate::ics::render_for_brief(&event))
}

// ── PDF ───────────────────────────────────────────────────────────────────────

fn extract_pdf(bytes: &[u8]) -> Option<String> {
    match pdf_extract::extract_text_from_mem(bytes) {
        Ok(text) => {
            let cleaned = text
                .lines()
                .filter(|l| l.len() > 2)
                .collect::<Vec<_>>()
                .join("\n");
            Some(truncate_chars(&cleaned, MAX_CHARS))
        }
        Err(e) => {
            tracing::debug!("pdf extract failed: {e}");
            None
        }
    }
}

// ── DOCX ──────────────────────────────────────────────────────────────────────

fn extract_docx(bytes: &[u8]) -> Option<String> {
    extract_zip_xml(bytes, |name| name == "word/document.xml", b"t")
}

// ── PPTX ──────────────────────────────────────────────────────────────────────

fn extract_pptx(bytes: &[u8]) -> Option<String> {
    extract_zip_xml(
        bytes,
        |name| name.starts_with("ppt/slides/slide") && name.ends_with(".xml"),
        b"t",
    )
}

// ── Shared ZIP+XML helper ─────────────────────────────────────────────────────

fn extract_zip_xml(
    bytes: &[u8],
    file_filter: impl Fn(&str) -> bool,
    target_local_name: &[u8],
) -> Option<String> {
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).ok()?;
    let mut all_text = String::new();

    for i in 0..archive.len() {
        let mut file = match archive.by_index(i) {
            Ok(f) => f,
            Err(_) => continue,
        };
        if !file_filter(file.name()) {
            continue;
        }
        let mut content = String::new();
        if file.read_to_string(&mut content).is_err() {
            continue;
        }
        let chunk = extract_xml_text(&content, target_local_name);
        if !chunk.is_empty() {
            all_text.push_str(&chunk);
            all_text.push('\n');
        }
    }

    if all_text.is_empty() {
        None
    } else {
        Some(truncate_chars(all_text.trim(), MAX_CHARS))
    }
}

/// Extract text from XML nodes whose local name matches `target`.
/// E.g. target=b"t" matches both `w:t` (Word) and `a:t` (PowerPoint).
fn extract_xml_text(xml: &str, target: &[u8]) -> String {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    let mut in_target = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                in_target = e.local_name().as_ref() == target;
            }
            Ok(Event::Text(e)) if in_target => {
                if let Ok(t) = e.unescape() {
                    let s = t.trim().to_owned();
                    if !s.is_empty() {
                        parts.push(s);
                    }
                }
            }
            Ok(Event::End(_)) => {
                in_target = false;
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    parts.join(" ")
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
