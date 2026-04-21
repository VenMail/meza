//! Mezaam STT layer ladder (ADR 0012).
//!
//! This crate does NOT ship a decoder. The production decoder is
//! Zipformer-Small via sherpa-onnx, wired in the Flutter client via
//! `flutter_rust_bridge`. What lives here are the ladder layers that the
//! client composes around that decoder, plus the traits server-side code
//! can test against:
//!
//! * **S-1** [`fingerprint::AudioFingerprintCache`] — sub-frame-level audio
//!   fingerprint → previously-decoded transcript, for the 5 ms repeat-turn
//!   path.
//! * **S0** — re-uses `mezaam_cache::intent::IntentClassifier` (not here).
//! * **S1** [`stream::StreamingStt`] — trait for the streaming decoder.
//!   Implementations: `MockStreamingStt` (tests, dev gateway) in-crate;
//!   Zipformer-Small + sherpa-onnx in the client bundle.
//! * **S1** [`hotwords::HotwordProvider`] — assembles per-turn hotwords
//!   from the user's `PeopleGraph` and topic signals (the memory spine is
//!   an input to STT, not just an output — see ADR 0012).
//! * **S2** personal-adapter hook — trait stubbed; real training happens
//!   on-device and is out of scope for this crate.
//! * **S3** [`bargein::SpectralSubtractor`] — pure-Rust reference impl
//!   of the barge-in subtractor so the <80 ms duck behavior can be
//!   exercised in tests without audio hardware.
//!
//! Every module is allocation-light and has no native-library
//! dependencies. Tests run under `cargo test --workspace` without model
//! weights or ONNX runtimes.

pub mod bargein;
pub mod fingerprint;
pub mod hotwords;
pub mod stream;

pub use bargein::{SpectralSubtractor, SubtractionConfig};
pub use fingerprint::{AudioFingerprint, AudioFingerprintCache, InMemoryFingerprintCache};
pub use hotwords::{HotwordBudget, HotwordProvider, Hotwords, MemoryHotwordProvider};
pub use stream::{
    MockStreamingStt, PartialHypothesis, StreamingStt, SttConfig, SttError, SttSample,
};
