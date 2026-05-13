//! Opportunity discovery — adapters + discover runner.
//!
//! Each adapter pulls fresh listings from one public source (Greenhouse
//! public boards, Lever, RemoteOK, Devpost, Kaggle, GrantsGov,
//! OpportunityDesk) and yields a stream of [`OpportunityUpsert`]
//! records. The runner drives every adapter in parallel, writes results
//! to the shared [`OpportunityCatalog`], and de-dupes by
//! `(source, external_id)`.
//!
//! Adapters must be polite:
//!   * Use a descriptive User-Agent (`Mezaam/opportunities (+https://brainpad.me)`).
//!   * Respect the slowest source rate (1 req / min on
//!     opportunitydesk.org — scrape only, no API).
//!   * Never fall through to LinkedIn / Indeed; TOS + block walls make
//!     those unreliable.

use std::sync::Arc;

use async_trait::async_trait;
use futures::future::join_all;
use mezaam_store::{OpportunityCatalog, OpportunityUpsert};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod adapters;

pub const USER_AGENT: &str =
    "Mezaam/opportunities (+https://brainpad.me; contact: c.opata@cloudspacetechs.com)";

#[derive(Debug, Error)]
pub enum DiscoverError {
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("parse: {0}")]
    Parse(String),
    #[error("store: {0}")]
    Store(#[from] mezaam_store::StoreError),
}

pub type DiscoverResult<T> = Result<T, DiscoverError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoverReport {
    pub source: String,
    pub fetched: usize,
    pub written: usize,
    pub error: Option<String>,
}

/// Pull + normalise listings from one source. Adapters MUST be
/// idempotent: repeated runs upsert, never duplicate.
#[async_trait]
pub trait OpportunitySource: Send + Sync {
    fn name(&self) -> &'static str;
    async fn fetch(&self, http: &reqwest::Client) -> DiscoverResult<Vec<OpportunityUpsert>>;
}

/// Orchestrator: fans out across all registered sources, upserts into
/// the catalog, returns a per-source report for telemetry / the skill
/// result payload.
pub struct DiscoverRunner {
    sources: Vec<Arc<dyn OpportunitySource>>,
    catalog: Arc<dyn OpportunityCatalog>,
    http: reqwest::Client,
}

impl DiscoverRunner {
    pub fn new(catalog: Arc<dyn OpportunityCatalog>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            sources: Vec::new(),
            catalog,
            http,
        }
    }

    pub fn with_source(mut self, source: Arc<dyn OpportunitySource>) -> Self {
        self.sources.push(source);
        self
    }

    pub fn with_defaults(self) -> Self {
        self.with_source(Arc::new(adapters::remoteok::RemoteOkSource))
            .with_source(Arc::new(adapters::devpost::DevpostSource))
            .with_source(Arc::new(adapters::grantsgov::GrantsGovSource))
            .with_source(Arc::new(adapters::greenhouse::GreenhouseSource::default()))
            .with_source(Arc::new(adapters::lever::LeverSource::default()))
            .with_source(Arc::new(adapters::kaggle::KaggleSource))
            .with_source(Arc::new(adapters::opportunitydesk::OpportunityDeskSource))
    }

    pub async fn run(&self) -> Vec<DiscoverReport> {
        let futs = self.sources.iter().map(|s| {
            let source = s.clone();
            let catalog = self.catalog.clone();
            let http = self.http.clone();
            async move {
                let name = source.name().to_owned();
                match source.fetch(&http).await {
                    Ok(records) => {
                        let fetched = records.len();
                        let mut written = 0usize;
                        for rec in records {
                            match catalog.upsert(rec).await {
                                Ok(_) => written += 1,
                                Err(e) => {
                                    tracing::warn!(
                                        source = %name,
                                        "opportunity upsert failed: {e}"
                                    );
                                }
                            }
                        }
                        DiscoverReport {
                            source: name,
                            fetched,
                            written,
                            error: None,
                        }
                    }
                    Err(e) => DiscoverReport {
                        source: name,
                        fetched: 0,
                        written: 0,
                        error: Some(e.to_string()),
                    },
                }
            }
        });
        join_all(futs).await
    }
}
