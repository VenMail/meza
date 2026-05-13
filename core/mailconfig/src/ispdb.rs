//! Mozilla ISPDB + domain-hosted autoconfig resolver.
//!
//! Two lookup paths, tried in order:
//!
//! 1. **Domain autoconfig** — fetch
//!    `https://autoconfig.<domain>/mail/config-v1.1.xml` and, if that 404s,
//!    `https://<domain>/.well-known/autoconfig/mail/config-v1.1.xml`.
//!    This is what RFC 6186 / the Thunderbird autoconfig spec recommends the
//!    domain operator to host themselves.
//!
//! 2. **Mozilla ISPDB** — fetch
//!    `https://autoconfig.thunderbird.net/v1.1/<domain>`.
//!    Community-maintained central directory; covers thousands of
//!    long-tail providers.
//!
//! Both paths return the same Thunderbird autoconfig XML schema.
//!
//! ## Parsing strategy
//!
//! The schema is small and well-known. Rather than pull in a full XML parser
//! we use targeted regex extraction. This is safe because the content is:
//!
//! - Always fetched over HTTPS from a known endpoint,
//! - Structurally flat (`<hostname>...</hostname>` etc. with no attributes
//!   on leaf nodes),
//! - Already sanitised by the upstream provider (Mozilla hosts the canonical
//!   registry).

use std::time::Duration;

use regex::Regex;
use thiserror::Error;

use crate::types::{
    AuthMethod, AutoconfigResult, ImapServer, ResolutionSource, Security, SmtpServer,
};

#[derive(Debug, Error)]
pub enum IspdbError {
    #[error("network error: {0}")]
    Network(String),
    #[error("provider not listed")]
    NotFound,
    #[error("unparseable autoconfig XML")]
    Parse,
    #[error("incomplete autoconfig (missing IMAP or SMTP section)")]
    Incomplete,
}

/// Timeout for each HTTP GET. Keep short so autoconfig doesn't stall onboarding.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);

/// Entry point: resolve by trying domain-hosted autoconfig, then ISPDB.
pub async fn lookup(
    client: &reqwest::Client,
    domain: &str,
) -> Result<AutoconfigResult, IspdbError> {
    // 1. Domain's own autoconfig host.
    match fetch_domain_autoconfig(client, domain).await {
        Ok(xml) => {
            let (imap, smtp) = parse(&xml)?;
            return Ok(to_result(
                domain,
                imap,
                smtp,
                ResolutionSource::DomainAutoconfig,
            ));
        }
        Err(IspdbError::NotFound) => { /* fall through */ }
        Err(e) => tracing::debug!(%domain, error=?e, "domain autoconfig failed; falling back"),
    }

    // 2. Well-known path on the domain itself.
    match fetch_well_known(client, domain).await {
        Ok(xml) => {
            let (imap, smtp) = parse(&xml)?;
            return Ok(to_result(
                domain,
                imap,
                smtp,
                ResolutionSource::DomainAutoconfig,
            ));
        }
        Err(IspdbError::NotFound) => { /* fall through */ }
        Err(e) => tracing::debug!(%domain, error=?e, ".well-known autoconfig failed"),
    }

    // 3. Mozilla ISPDB.
    let xml = fetch_ispdb(client, domain).await?;
    let (imap, smtp) = parse(&xml)?;
    Ok(to_result(domain, imap, smtp, ResolutionSource::Ispdb))
}

async fn fetch_domain_autoconfig(
    client: &reqwest::Client,
    domain: &str,
) -> Result<String, IspdbError> {
    let url = format!("https://autoconfig.{domain}/mail/config-v1.1.xml");
    fetch_xml(client, &url).await
}

async fn fetch_well_known(client: &reqwest::Client, domain: &str) -> Result<String, IspdbError> {
    let url = format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml");
    fetch_xml(client, &url).await
}

async fn fetch_ispdb(client: &reqwest::Client, domain: &str) -> Result<String, IspdbError> {
    let url = format!("https://autoconfig.thunderbird.net/v1.1/{domain}");
    fetch_xml(client, &url).await
}

