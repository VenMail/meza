//! Hardcoded well-known provider database.
//!
//! Covers the ~95% case of consumer webmail + business email. Entries are
//! checked before any network calls so common providers resolve in <1ms.
//!
//! Each entry lists the canonical domain aliases and the authoritative
//! server endpoints. Ports and security modes come from each provider's
//! current published configuration — we track upstream changes in CI via a
//! weekly smoke probe (see `tests/provider_smoke.rs`, lands with M2).

use crate::types::{AuthMethod, ImapServer, OAuthHints, Security, SmtpServer};

/// One provider entry.
pub struct Provider {
    pub name: &'static str,
    /// All domain aliases that should resolve to this provider.
    /// Matching is case-insensitive and uses exact-suffix match on the
    /// email domain (e.g. "gmail.com" matches "gmail.com" but not
    /// "fakegmail.com").
    pub domains: &'static [&'static str],
    pub imap: ServerTemplate,
    pub smtp: ServerTemplate,
    pub oauth: Option<OAuthTemplate>,
}

pub struct ServerTemplate {
    pub hostname: &'static str,
    pub port: u16,
    pub security: Security,
    pub auth_methods: &'static [AuthMethod],
    pub username_template: &'static str,
}

pub struct OAuthTemplate {
    pub authorization_endpoint: &'static str,
    pub token_endpoint: &'static str,
    pub scopes: &'static str,
    pub issuer: &'static str,
}

impl ServerTemplate {
    pub fn to_imap(&self) -> ImapServer {
        ImapServer {
            hostname: self.hostname.to_string(),
            port: self.port,
            security: self.security,
            auth_methods: self.auth_methods.to_vec(),
            username_template: self.username_template.to_string(),
        }
    }

    pub fn to_smtp(&self) -> SmtpServer {
        SmtpServer {
            hostname: self.hostname.to_string(),
            port: self.port,
            security: self.security,
            auth_methods: self.auth_methods.to_vec(),
            username_template: self.username_template.to_string(),
        }
    }
}

impl OAuthTemplate {
    pub fn to_hints(&self) -> OAuthHints {
        OAuthHints {
            authorization_endpoint: self.authorization_endpoint.to_string(),
            token_endpoint: self.token_endpoint.to_string(),
            scopes: self.scopes.to_string(),
            issuer: self.issuer.to_string(),
        }
    }
}

