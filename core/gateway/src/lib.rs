//! Mezaam gateway — HTTP/WSS/WebRTC entry point.
//!
//! In M1 we expose a minimal HTTP `/turn` endpoint that drives the router
//! end-to-end for development and the latency harness. WebRTC audio and
//! the WSS state channel land later in M1 once the STT/TTS pipelines are
//! wired.

pub mod app;
pub mod health;
pub mod turn;

pub use app::{build_app, AppState};