async fn fetch_xml(client: &reqwest::Client, url: &str) -> Result<String, IspdbError> {
    let resp = client
        .get(url)
        .timeout(LOOKUP_TIMEOUT)
        .send()
        .await
        .map_err(|e| IspdbError::Network(e.to_string()))?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(IspdbError::NotFound);
    }
    if !resp.status().is_success() {
        return Err(IspdbError::Network(format!("http {}", resp.status())));
    }

    resp.text()
        .await
        .map_err(|e| IspdbError::Network(e.to_string()))
}

fn to_result(
    domain: &str,
    imap: ImapServer,
    smtp: SmtpServer,
    source: ResolutionSource,
) -> AutoconfigResult {
    AutoconfigResult {
        domain: domain.to_string(),
        provider_name: None,
        imap,
        smtp,
        source,
        // ISPDB / domain autoconfig are authoritative — no extra probe needed.
        requires_verification: false,
        oauth: None,
    }
}

/// Parse Thunderbird autoconfig XML. Returns (imap, smtp) or error.
pub fn parse(xml: &str) -> Result<(ImapServer, SmtpServer), IspdbError> {
    let imap_block = extract_server_block(xml, "imap").ok_or(IspdbError::Incomplete)?;
    let smtp_block = extract_server_block(xml, "smtp").ok_or(IspdbError::Incomplete)?;

    let imap = parse_imap(&imap_block)?;
    let smtp = parse_smtp(&smtp_block)?;
    Ok((imap, smtp))
}

/// Pull out `<incomingServer type="imap">...</incomingServer>` or the SMTP
/// analogue as a raw block of XML we can further regex.
fn extract_server_block(xml: &str, kind: &str) -> Option<String> {
    // `incomingServer` for imap/pop, `outgoingServer` for smtp.
    let tag = if kind == "smtp" {
        "outgoingServer"
    } else {
        "incomingServer"
    };
    let pattern = format!(
        r#"<{tag}\s+type=["']{kind}["']\s*>([\s\S]*?)</{tag}>"#,
        tag = tag,
        kind = kind
    );
    let re = Regex::new(&pattern).ok()?;
    let caps = re.captures(xml)?;
    caps.get(1).map(|m| m.as_str().to_string())
}