/// The provider database. Entries are checked in order; first match wins.
pub const PROVIDERS: &[Provider] = &[
    // ── Google / Gmail ────────────────────────────────────────────────────
    Provider {
        name: "Google Mail",
        domains: &["gmail.com", "googlemail.com"],
        imap: ServerTemplate {
            hostname: "imap.gmail.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::OAuth2, AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.gmail.com",
            port: 465,
            security: Security::Tls,
            auth_methods: &[AuthMethod::OAuth2, AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: Some(OAuthTemplate {
            authorization_endpoint: "https://accounts.google.com/o/oauth2/v2/auth",
            token_endpoint: "https://oauth2.googleapis.com/token",
            scopes: "https://mail.google.com/",
            issuer: "google",
        }),
    },
    // Google Workspace — any custom domain the user configures as Workspace.
    // We can't detect Workspace from the domain alone; the resolver falls
    // back to MX-record heuristics in `resolver::mx_hints_for_workspace`.
    // ── Microsoft (Outlook.com, Hotmail, Live, Office 365) ─────────────────
    Provider {
        name: "Microsoft Outlook",
        domains: &[
            "outlook.com",
            "hotmail.com",
            "live.com",
            "msn.com",
            "hotmail.co.uk",
            "live.co.uk",
            "outlook.co.uk",
            "outlook.ie",
        ],
        imap: ServerTemplate {
            hostname: "outlook.office365.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::OAuth2, AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.office365.com",
            port: 587,
            security: Security::StartTls,
            auth_methods: &[AuthMethod::OAuth2, AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: Some(OAuthTemplate {
            authorization_endpoint:
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token_endpoint: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scopes: "https://outlook.office.com/IMAP.AccessAsUser.All \
                     https://outlook.office.com/SMTP.Send offline_access",
            issuer: "microsoft",
        }),
    },
    // ── Yahoo Mail ─────────────────────────────────────────────────────────
    // Yahoo requires app-specific passwords as of 2022; OAuth2 works but the
    // user must enable "Allow apps that use less secure sign-in" → we default
    // to app-password flow.
    Provider {
        name: "Yahoo Mail",
        domains: &[
            "yahoo.com",
            "yahoo.co.uk",
            "yahoo.ca",
            "yahoo.de",
            "ymail.com",
            "rocketmail.com",
        ],
        imap: ServerTemplate {
            hostname: "imap.mail.yahoo.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.mail.yahoo.com",
            port: 465,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
    // ── Apple iCloud ───────────────────────────────────────────────────────
    // iCloud mandates app-specific passwords for IMAP/SMTP.
    Provider {
        name: "Apple iCloud",
        domains: &["icloud.com", "me.com", "mac.com"],
        imap: ServerTemplate {
            hostname: "imap.mail.me.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILLOCALPART%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.mail.me.com",
            port: 587,
            security: Security::StartTls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
    // ── Fastmail ───────────────────────────────────────────────────────────
    Provider {
        name: "Fastmail",
        domains: &["fastmail.com", "fastmail.fm", "messagingengine.com"],
        imap: ServerTemplate {
            hostname: "imap.fastmail.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.fastmail.com",
            port: 465,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
    // ── AOL ────────────────────────────────────────────────────────────────
    Provider {
        name: "AOL Mail",
        domains: &["aol.com", "aim.com"],
        imap: ServerTemplate {
            hostname: "imap.aol.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.aol.com",
            port: 465,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
    // ── Zoho ───────────────────────────────────────────────────────────────
    Provider {
        name: "Zoho Mail",
        domains: &["zoho.com", "zohomail.com", "zoho.eu"],
        imap: ServerTemplate {
            hostname: "imap.zoho.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.zoho.com",
            port: 465,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
    // ── Yandex ─────────────────────────────────────────────────────────────
    Provider {
        name: "Yandex Mail",
        domains: &["yandex.com", "yandex.ru", "ya.ru"],
        imap: ServerTemplate {
            hostname: "imap.yandex.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "smtp.yandex.com",
            port: 465,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
    // ── GMX ────────────────────────────────────────────────────────────────
    Provider {
        name: "GMX",
        domains: &["gmx.com", "gmx.net", "gmx.de", "gmx.co.uk"],
        imap: ServerTemplate {
            hostname: "imap.gmx.com",
            port: 993,
            security: Security::Tls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "mail.gmx.com",
            port: 587,
            security: Security::StartTls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
    // ── ProtonMail (Bridge) ────────────────────────────────────────────────
    // Proton requires the user to run the Proton Bridge daemon locally; the
    // bridge then exposes an IMAP+SMTP endpoint on 127.0.0.1. We list it for
    // detection completeness but flag it for manual setup.
    Provider {
        name: "Proton Mail (Bridge)",
        domains: &["proton.me", "protonmail.com", "pm.me"],
        imap: ServerTemplate {
            hostname: "127.0.0.1",
            port: 1143,
            security: Security::StartTls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        smtp: ServerTemplate {
            hostname: "127.0.0.1",
            port: 1025,
            security: Security::StartTls,
            auth_methods: &[AuthMethod::PasswordCleartext],
            username_template: "%EMAILADDRESS%",
        },
        oauth: None,
    },
];

/// Look up a provider by exact domain match (case-insensitive).
///
/// `domain` must already be normalised (lowercase, IDNA-decoded).
pub fn lookup(domain: &str) -> Option<&'static Provider> {
    let d = domain.to_ascii_lowercase();
    PROVIDERS
        .iter()
        .find(|p| p.domains.iter().any(|candidate| *candidate == d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmail_resolves() {
        let p = lookup("gmail.com").expect("gmail.com should resolve");
        assert_eq!(p.imap.hostname, "imap.gmail.com");
        assert!(p.oauth.is_some());
    }

    #[test]
    fn outlook_aliases_resolve() {
        for d in ["outlook.com", "hotmail.com", "live.com"] {
            let p = lookup(d).unwrap_or_else(|| panic!("{d} should resolve"));
            assert_eq!(p.imap.hostname, "outlook.office365.com");
        }
    }

    #[test]
    fn case_insensitive() {
        assert!(lookup("Gmail.COM").is_some());
    }

    #[test]
    fn unknown_domain_misses() {
        assert!(lookup("my-obscure-domain.example").is_none());
    }

    #[test]
    fn providers_always_prefer_oauth_when_present() {
        for p in PROVIDERS {
            if p.oauth.is_some() {
                assert_eq!(
                    p.imap.auth_methods[0],
                    AuthMethod::OAuth2,
                    "provider {} has OAuth but doesn't rank it first",
                    p.name
                );
            }
        }
    }
}
