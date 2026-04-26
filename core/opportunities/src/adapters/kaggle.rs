//! Kaggle — competition RSS fallback.
//!
//! The full Kaggle API needs an auth token; the public RSS at
//! `kaggle.com/competitions.rss` is open and good enough for the
//! catalog. Parser is deliberately tiny: subject line → title, link →
//! apply_url, description → summary.

use async_trait::async_trait;
use mezaam_store::OpportunityUpsert;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

use crate::{DiscoverError, DiscoverResult, OpportunitySource};

pub struct KaggleSource;

#[async_trait]
impl OpportunitySource for KaggleSource {
    fn name(&self) -> &'static str {
        "kaggle"
    }

    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>> {
        let xml = match http
            .get("https://www.kaggle.com/competitions.rss")
            .send()
            .await
        {
            Ok(r) => r.text().await.unwrap_or_default(),
            Err(_) => return Ok(vec![]),
        };
        parse_rss(&xml).map_err(|e| DiscoverError::Parse(format!("kaggle rss: {e}")))
    }
}

fn parse_rss(xml: &str) -> Result<Vec<OpportunityUpsert>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut out = Vec::new();

    let mut in_item = false;
    let mut title = String::new();
    let mut link = String::new();
    let mut desc = String::new();
    let mut current: Option<&'static str> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"item" => {
                    in_item = true;
                    title.clear();
                    link.clear();
                    desc.clear();
                }
                b"title" if in_item => current = Some("title"),
                b"link" if in_item => current = Some("link"),
                b"description" if in_item => current = Some("desc"),
                _ => {}
            },
            Ok(Event::Text(t)) => {
                if let Some(field) = current {
                    let s = t.unescape().unwrap_or_default().to_string();
                    match field {
                        "title" => title.push_str(&s),
                        "link" => link.push_str(&s),
                        "desc" => desc.push_str(&s),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"item" => {
                    if !link.is_empty() {
                        let id = link
                            .rsplit('/')
                            .find(|s| !s.is_empty())
                            .unwrap_or(&link)
                            .to_owned();
                        out.push(OpportunityUpsert {
                            source: "kaggle".into(),
                            external_id: id,
                            kind: "competition".into(),
                            title: title.clone(),
                            organization: "Kaggle".into(),
                            location: "Online".into(),
                            remote: true,
                            summary: desc.clone(),
                            apply_url: link.clone(),
                            tags: vec!["ml".into(), "competition".into()],
                            closes_at_unix: None,
                            posted_at_unix: None,
                            raw_json: String::new(),
                        });
                    }
                    in_item = false;
                }
                _ => current = None,
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(e.to_string()),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}
