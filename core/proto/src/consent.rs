//! Consent & ingest types (M3).
//!
//! These types are the shared vocabulary between the gateway, Go workers,
//! and the Flutter client for M3 ingest. They mirror the Postgres shape
//! in `infra/migrations/0004_consent_ingest.sql`.
//!
//! **Policy invariants (docs/07-integrations.md, docs/05-privacy-security.md):**
//!
//! * Consent is per-person × per-channel × per-data-type. A single user
//!   flipping a global toggle is not a thing; the flows construct a
//!   [`ConsentGrant`] for each channel the user opts in to.
//! * Every [`IngestBatch`] references the [`ConsentGrantId`] it runs under.
//!   Revoking a grant cancels its batches and starts a tombstone pass.
//! * No plaintext message bodies travel through these types. Ingested
//!   content flows through on-device redaction (ADR 0010) and lands in
//!   `memory.content_ciphertext`; these types carry only identifiers and
//!   coarse progress.
//! * `Channel` is a closed set. Adding a new integration goes through an
//!   ADR and a migration; it is not something the client or workers can
//!   invent on the fly. The enum mirrors the Postgres `CHECK` constraint.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::UserId;

/// Opaque person identifier. Carries no PII on the wire — the client holds
/// the name↔id map locally. Duplicated from `mezaam-memory` so workers and
/// the proto crate can talk about people without pulling in the memory
/// crate's dependencies.
///
/// The two types are interconvertible by copying the inner [`Uuid`]; we do
/// not share the Rust type across crates to keep the architectural
/// dependency direction clean (memory depends on proto, not vice versa).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PersonRef(pub Uuid);

impl PersonRef {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for PersonRef {
    fn default() -> Self {
        Self::new()
    }
}

/// Opaque consent-grant identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConsentGrantId(pub Uuid);

impl ConsentGrantId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for ConsentGrantId {
    fn default() -> Self {
        Self::new()
    }
}

/// Opaque ingest-batch identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IngestBatchId(pub Uuid);

impl IngestBatchId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for IngestBatchId {
    fn default() -> Self {
        Self::new()
    }
}

/// Closed set of ingest channels. Adding a new variant requires an ADR and
/// a matching Postgres migration; the `CHECK` constraint on
/// `consent_grant.channel` will reject values not in this set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Google Gmail via restricted OAuth scope (`gmail.readonly`). Batch
    /// processing only — no real-time sync. See docs/07-integrations.md.
    Gmail,
    /// WhatsApp chat export (.zip / .txt) uploaded by the user. Strictly
    /// export-only; no MTProto, no unofficial clients.
    WaExport,
    /// On-device photo library — EXIF + scene tags only, never pixel
    /// payloads to the server.
    PhotoLibrary,
    /// Venmail agent API — authenticated via scoped bearer token
    /// (`ma-vm_*_*`). Pulls thread content for career-signal extraction
    /// and social-network detection. Requires explicit user OAuth through
    /// Venmail's Google consent screen; this crate never holds raw Google
    /// credentials.
    Venmail,
}

impl Channel {
    /// Stable wire identifier mirroring the Postgres `CHECK` value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gmail => "gmail",
            Self::WaExport => "wa_export",
            Self::PhotoLibrary => "photo_library",
            Self::Venmail => "venmail",
        }
    }
}

/// Closed allowlist of the data types that can be granted for ingest. A
/// [`ConsentGrant`] carries a subset of these; the worker MUST NOT process
/// anything whose type is not in the list attached to the grant it runs
/// under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    /// Gmail: only subject + participant metadata — never message bodies.
    SubjectMetadata,
    /// Gmail/WA: thread-level summary hash (derived on-device).
    ThreadSummary,
    /// Photos: EXIF metadata (timestamp, coarse location).
    Exif,
    /// Photos: scene tags produced by the on-device classifier.
    SceneTags,
    /// Venmail: redacted thread body text used for career-signal and
    /// social-network extraction. On-device PII redaction runs before any
    /// body text reaches the server (same pipeline as SubjectMetadata).
    ThreadBody,
    /// Derived from ThreadBody via LLM pass: career signals (job offer,
    /// promotion, client win, conference, publication, etc.). Stored as
    /// structured `CareerEvent`; original text is never retained.
    CareerSignal,
    /// Derived from email headers + notification-email classification:
    /// which social platforms the user is active on. No account passwords
    /// or DMs — surface-level platform presence only.
    SocialSignal,
}

