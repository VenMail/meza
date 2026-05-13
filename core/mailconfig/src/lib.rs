//! `mezaam-mailconfig` — smart IMAP + SMTP auto-detection for any email address.
//!
//! Given an email like `alice@example.com`, this crate resolves a complete
//! IMAP + SMTP configuration using a layered lookup:
//!
//! 1. **Hardcoded provider DB** — `gmail.com`, `outlook.com`, `icloud.com`,
//!    `fastmail.com`, `yahoo.com`, `zoho.com`, `yandex.com`, `gmx.com`,
//!    `aol.com`, `proton.me`. Resolves offline in <1ms.
//!
//! 2. **Domain-hosted autoconfig** (`autoconfig.<domain>` /
//!    `<domain>/.well-known/autoconfig/…`). The RFC-6186-ish path for
//!    domains that publish their own settings.
//!
//! 3. **Mozilla ISPDB** — the community-maintained directory at
//!    `autoconfig.thunderbird.net`. Covers thousands of long-tail webmail
//!    and hosting providers.
//!
//! 4. **DNS SRV records** — `_imaps._tcp.<domain>`, `_submissions._tcp.<domain>`.
//!    Handles correctly configured custom domains (including G Suite /
//!    Workspace tenants when the admin publishes SRV).
//!
//! 5. **Heuristic fallback** — `mail.<domain>:993 TLS` + `mail.<domain>:587
//!    STARTTLS`, flagged `requires_verification=true` so the UI prompts
//!    for confirmation before persisting.
//!
//! ## Usage
//!
//! ```no_run
//! use mezaam_mailconfig::Resolver;
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! let resolver = Resolver::new();
//! let cfg = resolver.resolve("alice@fastmail.com").await?;
//! println!("IMAP: {}:{}", cfg.imap.hostname, cfg.imap.port);
//! # Ok(()) }
//! ```

pub mod ispdb;
pub mod providers;
pub mod resolver;
pub mod srv;
pub mod types;

pub use resolver::{autoconfig, default_http_client, extract_domain, AutoconfigError, Resolver};
pub use types::{
    AuthMethod, AutoconfigResult, ImapServer, OAuthHints, ResolutionSource, Security, SmtpServer,
};
