//! IMAP ingester + credential helpers.
//!
//! Parallel path to the Gmail ingester in `mail_sync.rs`. Opens a
//! TLS connection to the tenant's IMAP server, walks the INBOX, and
//! upserts envelopes into tenant SQLite `message_envelope`.
//!
//! Credentials: the user-supplied IMAP password is encrypted with
//! AES-256-GCM using a per-deployment master key sourced from
//! `MEZAAM_MASTER_KEY` (base64, 32 bytes). The encrypted blob lives
//! in `mail_account.refresh_token` as JSON — same column reused for
//! both Gmail (OAuth refresh token) and IMAP (encrypted credentials
//! bundle) so we didn't need a schema migration.

use aes_gcm::{
    aead::{Aead, KeyInit, OsRng},
    AeadCore, Aes256Gcm, Key, Nonce,
};
use async_imap::Session;
use async_native_tls::TlsConnector;
use base64::{engine::general_purpose, Engine as _};
use futures::stream::TryStreamExt;
use mezaam_store::now_unix;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::net::TcpStream;

#[derive(Debug, Error)]
pub enum ImapError {
    #[error("imap: {0}")]
    Imap(String),
    #[error("tls: {0}")]
    Tls(String),
    #[error("crypto: {0}")]
    Crypto(String),
    #[error("config: {0}")]
    Config(String),
    #[error("parse: {0}")]
    Parse(String),
}

pub type ImapResult<T> = Result<T, ImapError>;

// ── Credential bundle ────────────────────────────────────────────────────────

/// Serialised into `mail_account.refresh_token` for IMAP accounts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImapCredentialsWire {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_true")]
    pub tls: bool,
    pub username: String,
    /// AES-256-GCM ciphertext of the password, base64.
    pub password_enc: String,
    /// 12-byte nonce used with `password_enc`, base64.
    pub nonce: String,
}

fn default_port() -> u16 {
    993
}
fn default_true() -> bool {
    true
}

/// Plaintext IMAP credentials — only ever live in memory during a
/// sync cycle. Never serialised.
#[derive(Debug, Clone)]
pub struct ImapCredentials {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: String,
    pub password: String,
}

// ── Crypto ───────────────────────────────────────────────────────────────────

pub fn load_master_key() -> ImapResult<Key<Aes256Gcm>> {
    let raw = std::env::var("MEZAAM_MASTER_KEY")
        .map_err(|_| ImapError::Config("MEZAAM_MASTER_KEY unset".into()))?;
    let bytes = general_purpose::STANDARD
        .decode(raw.trim())
        .map_err(|e| ImapError::Config(format!("MEZAAM_MASTER_KEY not base64: {e}")))?;
    if bytes.len() != 32 {
        return Err(ImapError::Config(format!(
            "MEZAAM_MASTER_KEY must be 32 bytes base64; got {}",
            bytes.len()
        )));
    }
    Ok(*Key::<Aes256Gcm>::from_slice(&bytes))
}

pub fn encrypt_password(plaintext: &str) -> ImapResult<(String, String)> {
    let key = load_master_key()?;
    let cipher = Aes256Gcm::new(&key);
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(&nonce, plaintext.as_bytes())
        .map_err(|e| ImapError::Crypto(format!("encrypt: {e}")))?;
    Ok((
        general_purpose::STANDARD.encode(ct),
        general_purpose::STANDARD.encode(nonce.as_slice()),
    ))
}

pub fn decrypt_password(ct_b64: &str, nonce_b64: &str) -> ImapResult<String> {
    let key = load_master_key()?;
    let cipher = Aes256Gcm::new(&key);
    let ct = general_purpose::STANDARD
        .decode(ct_b64)
        .map_err(|e| ImapError::Crypto(format!("ct b64: {e}")))?;
    let nonce_bytes = general_purpose::STANDARD
        .decode(nonce_b64)
        .map_err(|e| ImapError::Crypto(format!("nonce b64: {e}")))?;
    if nonce_bytes.len() != 12 {
        return Err(ImapError::Crypto("nonce must be 12 bytes".into()));
    }
    let nonce = Nonce::from_slice(&nonce_bytes);
    let pt = cipher
        .decrypt(nonce, ct.as_slice())
        .map_err(|e| ImapError::Crypto(format!("decrypt: {e}")))?;
    String::from_utf8(pt).map_err(|e| ImapError::Crypto(format!("utf8: {e}")))
}

pub fn creds_to_json(
    host: String,
    port: u16,
    tls: bool,
    username: String,
    password: &str,
) -> ImapResult<String> {
    let (password_enc, nonce) = encrypt_password(password)?;
    let wire = ImapCredentialsWire {
        host,
        port,
        tls,
        username,
        password_enc,
        nonce,
    };
    serde_json::to_string(&wire).map_err(|e| ImapError::Config(e.to_string()))
}

pub fn json_to_creds(json: &str) -> ImapResult<ImapCredentials> {
    let wire: ImapCredentialsWire =
        serde_json::from_str(json).map_err(|e| ImapError::Parse(format!("creds json: {e}")))?;
    let password = decrypt_password(&wire.password_enc, &wire.nonce)?;
    Ok(ImapCredentials {
        host: wire.host,
        port: wire.port,
        tls: wire.tls,
        username: wire.username,
        password,
    })
}

