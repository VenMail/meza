//! Lever — public job board API.
//!
//! Each tenant exposes `https://api.lever.co/v0/postings/<slug>?mode=json`.

use async_trait::async_trait;
use mezaam_store::OpportunityUpsert;
use serde_json::Value;

use crate::{DiscoverResult, OpportunitySource};

pub struct LeverSource {
    pub slugs: Vec<String>,
}

impl Default for LeverSource {
    fn default() -> Self {
        let raw = std::env::var("MEZAAM_LEVER_SLUGS").unwrap_or_default();
        let slugs = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        Self { slugs }
    }
}

#[async_trait]
impl OpportunitySource for LeverSource {
    fn name(&self) -> &'static str {
        "lever"
    }

    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>> {
        if self.slugs.is_empty() {
            return Ok(vec![]);
        }
        let mut out = Vec::new();
        for slug in &self.slugs {
            let url = format!("https://api.lever.co/v0/postings/{slug}?mode=json");
            let Ok(resp) = http.get(&url).send().await else {
                continue;
            };
            let Ok(raw) = resp.json::<Value>().await else {
                continue;
            };
            let Some(list) = raw.as_array() else { continue };
            for p in list {
                let Some(id) = p.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let title = p
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("Role")
                    .to_owned();
                let apply_url = p
                    .get("hostedUrl")
                    .and_then(Value::as_str)
                    .or_else(|| p.get("applyUrl").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_owned();
                if apply_url.is_empty() {
                    continue;
                }
                let location = p
                    .get("categories")
                    .and_then(|c| c.get("location"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let remote = location.to_lowercase().contains("remote");
                let summary = p
                    .get("descriptionPlain")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(500)
                    .collect::<String>();

                out.push(OpportunityUpsert {
                    source: "lever".into(),
                    external_id: format!("{slug}:{id}"),
                    kind: "job".into(),
                    title,
                    organization: slug.clone(),
                    location,
                    remote,
                    summary,
                    apply_url,
                    tags: Vec::new(),
                    closes_at_unix: None,
                    posted_at_unix: p
                        .get("createdAt")
                        .and_then(Value::as_i64)
                        .map(|ms| ms / 1000),
                    raw_json: p.to_string(),
                });
            }
        }
        Ok(out)
    }
}
