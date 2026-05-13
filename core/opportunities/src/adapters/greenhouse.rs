//! Greenhouse — public job board API.
//!
//! Each tenant exposes `https://boards-api.greenhouse.io/v1/boards/<slug>/jobs`.
//! The source takes a list of company slugs (env-configurable); no
//! discovery of arbitrary companies is possible without the slug.

use async_trait::async_trait;
use mezaam_store::OpportunityUpsert;
use serde_json::Value;

use crate::{DiscoverResult, OpportunitySource};

pub struct GreenhouseSource {
    /// Company slugs to fetch. Set via `MEZAAM_GREENHOUSE_SLUGS` (CSV).
    pub slugs: Vec<String>,
}

impl Default for GreenhouseSource {
    fn default() -> Self {
        let raw = std::env::var("MEZAAM_GREENHOUSE_SLUGS").unwrap_or_default();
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
impl OpportunitySource for GreenhouseSource {
    fn name(&self) -> &'static str {
        "greenhouse"
    }

    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>> {
        if self.slugs.is_empty() {
            return Ok(vec![]);
        }
        let mut out = Vec::new();
        for slug in &self.slugs {
            let url = format!("https://boards-api.greenhouse.io/v1/boards/{slug}/jobs");
            let Ok(resp) = http.get(&url).send().await else {
                continue;
            };
            let Ok(raw) = resp.json::<Value>().await else {
                continue;
            };
            let Some(jobs) = raw.get("jobs").and_then(Value::as_array) else {
                continue;
            };
            for j in jobs {
                let Some(id) = j.get("id").and_then(Value::as_i64) else {
                    continue;
                };
                let title = j
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Role")
                    .to_owned();
                let apply_url = j
                    .get("absolute_url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if apply_url.is_empty() {
                    continue;
                }
                let location = j
                    .get("location")
                    .and_then(|l| l.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let remote = location.to_lowercase().contains("remote");

                out.push(OpportunityUpsert {
                    source: "greenhouse".into(),
                    external_id: format!("{slug}:{id}"),
                    kind: "job".into(),
                    title,
                    organization: slug.clone(),
                    location,
                    remote,
                    summary: String::new(),
                    apply_url,
                    tags: Vec::new(),
                    closes_at_unix: None,
                    posted_at_unix: None,
                    raw_json: j.to_string(),
                });
            }
        }
        Ok(out)
    }
}
