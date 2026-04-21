//! Public persona researcher.
//!
//! Given a display name (already partially redacted — the server never holds
//! full real names), query the Wikipedia REST API to determine whether the
//! user has a notable public presence.
//!
//! **Privacy invariant:** this lookup runs only when the user explicitly opts
//! in (separate consent grant, not part of the default ingest flow). The
//! name sent to Wikipedia is the user's chosen public display name, not their
//! legal name.
//!
//! **Failure mode:** closed. If the Wikipedia API is unreachable or returns
//! an unexpected shape, the persona tier defaults to `Private` — we never
//! assume a user is a public figure.

use async_trait::async_trait;

use crate::types::{PersonaProfile, PersonaTier};
use mezaam_proto::UserId;

#[derive(Debug, thiserror::Error)]
pub enum PersonaError {
    #[error("wikipedia api error: {0}")]
    Api(String),
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
}

/// Trait so tests can inject a fake Wikipedia client.
#[async_trait]
pub trait WikipediaClient: Send + Sync {
    /// Returns `Some((title, summary_snippet))` if a page is found, else `None`.
    async fn lookup(&self, name: &str) -> Result<Option<(String, String)>, PersonaError>;
}

/// Production client that calls the Wikipedia REST API.
pub struct WikipediaRestClient {
    client: reqwest::Client,
}

impl WikipediaRestClient {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .user_agent("mezaam-growth/0.1 (https://mezaam.app; non-commercial research)")
                .build()
                .expect("reqwest client"),
        }
    }
}

impl Default for WikipediaRestClient {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl WikipediaClient for WikipediaRestClient {
    async fn lookup(&self, name: &str) -> Result<Option<(String, String)>, PersonaError> {
        // Wikipedia REST summary endpoint — returns JSON with `title` and `extract`.
        let url = format!(
            "https://en.wikipedia.org/api/rest_v1/page/summary/{}",
            urlencoding(name)
        );
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(PersonaError::Http)?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(PersonaError::Api(format!("HTTP {}", resp.status())));
        }

        let body: serde_json::Value = resp.json().await.map_err(PersonaError::Http)?;
        let title = body["title"].as_str().unwrap_or("").to_string();
        let extract = body["extract"].as_str().unwrap_or("").to_string();

        if title.is_empty() {
            return Ok(None);
        }

        // Truncate the extract to 300 chars max.
        let snippet = extract.chars().take(300).collect::<String>();
        Ok(Some((title, snippet)))
    }
}

/// Classify a user's public persona given their display name.
///
/// `display_name` is the user's chosen public handle — never a legal name.
pub async fn classify(
    user_id: UserId,
    display_name: &str,
    wikipedia: &dyn WikipediaClient,
    now_unix: i64,
) -> PersonaProfile {
    match wikipedia.lookup(display_name).await {
        Ok(Some((title, snippet))) => PersonaProfile {
            user_id,
            tier: PersonaTier::PublicFigure,
            wikipedia_title: Some(title),
            public_bio_snippet: Some(snippet),
            refreshed_at_unix: now_unix,
        },
        Ok(None) => PersonaProfile {
            user_id,
            tier: PersonaTier::Private,
            wikipedia_title: None,
            public_bio_snippet: None,
            refreshed_at_unix: now_unix,
        },
        Err(e) => {
            // Fail closed: log and return Private.
            tracing::warn!("persona lookup failed for user {user_id}: {e}");
            PersonaProfile {
                user_id,
                tier: PersonaTier::Private,
                wikipedia_title: None,
                public_bio_snippet: None,
                refreshed_at_unix: now_unix,
            }
        }
    }
}

/// Upgrade a `Private` persona to `EmergingPublic` when social signals
/// indicate active public presence (e.g. active Substack + LinkedIn).
///
/// Called after [`classify`] so social data can upgrade a persona tier
/// without re-querying Wikipedia.
pub fn upgrade_with_social_signals(
    profile: &mut PersonaProfile,
    active_platform_count: usize,
) {
    if profile.tier == PersonaTier::Private && active_platform_count >= 2 {
        profile.tier = PersonaTier::EmergingPublic;
    }
}

fn urlencoding(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ' ' => '_',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeWikipedia(Option<(&'static str, &'static str)>);

    #[async_trait]
    impl WikipediaClient for FakeWikipedia {
        async fn lookup(&self, _name: &str) -> Result<Option<(String, String)>, PersonaError> {
            Ok(self.0.map(|(t, s)| (t.to_string(), s.to_string())))
        }
    }

    #[tokio::test]
    async fn public_figure_detected() {
        let wiki = FakeWikipedia(Some(("Elon Musk", "American businessman...")));
        let profile = classify(UserId::new(), "Elon Musk", &wiki, 0).await;
        assert_eq!(profile.tier, PersonaTier::PublicFigure);
        assert_eq!(profile.wikipedia_title.as_deref(), Some("Elon Musk"));
    }

    #[tokio::test]
    async fn private_user_stays_private_with_one_platform() {
        let wiki = FakeWikipedia(None);
        let mut profile = classify(UserId::new(), "Jane Dev", &wiki, 0).await;
        assert_eq!(profile.tier, PersonaTier::Private);
        upgrade_with_social_signals(&mut profile, 1);
        assert_eq!(profile.tier, PersonaTier::Private);
    }

    #[tokio::test]
    async fn private_user_upgraded_to_emerging_with_two_platforms() {
        let wiki = FakeWikipedia(None);
        let mut profile = classify(UserId::new(), "Jane Dev", &wiki, 0).await;
        upgrade_with_social_signals(&mut profile, 2);
        assert_eq!(profile.tier, PersonaTier::EmergingPublic);
    }
}