// ── IMAP session + fetch ─────────────────────────────────────────────────────

type ImapSession = Session<async_native_tls::TlsStream<TcpStream>>;

pub async fn open_session(creds: &ImapCredentials) -> ImapResult<ImapSession> {
    let tcp = TcpStream::connect((creds.host.as_str(), creds.port))
        .await
        .map_err(|e| ImapError::Tls(format!("connect: {e}")))?;
    // TLS always — STARTTLS path not exposed in MVP; users on port 143
    // re-add TLS wrap manually if needed.
    let tls = TlsConnector::new();
    let tls_stream = tls
        .connect(creds.host.as_str(), tcp)
        .await
        .map_err(|e| ImapError::Tls(format!("tls handshake: {e}")))?;
    let client = async_imap::Client::new(tls_stream);
    let session = client
        .login(&creds.username, &creds.password)
        .await
        .map_err(|(e, _)| ImapError::Imap(format!("login: {e}")))?;
    Ok(session)
}

#[derive(Debug, Clone)]
pub struct ImapFetchedEnvelope {
    pub uid: u32,
    pub subject: String,
    pub from_address: String,
    pub body_preview: String,
    pub is_unread: bool,
    pub has_attachments: bool,
    pub sent_at_unix: i64,
}

/// Result of one IMAP fetch cycle. `uidvalidity` is captured straight
/// from the `SELECT` response so the caller can compare against the
/// stored value and trigger a full re-sync on mismatch (RFC 3501
/// §2.3.1.1). `None` when the server omits the value.
#[derive(Debug, Clone)]
pub struct FetchOutcome {
    pub uidvalidity: Option<u32>,
    pub envelopes: Vec<ImapFetchedEnvelope>,
}

pub async fn fetch_recent(
    session: &mut ImapSession,
    folder: &str,
    limit: u32,
) -> ImapResult<FetchOutcome> {
    let mbox = session
        .select(folder)
        .await
        .map_err(|e| ImapError::Imap(format!("select {folder}: {e}")))?;
    let exists = mbox.exists;
    let uidvalidity = mbox.uid_validity;
    if exists == 0 {
        return Ok(FetchOutcome {
            uidvalidity,
            envelopes: Vec::new(),
        });
    }

    // Fetch the tail of the mailbox — newest `limit` messages.
    let first = if exists > limit {
        exists - limit + 1
    } else {
        1
    };
    let range = format!("{first}:{exists}");

    let mut stream = session
        .fetch(&range, "(UID FLAGS INTERNALDATE ENVELOPE BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE)])")
        .await
        .map_err(|e| ImapError::Imap(format!("fetch: {e}")))?;

    let mut out = Vec::new();
    while let Some(msg) = stream
        .try_next()
        .await
        .map_err(|e| ImapError::Imap(format!("stream: {e}")))?
    {
        let uid = msg.uid.unwrap_or(0);
        let flags: Vec<String> = msg.flags().map(|f| format!("{f:?}")).collect();
        let is_unread = !flags.iter().any(|f| f.contains("Seen"));
        let internal_date = msg.internal_date();

        let (subject, from_address) = match msg.envelope() {
            Some(env) => {
                let subject = env
                    .subject
                    .as_ref()
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .map(crate::header_decode::decode_rfc2047)
                    .unwrap_or_default();
                let from_address = env
                    .from
                    .as_ref()
                    .and_then(|v| v.first())
                    .and_then(|a| {
                        let mb = std::str::from_utf8(a.mailbox.as_deref()?).ok()?;
                        let host = std::str::from_utf8(a.host.as_deref()?).ok()?;
                        Some(format!("{mb}@{host}"))
                    })
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                (subject, from_address)
            }
            None => (String::new(), String::new()),
        };

        let body_preview = msg
            .body()
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("")
            .chars()
            .take(500)
            .collect();

        let has_attachments = msg
            .bodystructure()
            .map(|bs| format!("{bs:?}").to_lowercase().contains("attachment"))
            .unwrap_or(false);

        let sent_at_unix = internal_date
            .map(|d| d.timestamp())
            .unwrap_or_else(now_unix);

        out.push(ImapFetchedEnvelope {
            uid,
            subject,
            from_address,
            body_preview,
            is_unread,
            has_attachments,
            sent_at_unix,
        });
    }
    drop(stream);
    Ok(FetchOutcome {
        uidvalidity,
        envelopes: out,
    })
}

pub async fn set_seen(session: &mut ImapSession, uid: u32, read: bool) -> ImapResult<()> {
    let flag = if read { "+FLAGS" } else { "-FLAGS" };
    let query = format!("{uid} {flag} (\\Seen)");
    let mut stream = session
        .uid_store(
            &query.split_once(' ').unwrap().0,
            &format!("{flag} (\\Seen)"),
        )
        .await
        .map_err(|e| ImapError::Imap(format!("store: {e}")))?;
    while stream
        .try_next()
        .await
        .map_err(|e| ImapError::Imap(format!("store stream: {e}")))?
        .is_some()
    {}
    Ok(())
}

pub async fn close_session(mut session: ImapSession) {
    let _ = session.logout().await;
}
