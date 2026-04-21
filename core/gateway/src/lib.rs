//! Mezaam gateway — HTTP/WSS/WebRTC entry point.
//!
//! M1 ships `/v1/turn` and `/healthz`. M2 adds the memory spine surface
//! (`/v1/memory/*`). M4 adds relationships + outreach
//! (`/v1/relationships/*`, `/v1/outreach/*`). M5 adds check-in + resurface
//! (`/v1/checkin/*`, `/v1/resurface`). M6 adds recovery + GDPR compliance
//! (`/v1/recovery/*`, `/v1/compliance/*`). WebRTC audio + WSS state
//! channel land with M1's voice slice.

pub mod app;
pub mod briefings;
pub mod digest;
pub mod growth;
pub mod health;
pub mod imap;
pub mod mail_ingest;
pub mod mailmap;
pub mod m5;
pub mod memory;
pub mod notification;
pub mod oauth_google;
pub mod outreach;
pub mod recovery;
pub mod relationships;
pub mod search;
pub mod soul;
pub mod triage;
pub mod turn;

pub use app::{build_app, AppState};
