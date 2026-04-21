//! Core types for IMAP / SMTP auto-configuration.
//!
//! An [`AutoconfigResult`] is the output of resolving an email address to a
//! working IMAP + SMTP server pair. The structure mirrors the Mozilla
//! Thunderbird autoconfig schema (v1.1) so results from our provider DB,
//! Mozilla's ISPDB, and domain-hosted autoconfig files can all flow through
//! the same shape.

use serde::{Deserialize, Serialize};

/// Transport security for a server connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    /// Implicit TLS (port 993 IMAPS / 465 SMTPS). Preferred for modern webmail.
    Tls,
    /// Opportunistic STARTTLS on the plaintext port (143 / 587).
    StartTls,
    /// No encryption. Rejected by the resolver unless the user opts in.
    Plain,
}

impl Security {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::StartTls => "starttls",
            Self::Plain => "plain",
        }
    }
}

/// How the client should authenticate to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    /// SASL XOAUTH2 — preferred for Gmail, Outlook/Microsoft, Yahoo.
    /// The client must carry a valid OAuth2 bearer token.
    OAuth2,
    /// Plaintext password over the already-encrypted channel (AUTH PLAIN / LOGIN).
    /// Most common for iCloud (app-specific passwords), Fastmail, self-hosted.
    PasswordCleartext,
    /// Challenge-response over a cleartext channel — legacy, discouraged.
    PasswordEncrypted,
    /// Shared secret via SASL NTLM — corporate / on-prem Exchange only.
    Ntlm,
}

impl AuthMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OAuth2 => "oauth2",
            Self::PasswordCleartext => "password_cleartext",
            Self::PasswordEncrypted => "password_encrypted",
            Self::Ntlm => "ntlm",
        }
    }

    /// Whether this method requires an OAuth2 access token rather than a password.
    pub fn is_oauth(self) -> bool {
        matches!(self, Self::OAuth2)
    }
}

/// A resolved IMAP server endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImapServer {
    pub hostname: String,
    pub port: u16,
    pub security: Security,
    /// Authentication methods the server advertises, ranked by preference.
    /// Resolver always ranks OAuth2 first when the provider supports it.
    pub auth_methods: Vec<AuthMethod>,
    /// Template for the IMAP username. `%EMAILADDRESS%` → full address,
    /// `%EMAILLOCALPART%` → local part only. Most providers want the full
    /// address; some (older corporate Exchange) want the local part.
    pub username_template: String,
}

/// A resolved SMTP submission server endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmtpServer {
    pub hostname: String,
    pub port: u16,
    pub security: Security,
    pub auth_methods: Vec<AuthMethod>,
    pub username_template: String,
}

/// How the config was resolved. Surfaced to the client so it can display
/// "auto-detected from Mozilla directory" vs "DNS lookup" etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionSource {
    /// Matched a hardcoded well-known provider (Gmail, Outlook365, iCloud…).
    Provider,
    /// Looked up via Mozilla's public ISPDB at autoconfig.thunderbird.net.
    Ispdb,
    /// Fetched from the domain's own `autoconfig.<domain>/mail/config-v1.1.xml`.
    DomainAutoconfig,
    /// Resolved via DNS SRV records (_imaps._tcp / _submissions._tcp).
    DnsSrv,
    /// Heuristic guess (imap.<domain>, mail.<domain>). Must be verified before use.
    Heuristic,
}

/// The complete auto-configuration result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoconfigResult {
    /// Email domain after normalisation (lowercased, IDNA-normalised).
    pub domain: String,
    /// Friendly provider name — e.g. "Google Mail", "Microsoft Outlook".
    pub provider_name: Option<String>,
    pub imap: ImapServer,
    pub smtp: SmtpServer,
    pub source: ResolutionSource,
    /// When true, the caller SHOULD verify the endpoints with a real login
    /// probe before persisting. Always true for [`ResolutionSource::Heuristic`].
    pub requires_verification: bool,
    /// OAuth2 redirect / authorization endpoints when the provider is OAuth2-first.
    /// None means the client should prompt for a password.
    pub oauth: Option<OAuthHints>,
}

/// OAuth2 endpoint metadata for providers that advertise XOAUTH2.
///
/// The resolver only emits this when the provider is well-known (Gmail,
/// Microsoft, Yahoo). Arbitrary domains can advertise OAuth2 via ISPDB but
/// the endpoints must be configured by us — we don't follow untrusted
/// oauth authority URLs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthHints {
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    /// Space-separated OAuth2 scopes needed for IMAP + SMTP access.
    pub scopes: String,
    /// Issuer ("google", "microsoft", "yahoo") — used by the client to pick
    /// the correct client_id / client_secret from its keystore.
    pub issuer: String,
}

impl AutoconfigResult {
    /// The primary authentication method the client should try first.
    pub fn primary_auth(&self) -> AuthMethod {
        self.imap
            .auth_methods
            .first()
            .copied()
            .unwrap_or(AuthMethod::PasswordCleartext)
    }
}
