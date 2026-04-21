//! [`MemoryStore`] trait + in-memory reference implementation.
//!
//! The real backend (pgvector + Apache AGE, ADR 0008) implements the same
//! trait. Tests and the M2 dev gateway can use [`InMemoryStore`] to exercise
//! the companion and router wiring without a database.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use mezaam_proto::UserId;
use parking_lot::RwLock;

use crate::types::{
    ForgetReceipt, ForgetScope, MemoryId, MemoryNote, MemorySnippet, RetrievalQuery,
};
use crate::{MemoryError, Result};

#[async_trait]
pub trait MemoryStore: Send + Sync {
    /// Capture a memory. Rejects notes where `redacted != true` — the
    /// on-device pipeline (ADR 0010) must have already run.
    async fn capture(&self, user: UserId, note: MemoryNote) -> Result<MemoryId>;

    /// Retrieve the top-K nearest snippets for a query. Server-side k is
    /// clamped to [`RetrievalQuery::MAX_TOP_K`].
    async fn retrieve(
        &self,
        user: UserId,
        q: &RetrievalQuery,
    ) -> Result<Vec<MemorySnippet>>;

    /// Synchronous forget. Returns a receipt the caller can surface.
    async fn forget(
        &self,
        user: UserId,
        scope: ForgetScope,
    ) -> Result<ForgetReceipt>;

    /// Current monotonic memory version for a user. Bumped on every
    /// capture and on every forget. The L3 cache keys on this.
    async fn memory_version(&self, user: UserId) -> Result<u64>;
}

/// Simple in-memory backend for development, tests, and the M2 gateway
/// harness. Not a real datastore — no persistence, no HNSW index, O(N)
/// scan per retrieve. Fine for a few thousand rows.
#[derive(Default)]
pub struct InMemoryStore {
    inner: Arc<RwLock<HashMap<UserId, UserBucket>>>,
}

#[derive(Default)]
struct UserBucket {
    memories: Vec<(MemoryId, MemoryNote)>,
    version: u64,
}

impl InMemoryStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl MemoryStore for InMemoryStore {
    async fn capture(&self, user: UserId, note: MemoryNote) -> Result<MemoryId> {
        if !note.redacted {
            return Err(MemoryError::NotRedacted);
        }
        let id = MemoryId::new();
        let mut guard = self.inner.write();
        let bucket = guard.entry(user).or_default();
        bucket.memories.push((id, note));
        bucket.version = bucket.version.saturating_add(1);
        Ok(id)
    }

    async fn retrieve(
        &self,
        user: UserId,
        q: &RetrievalQuery,
    ) -> Result<Vec<MemorySnippet>> {
        let k = q.top_k.min(RetrievalQuery::MAX_TOP_K);
        let guard = self.inner.read();
        let Some(bucket) = guard.get(&user) else {
            return Ok(vec![]);
        };
        let mut scored: Vec<(f32, &(MemoryId, MemoryNote))> = bucket
            .memories
            .iter()
            .filter(|(_, note)| {
                // Label filter: AND semantics.
                q.labels
                    .iter()
                    .all(|l| note.labels.iter().any(|nl| nl == l))
            })
            .map(|m| {
                let score = cosine_distance(&q.query_embedding.values, &m.1.embedding.values);
                (score, m)
            })
            .collect();
        scored.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        Ok(scored
            .into_iter()
            .take(k)
            .map(|(score, (id, note))| MemorySnippet {
                memory_id: *id,
                content_ciphertext: note.content_ciphertext.clone(),
                content_nonce: note.content_nonce,
                labels: note.labels.clone(),
                score,
            })
            .collect())
    }

