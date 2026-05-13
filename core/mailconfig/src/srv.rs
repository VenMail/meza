//! DNS SRV record resolution for mail servers (RFC 6186).
//!
//! The SRV-records path is the most reliable way to detect correctly
//! configured custom domains that don't publish ISPDB entries:
//!
//! ```text
//! _imaps._tcp.<domain>       → IMAP over implicit TLS (port 993)
//! _imap._tcp.<domain>        → IMAP with STARTTLS (port 143)
//! _submissions._tcp.<domain> → SMTP over implicit TLS (port 465)
//! _submission._tcp.<domain>  → SMTP submission with STARTTLS (port 587)
//! ```
//!
//! We always prefer TLS-first records and fall back to STARTTLS only if
//! the implicit-TLS lookup returns no results. Plain IMAP is never accepted.

use std::time::Duration;

use hickory_resolver::config::{ResolverConfig, ResolverOpts};
use hickory_resolver::TokioAsyncResolver;
use thiserror::Error;

use crate::types::{
    AuthMethod, AutoconfigResult, ImapServer, ResolutionSource, Security, SmtpServer,
};

#[derive(Debug, Error)]
pub enum SrvError {
    #[error("no mail SRV records found")]
    NotFound,
    #[error("dns resolver error: {0}")]
    Resolver(String),
}

const DEFAULT_SRV_TIMEOUT: Duration = Duration::from_secs(3);

/// Try to resolve IMAP + SMTP endpoints via DNS SRV.
/// Returns `NotFound` if the domain publishes no usable SRV records.
pub async fn lookup(domain: &str) -> Result<AutoconfigResult, SrvError> {
    let resolver = make_resolver()?;

    // Prefer implicit TLS (_imaps); fall back to STARTTLS (_imap).
    let (imap_host, imap_port, imap_security) =
        match srv_first(&resolver, "_imaps._tcp", domain).await {
            Ok((h, p)) => (h, p, Security::Tls),
            Err(_) => {
                let (h, p) = srv_first(&resolver, "_imap._tcp", domain).await?;
                (h, p, Security::StartTls)
            }
        };

    let (smtp_host, smtp_port, smtp_security) =
        match srv_first(&resolver, "_submissions._tcp", domain).await {
            Ok((h, p)) => (h, p, Security::Tls),
            Err(_) => {
                // RFC 6186 says _submission (no final s) is STARTTLS.
                match srv_first(&resolver, "_submission._tcp", domain).await {
                    Ok((h, p)) => (h, p, Security::StartTls),
                    Err(_) => (format!("smtp.{domain}"), 587, Security::StartTls),
                }
            }
        };

    let imap = ImapServer {
        hostname: imap_host,
        port: imap_port,
        security: imap_security,
        auth_methods: vec![AuthMethod::PasswordCleartext],
        username_template: "%EMAILADDRESS%".to_string(),
    };
    let smtp = SmtpServer {
        hostname: smtp_host,
        port: smtp_port,
        security: smtp_security,
        auth_methods: vec![AuthMethod::PasswordCleartext],
        username_template: "%EMAILADDRESS%".to_string(),
    };

    Ok(AutoconfigResult {
        domain: domain.to_string(),
        provider_name: None,
        imap,
        smtp,
        source: ResolutionSource::DnsSrv,
        // SRV doesn't tell us which auth methods the server supports, so
        // the client MUST verify before persisting.
        requires_verification: true,
        oauth: None,
    })
}

/// Build the async resolver using the system's configured DNS.
/// Falls back to Cloudflare (1.1.1.1) if the system config can't be read
/// (common in sandboxed CI environments).
fn make_resolver() -> Result<TokioAsyncResolver, SrvError> {
    let (config, mut opts) = hickory_resolver::system_conf::read_system_conf()
        .unwrap_or_else(|_| (ResolverConfig::cloudflare(), ResolverOpts::default()));
    opts.timeout = DEFAULT_SRV_TIMEOUT;
    opts.attempts = 2;
    Ok(TokioAsyncResolver::tokio(config, opts))
}

/// Query SRV records for `prefix.domain` and return the highest-priority hit.
///
/// SRV record ordering per RFC 2782: lower priority wins; within the same
/// priority, higher weight wins. We pick the first record after sorting.
async fn srv_first(
    resolver: &TokioAsyncResolver,
    prefix: &str,
    domain: &str,
) -> Result<(String, u16), SrvError> {
    let name = format!("{prefix}.{domain}");
    let lookup = resolver
        .srv_lookup(&name)
        .await
        .map_err(|e| SrvError::Resolver(e.to_string()))?;

    let mut records: Vec<_> = lookup.iter().collect();
    // Lower priority first; ties broken by higher weight.
    records.sort_by(|a, b| {
        a.priority()
            .cmp(&b.priority())
            .then(b.weight().cmp(&a.weight()))
    });

    let chosen = records.first().ok_or(SrvError::NotFound)?;
    let target = chosen.target().to_utf8();
    let target = target.trim_end_matches('.');
    if target.is_empty() {
        return Err(SrvError::NotFound);
    }
    Ok((target.to_string(), chosen.port()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // SRV lookups hit the network, so the unit tests here just exercise the
    // resolver-construction path. A real-domain smoke test lives in
    // `tests/srv_live.rs` (opt-in via `MEZAAM_LIVE_DNS_TESTS=1`).

    #[test]
    fn resolver_builds() {
        assert!(make_resolver().is_ok());
    }
}
