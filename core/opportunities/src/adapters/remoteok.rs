//! RemoteOK — public JSON feed.
//!
//! `GET https://remoteok.com/api` returns a JSON array; the first
//! element is a legal/disclaimer object we skip, the rest are listings.

use async_trait::async_trait;
use mezaam_store::OpportunityUpsert;
use serde_json::Value;

use crate::{DiscoverError, DiscoverResult, OpportunitySource};

pub struct RemoteOkSource;

#[async_trait]
impl OpportunitySource for RemoteOkSource {
    fn name(&self) -> &'static str {
        "remoteok"
    }

    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>> {
        let raw: Value = http
            .get("https://remoteok.com/api")
            .send()
            .await?
            .json()
            .await
            .map_err(|e| DiscoverError::Parse(format!("remoteok json: {e}")))?;

        let arr = raw
            .as_array()
            .ok_or_else(|| DiscoverError::Parse("remoteok: top-level not array".into()))?;

        let mut out = Vec::with_capacity(arr.len());
        for entry in arr.iter().skip(1) {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            let title = obj
                .get("position")
                .and_then(Value::as_str)
                .unwrap_or("Remote role")
                .to_owned();
            let organization = obj
                .get("company")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let summary = obj
                .get("description")
                .and_then(Value::as_str)
                .map(strip_html)
                .unwrap_or_default();
            let apply_url = obj
                .get("url")
                .and_then(Value::as_str)
                .or_else(|| obj.get("apply_url").and_then(Value::as_str))
                .unwrap_or("")
                .to_owned();
            if apply_url.is_empty() {
                continue;
            }
            let tags = obj
                .get("tags")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let posted_at_unix = obj.get("epoch").and_then(Value::as_i64).or_else(|| {
                obj.get("date")
                    .and_then(|d| d.as_str())
                    .and_then(|s| chrono_to_unix(s))
            });

            out.push(OpportunityUpsert {
                source: "remoteok".into(),
                external_id: id.to_owned(),
                kind: "job".into(),
                title,
                organization,
                location: "Remote".into(),
                remote: true,
                summary: truncate(&summary, 800),
                apply_url,
                tags,
                closes_at_unix: None,
                posted_at_unix,
                raw_json: entry.to_string(),
            });
        }
        Ok(out)
    }
}

fn strip_html(html: &str) -> String {
    // Lightweight strip — good enough for list previews. Full HTML→text
    // handling lives in `link_fetch` in the briefings crate and isn't
    // worth pulling in here.
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_owned()
    } else {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &s[..end])
    }
}

fn chrono_to_unix(_s: &str) -> Option<i64> {
    // RemoteOK usually supplies `epoch` already; fall back would need
    // chrono, not worth pulling in for an edge case.
    None
}
