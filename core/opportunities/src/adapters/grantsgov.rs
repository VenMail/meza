//! Grants.gov — public search2 JSON API.
//!
//! `POST https://api.grants.gov/v1/api/search2` with an empty filter
//! body returns the most recent opportunities (default page size 25).

use async_trait::async_trait;
use mezaam_store::OpportunityUpsert;
use serde_json::{json, Value};

use crate::{DiscoverError, DiscoverResult, OpportunitySource};

pub struct GrantsGovSource;

#[async_trait]
impl OpportunitySource for GrantsGovSource {
    fn name(&self) -> &'static str {
        "grantsgov"
    }

    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>> {
        let body = json!({
            "keyword": "",
            "oppStatuses": "forecasted|posted",
            "rows": 25,
            "sortBy": "openDate|desc"
        });

        let raw: Value = http
            .post("https://api.grants.gov/v1/api/search2")
            .json(&body)
            .send()
            .await?
            .json()
            .await
            .map_err(|e| DiscoverError::Parse(format!("grantsgov: {e}")))?;

        let list = raw
            .pointer("/data/oppHits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut out = Vec::with_capacity(list.len());
        for g in list {
            let Some(id) = g.get("id").and_then(|v| {
                v.as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().map(str::to_owned))
            }) else {
                continue;
            };
            let title = g
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Grant")
                .to_owned();
            let org = g
                .get("agency")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let number = g
                .get("number")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_owned();
            let apply_url = format!("https://grants.gov/search-results-detail/{number}");
            let summary = g
                .get("docType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();

            out.push(OpportunityUpsert {
                source: "grantsgov".into(),
                external_id: id,
                kind: "grant".into(),
                title,
                organization: org,
                location: "United States".into(),
                remote: false,
                summary,
                apply_url,
                tags: vec!["grant".into(), "federal".into()],
                closes_at_unix: parse_mdy(g.get("closeDate").and_then(Value::as_str).unwrap_or("")),
                posted_at_unix: parse_mdy(g.get("openDate").and_then(Value::as_str).unwrap_or("")),
                raw_json: g.to_string(),
            });
        }
        Ok(out)
    }
}

/// Parse Grants.gov's `MM/DD/YYYY` date strings without pulling chrono.
fn parse_mdy(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() != 3 {
        return None;
    }
    let month: i64 = parts[0].parse().ok()?;
    let day: i64 = parts[1].parse().ok()?;
    let year: i64 = parts[2].parse().ok()?;
    // Civil-to-days algorithm (Howard Hinnant): years start in March.
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400)
}
