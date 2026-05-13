//! M6 recovery protocol.
//!
//! Four-factor recovery on a new device (ADR 0006 + docs/05-privacy-security.md):
//!
//!   1. Phone OTP — proves control of the registered number.
//!   2. Device attestation — Play Integrity / DeviceCheck; rejects emulators.
//!   3. Memory quiz — questions from the user's high-confidence memories,
//!      with decoys sampled from the user's own person graph.
//!   4. Shamir shard release — server shard + device shard reconstruct
//!      the master key. **The server never holds a usable copy.**
//!
//! Social recovery (2-of-3 trusted contacts) is a parallel path that
//! releases an alternate shard. See [`social`].
//!
//! Every module here is pure or carries minimal in-memory state. The
//! production deployment swaps in Postgres-backed trait impls for
//! rate-limit and quiz-attempt records; the in-memory refs in this
//! crate are feature-complete for tests and the dev gateway.

pub mod attempts;
pub mod export;
pub mod quiz;
pub mod shamir;
pub mod social;

pub use attempts::{
    AttemptLedger, AttemptOutcome, AttemptsError, InMemoryAttemptLedger, LockoutReason,
    RateLimitDecision,
};
pub use export::{ExportArtifact, ExportPolicy, GdprExport, GdprExportBuilder};
pub use quiz::{
    AnswerOutcome, CorrectAnswer, MemoryFact, Question, QuestionBuilder, QuestionType, Quiz,
    QuizAttempt, QuizError, QuizGenerator, QuizSource,
};
pub use shamir::{ShamirError, Shard, SHARD_BYTES};
pub use social::{
    InMemoryTrustees, RecoveryAttestation, SocialRecoveryError, SocialRecoveryFlow, Trustee,
    TrusteeStore,
};
