//! OpportunityDesk — scrape the homepage's opportunity grid.
//!
//! No public API. The homepage + `/category/` pages render a grid of
//! article cards. We pull the homepage once per run, parse the anchors
//! inside `.td-module-container` blocks, and map each to an upsert.
//! Kind inference is a coarse keyword match on the title.

use async_trait::async_trait;
use mezaam_store::OpportunityUpsert;
use scraper::{Html, Selector};

use crate::{DiscoverError, DiscoverResult, OpportunitySource};

pub struct OpportunityDeskSource;

#[async_trait]
impl OpportunitySource for OpportunityDeskSource {
    fn name(&self) -> &'static str {
        "opportunitydesk"
    }

    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>> {
        let html = match http.get("https://opportunitydesk.org/").send().await {
            Ok(r) => r.text().await.unwrap_or_default(),
            Err(_) => return Ok(vec![]),
        };

        let doc = Html::parse_document(&html);
        let module_sel = Selector::parse("div.td-module-container")
            .map_err(|e| DiscoverError::Parse(format!("selector: {e}")))?;
        let title_sel = Selector::parse("h3.entry-title a, h4.entry-title a, .td-module-title a")
            .map_err(|e| DiscoverError::Parse(format!("selector: {e}")))?;
        let excerpt_sel = Selector::parse(".td-excerpt")
            .map_err(|e| DiscoverError::Parse(format!("selector: {e}")))?;

        let mut out = Vec::new();
        for block in doc.select(&module_sel) {
            let Some(a) = block.select(&title_sel).next() else {
                continue;
            };
            let url = a.value().attr("href").unwrap_or("").to_owned();
            if url.is_empty() {
                continue;
            }
            let title = a.text().collect::<String>().trim().to_owned();
            if title.is_empty() {
                continue;
            }
            let summary = block
                .select(&excerpt_sel)
                .next()
                .map(|e| e.text().collect::<String>().trim().to_owned())
                .unwrap_or_default();
            let id = url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(&url)
                .to_owned();
            let kind = classify(&title);

            out.push(OpportunityUpsert {
                source: "opportunitydesk".into(),
                external_id: id,
                kind,
                title,
                organization: "OpportunityDesk".into(),
                location: String::new(),
                remote: false,
                summary,
                apply_url: url,
                tags: vec!["aggregator".into()],
                closes_at_unix: None,
                posted_at_unix: None,
                raw_json: String::new(),
            });
        }
        Ok(out)
    }
}

fn classify(title: &str) -> String {
    let t = title.to_lowercase();
    if t.contains("scholarship") || t.contains("fellowship") {
        "scholarship".into()
    } else if t.contains("grant") || t.contains("funding") || t.contains("fund") {
        "grant".into()
    } else if t.contains("competition")
        || t.contains("challenge")
        || t.contains("hackathon")
        || t.contains("award")
        || t.contains("prize")
    {
        "competition".into()
    } else if t.contains("conference")
        || t.contains("summit")
        || t.contains("forum")
        || t.contains("webinar")
        || t.contains("event")
    {
        "event".into()
    } else if t.contains("internship") || t.contains("job") || t.contains("hiring") {
        "job".into()
    } else {
        "opportunity".into()
    }
}
