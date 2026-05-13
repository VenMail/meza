//! GDPR / CCPA export + hard-delete builder.
//!
//! What "export" means for Mezaam: a tarball the user downloads that
//! contains EVERYTHING the server sees about them. Because the server
//! only sees ciphertext + embeddings + metadata, the export is
//! correspondingly small. The user's actual memories (plaintext) live
//! only on their devices — we cannot include them because we cannot
//! decrypt them.
//!
//! The builder gathers the per-subsystem artifacts the caller supplies
//! and produces a deterministic JSON envelope suitable for serialization
//! to disk or HTTP response. No I/O here.
//!
//! Hard-delete ("right to erasure") is the inverse — the gateway calls
//! `MemoryStore::forget(EverythingForUser)` + `PeopleGraph::forget_user`
//! + consent revocation + cache purge. This module doesn't perform the
//! delete; it records that it happened for audit.

use mezaam_proto::{ConsentGrant, UserId};
use serde::{Deserialize, Serialize};

/// What's eligible for export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportPolicy {
    /// Include ciphertext envelopes. ALWAYS true for GDPR compliance —
    /// the user has a right to their encrypted blobs even if the
    /// server can't decrypt them.
    pub include_ciphertext: bool,
    /// Include embedding vectors. True by default — embeddings are
    /// "personal data" under GDPR even when they're vectors.
    pub include_embeddings: bool,
    /// Include consent grants.
    pub include_consents: bool,
    /// Include outreach draft history.
    pub include_outreach: bool,
    /// Include closeness snapshots + interaction logs.
    pub include_relationships: bool,
}

impl Default for ExportPolicy {
    fn default() -> Self {
        Self {
            include_ciphertext: true,
            include_embeddings: true,
            include_consents: true,
            include_outreach: true,
            include_relationships: true,
        }
    }
}

/// A single artifact in the export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportArtifact {
    /// Artifact kind: `"memory"`, `"consent"`, `"outreach"`, etc.
    pub kind: String,
    /// The raw record as JSON — the builder does not parse these.
    pub record: serde_json::Value,
}

/// A complete GDPR export envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GdprExport {
    pub user_id: UserId,
    /// Unix seconds.
    pub generated_at_unix: i64,
    pub policy: ExportPolicy,
    pub artifacts: Vec<ExportArtifact>,
    /// Notes for the user, always present:
    ///
    ///   * That memory *content* is encrypted and only readable on
    ///     their devices.
    ///   * That deleting their account removes every row referenced here.
    pub notes: Vec<String>,
}

/// Fluent builder. Callers (the gateway handler) pull from each
/// subsystem and feed artifacts in.
pub struct GdprExportBuilder {
    export: GdprExport,
}

impl GdprExportBuilder {
    #[must_use]
    pub fn new(user_id: UserId, now_unix: i64, policy: ExportPolicy) -> Self {
        Self {
            export: GdprExport {
                user_id,
                generated_at_unix: now_unix,
                policy,
                artifacts: Vec::new(),
                notes: default_notes(),
            },
        }
    }

    /// Record a consent grant.
    pub fn add_consent(mut self, g: &ConsentGrant) -> Self {
        if self.export.policy.include_consents {
            if let Ok(v) = serde_json::to_value(g) {
                self.export.artifacts.push(ExportArtifact {
                    kind: "consent_grant".into(),
                    record: v,
                });
            }
        }
        self
    }

    /// Record a memory envelope (ciphertext + metadata, no plaintext).
    /// The `record` shape is opaque to the builder.
    pub fn add_memory_envelope(mut self, record: serde_json::Value) -> Self {
        if self.export.policy.include_ciphertext || self.export.policy.include_embeddings {
            self.export.artifacts.push(ExportArtifact {
                kind: "memory".into(),
                record,
            });
        }
        self
    }

