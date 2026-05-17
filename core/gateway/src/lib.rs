//! Mezaam gateway — HTTP/WSS/WebRTC entry point.
//!
//! M1 ships `/v1/turn` and `/healthz`. M2 adds the memory spine surface
//! (`/v1/memory/*`). M4 adds relationships + outreach
//! (`/v1/relationships/*`, `/v1/outreach/*`). M5 adds check-in + resurface
//! (`/v1/checkin/*`, `/v1/resurface`). M6 adds recovery + GDPR compliance
//! (`/v1/recovery/*`, `/v1/compliance/*`). WebRTC audio + WSS state
//! channel land with M1's voice slice.

pub mod app;
pub mod attachments;
pub mod autonomous;
pub mod briefings;
pub mod calendar;
pub mod client_log;
pub mod digest;
pub mod growth;
pub mod header_decode;
pub mod health;
pub mod imap;
pub mod imap_sync;
pub mod llm_adapter;
pub mod m5;
pub mod mail_ingest;
pub mod mail_sync;
pub mod mailmap;
pub mod memory;
pub mod memory_doc;
pub mod notification;
pub mod oauth_google;
pub mod oauth_venmail;
pub mod openai;
pub mod opportunities;
pub mod origin_ip;
pub mod outreach;
pub mod planner;
pub mod recommendations;
pub mod recovery;
pub mod relationships;
pub mod relationships_doc;
pub mod sapics_geoip;
pub mod search;
pub mod skill_impls;
pub mod skills;
pub mod soul;
pub mod stt_relay;
pub mod tovbase;
pub mod triage;
pub mod tts_relay;
pub mod turn;
pub mod understanding;

pub use app::{build_app, AppState};