fn parse_imap(block: &str) -> Result<ImapServer, IspdbError> {
    let hostname = extract_tag(block, "hostname").ok_or(IspdbError::Incomplete)?;
    let port: u16 = extract_tag(block, "port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(993);
    let security = extract_tag(block, "socketType")
        .map(parse_security)
        .unwrap_or(Security::Tls);
    let auth_methods = extract_auth_methods(block);
    let username_template =
        extract_tag(block, "username").unwrap_or_else(|| "%EMAILADDRESS%".to_string());

    Ok(ImapServer {
        hostname,
        port,
        security,
        auth_methods,
        username_template,
    })
}

fn parse_smtp(block: &str) -> Result<SmtpServer, IspdbError> {
    let hostname = extract_tag(block, "hostname").ok_or(IspdbError::Incomplete)?;
    let port: u16 = extract_tag(block, "port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(587);
    let security = extract_tag(block, "socketType")
        .map(parse_security)
        .unwrap_or(Security::StartTls);
    let auth_methods = extract_auth_methods(block);
    let username_template =
        extract_tag(block, "username").unwrap_or_else(|| "%EMAILADDRESS%".to_string());

    Ok(SmtpServer {
        hostname,
        port,
        security,
        auth_methods,
        username_template,
    })
}

fn extract_tag(block: &str, tag: &str) -> Option<String> {
    let pattern = format!(r"<{tag}>\s*([^<]+?)\s*</{tag}>", tag = tag);
    let re = Regex::new(&pattern).ok()?;
    re.captures(block)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
}

fn extract_auth_methods(block: &str) -> Vec<AuthMethod> {
    let re = Regex::new(r"<authentication>\s*([^<]+?)\s*</authentication>").expect("static regex");
    let mut methods: Vec<AuthMethod> = re
        .captures_iter(block)
        .filter_map(|c| c.get(1).map(|m| parse_auth(m.as_str().trim())))
        .collect();

    // Always prefer OAuth2 first when the provider lists it.
    methods.sort_by_key(|m| match m {
        AuthMethod::OAuth2 => 0,
        AuthMethod::PasswordCleartext => 1,
        AuthMethod::PasswordEncrypted => 2,
        AuthMethod::Ntlm => 3,
    });
    methods.dedup();
    if methods.is_empty() {
        methods.push(AuthMethod::PasswordCleartext);
    }
    methods
}

fn parse_auth(raw: &str) -> AuthMethod {
    match raw.to_ascii_lowercase().as_str() {
        "oauth2" => AuthMethod::OAuth2,
        "password-cleartext" | "plain" | "password" => AuthMethod::PasswordCleartext,
        "password-encrypted" | "secure" | "cram-md5" => AuthMethod::PasswordEncrypted,
        "ntlm" | "gssapi" => AuthMethod::Ntlm,
        _ => AuthMethod::PasswordCleartext,
    }
}

fn parse_security(raw: String) -> Security {
    match raw.to_ascii_uppercase().as_str() {
        "SSL" | "TLS" => Security::Tls,
        "STARTTLS" => Security::StartTls,
        "PLAIN" | "NONE" => Security::Plain,
        _ => Security::Tls,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GMAIL_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<clientConfig version="1.1">
  <emailProvider id="googlemail.com">
    <domain>gmail.com</domain>
    <displayName>Google Mail</displayName>
    <incomingServer type="imap">
      <hostname>imap.gmail.com</hostname>
      <port>993</port>
      <socketType>SSL</socketType>
      <authentication>OAuth2</authentication>
      <authentication>password-cleartext</authentication>
      <username>%EMAILADDRESS%</username>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.gmail.com</hostname>
      <port>465</port>
      <socketType>SSL</socketType>
      <authentication>OAuth2</authentication>
      <authentication>password-cleartext</authentication>
      <username>%EMAILADDRESS%</username>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;

    #[test]
    fn parses_gmail_ispdb_fixture() {
        let (imap, smtp) = parse(GMAIL_XML).expect("should parse");
        assert_eq!(imap.hostname, "imap.gmail.com");
        assert_eq!(imap.port, 993);
        assert_eq!(imap.security, Security::Tls);
        assert_eq!(imap.auth_methods[0], AuthMethod::OAuth2);
        assert_eq!(smtp.hostname, "smtp.gmail.com");
        assert_eq!(smtp.port, 465);
    }

    #[test]
    fn auth_methods_prefer_oauth() {
        let (imap, _) = parse(GMAIL_XML).unwrap();
        assert_eq!(imap.auth_methods[0], AuthMethod::OAuth2);
    }

    #[test]
    fn incomplete_xml_errors() {
        let xml = r#"<clientConfig><emailProvider><incomingServer type="imap">
            <hostname>imap.foo</hostname></incomingServer></emailProvider></clientConfig>"#;
        let err = parse(xml).unwrap_err();
        assert!(matches!(err, IspdbError::Incomplete));
    }

    #[test]
    fn parses_starttls_fastmail_style() {
        let xml = r#"<clientConfig><emailProvider>
            <incomingServer type="imap">
                <hostname>imap.fastmail.com</hostname>
                <port>993</port>
                <socketType>SSL</socketType>
                <authentication>password-cleartext</authentication>
                <username>%EMAILADDRESS%</username>
            </incomingServer>
            <outgoingServer type="smtp">
                <hostname>smtp.fastmail.com</hostname>
                <port>587</port>
                <socketType>STARTTLS</socketType>
                <authentication>password-cleartext</authentication>
                <username>%EMAILADDRESS%</username>
            </outgoingServer>
        </emailProvider></clientConfig>"#;
        let (imap, smtp) = parse(xml).unwrap();
        assert_eq!(imap.security, Security::Tls);
        assert_eq!(smtp.security, Security::StartTls);
    }
}