/// A consent grant the user has authorized.
///
/// Fields mirror `consent_grant` rows. `person_id = None` means "any
/// person" — e.g. "import my photo library" is a user-wide grant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsentGrant {
    pub id: ConsentGrantId,
    pub user_id: UserId,
    pub person_id: Option<PersonRef>,
    pub channel: Channel,
    pub data_types: Vec<DataType>,
    /// Seconds since Unix epoch. Kept as i64 to avoid dragging `chrono` in
    /// to a crate whose sole purpose is wire types.
    pub granted_at_unix: i64,
    /// Some(…) once the user revokes. Workers halt and start tombstoning.
    pub revoked_at_unix: Option<i64>,
}

impl ConsentGrant {
    /// Whether this grant currently authorizes new work.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.revoked_at_unix.is_none()
    }

    /// Whether the worker is authorized to process the given data type
    /// under this grant.
    #[must_use]
    pub fn allows(&self, dt: DataType) -> bool {
        self.is_active() && self.data_types.contains(&dt)
    }
}

/// State of an ingest batch. Mirrors the Postgres CHECK set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    /// Consent was revoked mid-flight; the batch stopped and its outputs
    /// are being tombstoned.
    Revoked,
}

impl IngestStatus {
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Revoked
        )
    }
}

/// A running (or completed) ingest batch. Workers update this record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestBatch {
    pub id: IngestBatchId,
    pub user_id: UserId,
    pub consent_grant_id: ConsentGrantId,
    pub channel: Channel,
    pub status: IngestStatus,
    pub total_items: Option<u64>,
    pub processed_items: u64,
    pub started_at_unix: i64,
    pub finished_at_unix: Option<i64>,
    pub error: Option<String>,
}

impl IngestBatch {
    /// Privacy-preserving progress fraction in [0.0, 1.0]. Returns 0.0
    /// when the total is unknown so the UI can show an indeterminate bar.
    #[must_use]
    pub fn progress(&self) -> f32 {
        match self.total_items {
            Some(total) if total > 0 => {
                (self.processed_items as f32 / total as f32).min(1.0)
            }
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_wire_names_match_sql_check() {
        assert_eq!(Channel::Gmail.as_str(), "gmail");
        assert_eq!(Channel::WaExport.as_str(), "wa_export");
        assert_eq!(Channel::PhotoLibrary.as_str(), "photo_library");
        assert_eq!(Channel::Venmail.as_str(), "venmail");
    }

    #[test]
    fn consent_grant_allows_only_when_active_and_matching_type() {
        let g = ConsentGrant {
            id: ConsentGrantId::new(),
            user_id: UserId::new(),
            person_id: None,
            channel: Channel::Gmail,
            data_types: vec![DataType::SubjectMetadata, DataType::ThreadSummary],
            granted_at_unix: 0,
            revoked_at_unix: None,
        };
        assert!(g.allows(DataType::SubjectMetadata));
        assert!(!g.allows(DataType::Exif));

        let mut revoked = g.clone();
        revoked.revoked_at_unix = Some(10);
        assert!(!revoked.allows(DataType::SubjectMetadata));
    }

    #[test]
    fn ingest_progress_handles_unknown_total_and_clamps() {
        let mut b = IngestBatch {
            id: IngestBatchId::new(),
            user_id: UserId::new(),
            consent_grant_id: ConsentGrantId::new(),
            channel: Channel::Gmail,
            status: IngestStatus::Running,
            total_items: None,
            processed_items: 0,
            started_at_unix: 0,
            finished_at_unix: None,
            error: None,
        };
        assert!(b.progress().abs() < f32::EPSILON);
        b.total_items = Some(0);
        assert!(b.progress().abs() < f32::EPSILON);
        b.total_items = Some(4);
        b.processed_items = 2;
        assert!((b.progress() - 0.5).abs() < 1e-6);
        // Clamp: even with overcounting we never show >100%.
        b.processed_items = 10;
        assert!((b.progress() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn ingest_status_terminal() {
        assert!(IngestStatus::Succeeded.is_terminal());
        assert!(IngestStatus::Revoked.is_terminal());
        assert!(!IngestStatus::Running.is_terminal());
        assert!(!IngestStatus::Pending.is_terminal());
    }

    #[test]
    fn serde_roundtrip_of_channel_is_snake_case() {
        let s = serde_json::to_string(&Channel::WaExport).unwrap();
        assert_eq!(s, "\"wa_export\"");
        let back: Channel = serde_json::from_str("\"photo_library\"").unwrap();
        assert_eq!(back, Channel::PhotoLibrary);
    }
}
