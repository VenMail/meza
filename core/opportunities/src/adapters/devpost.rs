//! Devpost — `/hackathons.json` returns a flat JSON list.

use async_trait::async_trait;
use mezaam_store::OpportunityUpsert;
use serde_json::Value;

use crate::{DiscoverError, DiscoverResult, OpportunitySource};

pub struct DevpostSource;

#[async_trait]
impl OpportunitySource for DevpostSource {
    fn name(&self) -> &'static str {
        "devpost"
    }

    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>> {
        let raw: Value = http
            .get("https://devpost.com/api/hackathons")
            .send()
            .await?
            .json()
            .await
            .map_err(|e| DiscoverError::Parse(format!("devpost: {e}")))?;

        let arr = raw.get("hackathons").and_then(Value::as_array);
        let Some(arr) = arr else { return Ok(vec![]) };

        let mut out = Vec::with_capacity(arr.len());
        for h in arr {
            let Some(id) = h.get("id").and_then(Value::as_i64) else {
                continue;
            };
            let title = h
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Hackathon")
                .to_owned();
            let apply_url = h
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if apply_url.is_empty() {
                continue;
            }
            let summary = h
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let location = h
                .get("displayed_location")
                .and_then(|d| d.get("location"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let remote = location.eq_ignore_ascii_case("online") || location.is_empty();

            out.push(OpportunityUpsert {
                source: "devpost".into(),
                external_id: id.to_string(),
                kind: "competition".into(),
                title,
                organization: "Devpost".into(),
                location,
                remote,
                summary,
                apply_url,
                tags: vec!["hackathon".into()],
                closes_at_unix: None,
                posted_at_unix: None,
                raw_json: h.to_string(),
            });
        }
        Ok(out)
    }
}
