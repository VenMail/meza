//! `POST /v1/notify/download` — send a Meza download-link email via
//! the Venmail SMTP relay.
//!
//! Request body: `{ "to": "user@example.com" }`
//! Response: 200 `{ "ok": true }` or 4xx/5xx with an error string.
//!
//! The SMTP credentials are read from environment variables at startup:
//!   SMTP_HOST     (default: pxa.mail.venmail.io)
//!   SMTP_PORT     (default: 25)
//!   SMTP_USER     (default: enterprise/tov-base)
//!   SMTP_PASSWORD
//!   SMTP_FROM     (default: meza@brainpad.me)
//!
//! The handler is non-blocking: it spawns a task to send the email and
//! returns 200 immediately so the web client doesn't wait on SMTP.

use axum::{http::StatusCode, Json};
use lettre::{
    message::header::ContentType,
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
    },
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use serde::{Deserialize, Serialize};
use tracing::{error, info};

#[derive(Deserialize)]
pub struct DownloadLinkRequest {
    pub to: String,
}

#[derive(Serialize)]
pub struct DownloadLinkResponse {
    pub ok: bool,
}

const DOWNLOAD_URL: &str =
    "https://meza.brainpad.me/download/mezaam-latest.apk";

pub async fn handle_send_download_link(
    Json(req): Json<DownloadLinkRequest>,
) -> Result<Json<DownloadLinkResponse>, (StatusCode, String)> {
    let to = req.to.trim().to_owned();

    // Basic validation.
    if !to.contains('@') || to.len() < 5 {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid email address".to_owned(),
        ));
    }

    // Spawn the SMTP send so we can return 200 immediately.
    tokio::spawn(async move {
        if let Err(e) = send_link_email(&to).await {
            error!("notification: failed to send download link to {to}: {e}");
        } else {
            info!("notification: download link sent to {to}");
        }
    });

    Ok(Json(DownloadLinkResponse { ok: true }))
}

async fn send_link_email(to: &str) -> anyhow::Result<()> {
    let smtp_host = std::env::var("SMTP_HOST")
        .unwrap_or_else(|_| "pxa.mail.venmail.io".to_owned());
    let smtp_port: u16 = std::env::var("SMTP_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(25);
    let smtp_user = std::env::var("SMTP_USER")
        .unwrap_or_else(|_| "enterprise/tov-base".to_owned());
    let smtp_pass = std::env::var("SMTP_PASSWORD")
        .unwrap_or_else(|_| "WHZW9QtazbTlkybywJjZxTQc".to_owned());
    let from_addr = std::env::var("SMTP_FROM")
        .unwrap_or_else(|_| "meza@brainpad.me".to_owned());

    let body = format!(
        "Hey! You tried Meza on the web — here's your download link for the \
full mobile experience:\n\n\
  📱 Android: {DOWNLOAD_URL}\n\n\
The mobile app gives you:\n\
  • Hold-to-speak voice commands\n\
  • Smart daily mail briefings\n\
  • Compose messages with your voice\n\
  • Proactive nudges to stay connected\n\n\
— Meza 🤎"
    );

    let email = Message::builder()
        .from(format!("Meza <{from_addr}>").parse()?)
        .to(to.parse()?)
        .subject("Your Meza download link")
        .header(ContentType::TEXT_PLAIN)
        .body(body)?;

    // STARTTLS on port 25.
    let tls = TlsParameters::builder(smtp_host.clone())
        .build_native()?;

    let mailer: AsyncSmtpTransport<Tokio1Executor> =
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&smtp_host)
            .port(smtp_port)
            .tls(Tls::Required(tls))
            .credentials(Credentials::new(smtp_user, smtp_pass))
            .build();

    mailer.send(email).await?;
    Ok(())
}