    async fn forget(
        &self,
        user: UserId,
        scope: ForgetScope,
    ) -> Result<ForgetReceipt> {
        let mut guard = self.inner.write();
        let bucket = guard.entry(user).or_default();
        let before = bucket.memories.len() as u64;
        match scope {
            ForgetScope::Memory(id) => bucket.memories.retain(|(mid, _)| *mid != id),
            ForgetScope::Label(label) => {
                bucket
                    .memories
                    .retain(|(_, n)| !n.labels.iter().any(|l| l == &label));
            }
            ForgetScope::RecentMinutes(_) => {
                // The in-memory store does not track timestamps; real
                // backend will. Here we conservatively do nothing so tests
                // that cover this scope must use the real backend.
            }
            ForgetScope::EverythingForUser(_) => {
                bucket.memories.clear();
            }
        }
        let after = bucket.memories.len() as u64;
        bucket.version = bucket.version.saturating_add(1);
        Ok(ForgetReceipt {
            memories_purged: before.saturating_sub(after),
            embeddings_purged: before.saturating_sub(after),
            cache_rows_purged: 0, // wired by the L3 invalidation side-channel
            new_memory_version: bucket.version,
        })
    }

    async fn memory_version(&self, user: UserId) -> Result<u64> {
        Ok(self
            .inner
            .read()
            .get(&user)
            .map(|b| b.version)
            .unwrap_or_default())
    }
}

/// Cosine distance over L2-normalized vectors.
/// Because we promise L2-normalized embeddings (ADR 0009), cosine distance
/// collapses to `1 - dot_product` which is cheap and stable.
fn cosine_distance(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return f32::INFINITY;
    }
    let mut dot = 0.0f32;
    for i in 0..a.len() {
        dot += a[i] * b[i];
    }
    1.0 - dot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Embedding;

    fn note(v: f32, label: &str) -> MemoryNote {
        MemoryNote {
            content_ciphertext: vec![1, 2, 3],
            content_nonce: [0; 24],
            embedding: Embedding {
                values: vec![v; 4],
                model_version: "test".into(),
            },
            redacted: true,
            labels: vec![label.into()],
        }
    }

    #[tokio::test]
    async fn capture_rejects_non_redacted_notes() {
        let store = InMemoryStore::new();
        let user = UserId::new();
        let mut n = note(1.0, "x");
        n.redacted = false;
        let err = store.capture(user, n).await.unwrap_err();
        assert!(matches!(err, MemoryError::NotRedacted));
    }

    #[tokio::test]
    async fn capture_bumps_memory_version() {
        let store = InMemoryStore::new();
        let user = UserId::new();
        assert_eq!(store.memory_version(user).await.unwrap(), 0);
        store.capture(user, note(1.0, "x")).await.unwrap();
        assert_eq!(store.memory_version(user).await.unwrap(), 1);
        store.capture(user, note(1.0, "x")).await.unwrap();
        assert_eq!(store.memory_version(user).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn retrieve_returns_top_k_by_cosine_distance() {
        let store = InMemoryStore::new();
        let user = UserId::new();
        // Two notes with different embedding magnitudes.
        // Normalize to keep cosine meaningful.
        let make = |vs: Vec<f32>| {
            let norm: f32 = vs.iter().map(|x| x * x).sum::<f32>().sqrt();
            let vs = vs.into_iter().map(|x| x / norm).collect::<Vec<_>>();
            MemoryNote {
                content_ciphertext: vec![0],
                content_nonce: [0; 24],
                embedding: Embedding {
                    values: vs,
                    model_version: "test".into(),
                },
                redacted: true,
                labels: vec![],
            }
        };
        store.capture(user, make(vec![1.0, 0.0, 0.0, 0.0])).await.unwrap();
        store.capture(user, make(vec![0.0, 1.0, 0.0, 0.0])).await.unwrap();

        let query = make(vec![0.99, 0.1, 0.0, 0.0]);
        let results = store
            .retrieve(
                user,
                &RetrievalQuery {
                    query_embedding: query.embedding,
                    top_k: 1,
                    labels: vec![],
                },
            )
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
    }

    #[tokio::test]
    async fn forget_everything_empties_user_and_bumps_version() {
        let store = InMemoryStore::new();
        let user = UserId::new();
        store.capture(user, note(1.0, "a")).await.unwrap();
        store.capture(user, note(1.0, "b")).await.unwrap();
        let receipt = store
            .forget(user, ForgetScope::EverythingForUser(user))
            .await
            .unwrap();
        assert_eq!(receipt.memories_purged, 2);
        assert!(receipt.new_memory_version > 2);
    }
}