    /// Record an outreach draft (pending, sent, discarded, failed).
    pub fn add_outreach_draft(mut self, record: serde_json::Value) -> Self {
        if self.export.policy.include_outreach {
            self.export.artifacts.push(ExportArtifact {
                kind: "outreach_draft".into(),
                record,
            });
        }
        self
    }

    /// Record a relationship interaction.
    pub fn add_interaction(mut self, record: serde_json::Value) -> Self {
        if self.export.policy.include_relationships {
            self.export.artifacts.push(ExportArtifact {
                kind: "relationship_interaction".into(),
                record,
            });
        }
        self
    }

    /// Record a closeness snapshot.
    pub fn add_closeness(mut self, record: serde_json::Value) -> Self {
        if self.export.policy.include_relationships {
            self.export.artifacts.push(ExportArtifact {
                kind: "closeness_snapshot".into(),
                record,
            });
        }
        self
    }

    /// Record a durable understanding row or its correction history.
    pub fn add_understanding(mut self, record: serde_json::Value) -> Self {
        if self.export.policy.include_relationships {
            self.export.artifacts.push(ExportArtifact {
                kind: "understanding".into(),
                record,
            });
        }
        self
    }

    /// Append a custom note, e.g. deletion confirmation.
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.export.notes.push(note.into());
        self
    }

    #[must_use]
    pub fn build(self) -> GdprExport {
        self.export
    }
}

fn default_notes() -> Vec<String> {
    vec![
        "Your memory content is end-to-end encrypted. The server holds ciphertext \
         and vector embeddings — the decryption key lives in your device's secure \
         enclave only. This export reflects everything the server sees."
            .to_string(),
        "Deleting your account removes every record referenced here within the \
         hard-delete window committed to in our privacy policy."
            .to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use mezaam_proto::{Channel, ConsentGrantId, DataType, UserId};

    #[test]
    fn empty_export_includes_notes() {
        let u = UserId::new();
        let e = GdprExportBuilder::new(u, 100, ExportPolicy::default()).build();
        assert!(e.artifacts.is_empty());
        assert!(!e.notes.is_empty());
        assert!(e.notes[0].contains("end-to-end encrypted"));
    }

    #[test]
    fn artifacts_accumulate_in_order() {
        let u = UserId::new();
        let grant = ConsentGrant {
            id: ConsentGrantId::new(),
            user_id: u,
            person_id: None,
            channel: Channel::Gmail,
            data_types: vec![DataType::SubjectMetadata],
            granted_at_unix: 0,
            revoked_at_unix: None,
        };
        let e = GdprExportBuilder::new(u, 100, ExportPolicy::default())
            .add_consent(&grant)
            .add_memory_envelope(serde_json::json!({"id": "m1"}))
            .add_outreach_draft(serde_json::json!({"id": "d1"}))
            .add_understanding(serde_json::json!({"id": "u1"}))
            .build();
        assert_eq!(e.artifacts.len(), 4);
        assert_eq!(e.artifacts[0].kind, "consent_grant");
        assert_eq!(e.artifacts[1].kind, "memory");
        assert_eq!(e.artifacts[2].kind, "outreach_draft");
        assert_eq!(e.artifacts[3].kind, "understanding");
    }

    #[test]
    fn policy_filters_subsystems() {
        let u = UserId::new();
        let e = GdprExportBuilder::new(
            u,
            100,
            ExportPolicy {
                include_outreach: false,
                ..ExportPolicy::default()
            },
        )
        .add_outreach_draft(serde_json::json!({"id": "d1"}))
        .add_memory_envelope(serde_json::json!({"id": "m1"}))
        .build();
        assert_eq!(e.artifacts.len(), 1);
        assert_eq!(e.artifacts[0].kind, "memory");
    }

    #[test]
    fn custom_note_appends() {
        let u = UserId::new();
        let e = GdprExportBuilder::new(u, 100, ExportPolicy::default())
            .with_note("account scheduled for deletion")
            .build();
        let last = e.notes.last().unwrap();
        assert!(last.contains("scheduled for deletion"));
    }
}
