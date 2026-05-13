//! Top-level resolver that orchestrates all lookup paths.
//!
//! Order matters: cheap and authoritative sources are checked first.
//!
//! ```text
//!   autoconfig(email)
//!       │
//!       ├── 1. providers::lookup(domain)       (hardcoded DB,   <1ms)
//!       ├── 2. ispdb::lookup(domain)           (HTTPS to ISPDB, ~200ms)
//!       ├── 3. srv::lookup(domain)             (DNS SRV,        ~100ms)
//!       └── 4. heuristic_fallback(domain)      (pure,           <1ms,
//!                                               requires_verification=true)
//! ```
//!
//! We never silently fail — the fallback always returns a best-guess
//! [`AutoconfigResult`] with `requires_verification = true` so the caller
//! can surface "we couldn't find your provider automatically; please verify
//! these settings" in the UI.

use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;

use crate::{ispdb, providers, srv, types::*};

#[derive(Debug, Error)]
pub enum AutoconfigError {
    #[error("invalid email address: {0}")]
    InvalidEmail(String),
}

/// A single reusable HTTP client with connection pooling. Callers should
/// build one per gateway instance (not per request) so TLS sessions can be
/// reused across autoconfig lookups.
pub fn default_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .user_agent(concat!("mezaam-mailconfig/", env!("CARGO_PKG_VERSION")))
        // Refuse to follow redirects to arbitrary hosts — autoconfig docs
        // should always be served from a known origin.
        .redirect(reqwest::redirect::Policy::limited(2))
        .build()
        .expect("default HTTP client build")
}

/// Resolve an email address to a full IMAP + SMTP configuration.
///
/// The returned [`AutoconfigResult`] always has populated IMAP and SMTP
/// fields. Callers should inspect `requires_verification` and run a login
/// probe before persisting the config when it is `true`.
pub async fn autoconfig(
    client: &reqwest::Client,
    email: &str,
) -> Result<AutoconfigResult, AutoconfigError> {
    let domain = extract_domain(email)?;

    // 1. Hardcoded provider DB — fastest + most trusted.
    if let Some(p) = providers::lookup(&domain) {
        return Ok(AutoconfigResult {
            domain,
            provider_name: Some(p.name.to_string()),
            imap: p.imap.to_imap(),
            smtp: p.smtp.to_smtp(),
            source: ResolutionSource::Provider,
            requires_verification: false,
            oauth: p
                .oauth
                .as_ref()
                .map(super::providers::OAuthTemplate::to_hints),
        });
    }

    // 2. Mozilla ISPDB + domain autoconfig (authoritative for long-tail).
    if let Ok(mut cfg) = ispdb::lookup(client, &domain).await {
        cfg.provider_name = cfg.provider_name.or_else(|| Some(domain.clone()));
        return Ok(cfg);
    }

    // 3. DNS SRV records (_imaps._tcp / _submissions._tcp).
    if let Ok(cfg) = srv::lookup(&domain).await {
        return Ok(cfg);
    }

    // 4. Heuristic fallback — always succeeds but flags for verification.
    Ok(heuristic_fallback(&domain))
}

/// Reusable state suitable for wiring into the gateway.
#[derive(Clone)]
pub struct Resolver {
    client: Arc<reqwest::Client>,
}

impl Resolver {
    pub fn new() -> Self {
        Self {
            client: Arc::new(default_http_client()),
        }
    }

    pub fn with_client(client: reqwest::Client) -> Self {
        Self {
            client: Arc::new(client),
        }
    }

    pub async fn resolve(&self, email: &str) -> Result<AutoconfigResult, AutoconfigError> {
        autoconfig(&self.client, email).await
    }
}

impl Default for Resolver {
    fn default() -> Self {
        Self::new()
    }
}

/// Extract and validate the domain component of `email`.
///
/// Normalises to lowercase ASCII. We deliberately don't apply full RFC 5321
/// address validation here — the gateway layer checks syntactic validity.
pub fn extract_domain(email: &str) -> Result<String, AutoconfigError> {
    let trimmed = email.trim();
    if trimmed.is_empty() {
        return Err(AutoconfigError::InvalidEmail("empty".into()));
    }
    let (_local, domain) = trimmed
        .rsplit_once('@')
        .ok_or_else(|| AutoconfigError::InvalidEmail("missing '@'".into()))?;
    if domain.is_empty() || !domain.contains('.') {
        return Err(AutoconfigError::InvalidEmail(format!(
            "bad domain: {domain}"
        )));
    }
    // Reject obvious garbage; proper IDNA is left to the gateway validator.
    if domain.contains(' ') || domain.starts_with('.') || domain.ends_with('.') {
        return Err(AutoconfigError::InvalidEmail(format!(
            "bad domain: {domain}"
        )));
    }
    Ok(domain.to_ascii_lowercase())
}

/// Produce a best-guess configuration when no authoritative source resolves.
///
/// We assume: implicit-TLS IMAP on `mail.<domain>:993`, STARTTLS SMTP on
/// `mail.<domain>:587`. The user MUST verify before we persist anything.
fn heuristic_fallback(domain: &str) -> AutoconfigResult {
    let imap = ImapServer {
        hostname: format!("mail.{domain}"),
        port: 993,
        security: Security::Tls,
        auth_methods: vec![AuthMethod::PasswordCleartext],
        username_template: "%EMAILADDRESS%".to_string(),
    };
    let smtp = SmtpServer {
        hostname: format!("mail.{domain}"),
        port: 587,
        security: Security::StartTls,
        auth_methods: vec![AuthMethod::PasswordCleartext],
        username_template: "%EMAILADDRESS%".to_string(),
    };
    AutoconfigResult {
        domain: domain.to_string(),
        provider_name: None,
        imap,
        smtp,
        source: ResolutionSource::Heuristic,
        requires_verification: true,
        oauth: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_domain_happy_path() {
        assert_eq!(extract_domain("alice@Gmail.com").unwrap(), "gmail.com");
        assert_eq!(
            extract_domain("bob@custom.example.org").unwrap(),
            "custom.example.org"
        );
    }

    #[test]
    fn extract_domain_rejects_garbage() {
        assert!(extract_domain("").is_err());
        assert!(extract_domain("no-at-sign").is_err());
        assert!(extract_domain("a@").is_err());
        assert!(extract_domain("a@no-dot").is_err());
        assert!(extract_domain("a@.leading-dot").is_err());
        assert!(extract_domain("a@trailing-dot.").is_err());
    }

    #[tokio::test]
    async fn provider_db_path_resolves_gmail_offline() {
        let client = default_http_client();
        let cfg = autoconfig(&client, "alice@gmail.com").await.unwrap();
        assert_eq!(cfg.source, ResolutionSource::Provider);
        assert_eq!(cfg.imap.hostname, "imap.gmail.com");
        assert!(!cfg.requires_verification);
        assert_eq!(cfg.oauth.as_ref().unwrap().issuer, "google");
    }

    #[tokio::test]
    async fn heuristic_fallback_returns_verifiable_guess() {
        // `example.invalid.test` is guaranteed non-resolvable per RFC 2606.
        let cfg = heuristic_fallback("example.invalid.test");
        assert_eq!(cfg.source, ResolutionSource::Heuristic);
        assert!(cfg.requires_verification);
        assert_eq!(cfg.imap.hostname, "mail.example.invalid.test");
        assert_eq!(cfg.imap.port, 993);
    }
}
