//! Tovbase (trustgate) identity + reputation client.
//!
//! Wraps two v1 endpoints:
//!   * GET /v1/score/email/{handle}   → ScoreResponse (trust_score, tier, display_name)
//!   * GET /v1/identity/{handle}      → IdentityResponse (profiles[], profile_url)
//!
//! Auth header: `X-API-Key: tg_live_...`. Configured via
//! `TOVBASE_API_KEY` env. Absence is non-fatal — `enrich_email` returns
//! `None` so briefing UI degrades gracefully to plain sender email.
//!
//! Exposed as `GET /v1/tov/enrich?email=foo@bar.com` on the gateway;
//! the mobile client calls this endpoint from the Tier 2 detail view.

use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{Query, State},
    response::IntoResponse,
    Json,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};

const TOVBASE_BASE: &str = "https://tovbase.com";

// ── Upstream response shapes (subset — only fields we surface) ──────────────

#[derive(Debug, Clone, Deserialize)]
struct ScoreResponse {
    #[allow(dead_code)]
    handle: String,
    #[serde(default)]
    trust_score: i32,
    #[serde(default)]
    tier: String,
    #[serde(default)]
    confidence: f32,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    num_platforms: i32,
}

#[derive(Debug, Clone, Deserialize)]
struct PlatformProfile {
    handle: String,
    platform: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    account_age_days: i32,
    #[serde(default)]
    is_verified: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct IdentityResponse {
    #[serde(default)]
    canonical_id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    profile_url: Option<String>,
    #[serde(default)]
    profiles: Vec<PlatformProfile>,
}

// ── Our public shape (what the mobile client consumes) ─────────────────────

#[derive(Debug, Clone, Serialize, Default)]
pub struct SenderEnrichment {
    pub email: String,
    pub display_name: Option<String>,
    pub trust_score: i32,
    pub tier: String,
    pub confidence: f32,
    pub num_platforms: i32,
    pub profile_url: Option<String>,
    pub profiles: Vec<SenderProfile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SenderProfile {
    pub handle: String,
    pub platform: String,
    pub display_name: Option<String>,
    pub account_age_days: i32,
    pub is_verified: bool,
}

impl From<PlatformProfile> for SenderProfile {
    fn from(p: PlatformProfile) -> Self {
        Self {
            handle: p.handle,
            platform: p.platform,
            display_name: p.display_name,
            account_age_days: p.account_age_days,
            is_verified: p.is_verified,
        }
    }
}

// ── Client ─────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct TovbaseClient {
    http: Client,
    api_key: Option<String>,
    base: String,
}

impl TovbaseClient {
    pub fn from_env() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_else(|_| Client::new());
        let api_key = std::env::var("TOVBASE_API_KEY")
            .ok()
            .filter(|s| !s.is_empty());
        Self {
            http,
            api_key,
            base: TOVBASE_BASE.to_string(),
        }
    }

    pub fn configured(&self) -> bool {
        self.api_key.is_some()
    }

    /// Looks up a full identity bundle for an email. Returns `None` on
    /// any error (network, 404, missing key) so callers can fall back
    /// to a plain-email display without throwing.
    pub async fn enrich_email(&self, email: &str) -> Option<SenderEnrichment> {
        let key = self.api_key.as_ref()?;
        let handle = email.trim().to_ascii_lowercase();
        if handle.is_empty() {
            return None;
        }

        let score: ScoreResponse = self
            .http
            .get(format!(
                "{}/v1/score/email/{}",
                self.base,
                urlencode(&handle)
            ))
            .header("X-API-Key", key)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()?;

        let identity: Option<IdentityResponse> = async {
            let resp = self
                .http
                .get(format!("{}/v1/identity/{}", self.base, urlencode(&handle)))
                .header("X-API-Key", key)
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            resp.json::<IdentityResponse>().await.ok()
        }
        .await;

        let (profile_url, profiles, display_name) = match identity {
            Some(i) => (
                i.profile_url,
                i.profiles.into_iter().map(SenderProfile::from).collect(),
                i.display_name.or(score.display_name.clone()),
            ),
            None => (None, Vec::new(), score.display_name.clone()),
        };

        Some(SenderEnrichment {
            email: handle,
            display_name,
            trust_score: score.trust_score,
            tier: score.tier,
            confidence: score.confidence,
            num_platforms: score.num_platforms,
            profile_url,
            profiles,
        })
    }
}

fn urlencode(s: &str) -> String {
    // Minimal percent-encode for path segment — just `@` and non-ASCII.
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '~') {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

// ── HTTP handler ───────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct TovbaseState {
    pub client: Arc<TovbaseClient>,
}

impl TovbaseState {
    pub fn from_env() -> Self {
        Self {
            client: Arc::new(TovbaseClient::from_env()),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct EnrichQuery {
    pub email: String,
}

#[derive(Debug, Serialize)]
pub struct EnrichResponseBody {
    pub enrichment: Option<SenderEnrichment>,
    pub configured: bool,
}

pub async fn enrich_handler(
    State(state): State<TovbaseState>,
    Query(q): Query<EnrichQuery>,
) -> impl IntoResponse {
    let enrichment = state.client.enrich_email(&q.email).await;
    Json(EnrichResponseBody {
        enrichment,
        configured: state.client.configured(),
    })
}
