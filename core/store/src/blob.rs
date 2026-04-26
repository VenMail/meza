//! Attachment blob storage.
//!
//! Mail / skill attachments never live inside SQLite — the per-user
//! file would bloat fast. Instead we store bytes in object storage
//! (MinIO in dev; S3-compatible in prod) and keep only metadata +
//! `object_url` in the tenant `attachment_meta` table.
//!
//! This module provides:
//!
//!   * [`BlobStore`]            — small trait with put / get / presigned.
//!   * [`FilesystemBlobStore`]  — in-process disk impl for dev /
//!     air-gapped setups. Writes under `$data_dir/blobs/<key>` and
//!     returns `file://` URLs.
//!   * [`S3BlobStore`]          — real S3-compatible impl backed by
//!     `rust-s3`. Reads config from `MINIO_*` or `MEZAAM_S3_*` /
//!     `AWS_*` env vars.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use s3::{creds::Credentials, Bucket, Region};

use crate::{StoreError, StoreResult};

#[async_trait]
pub trait BlobStore: Send + Sync {
    /// Upload `bytes` at `key`, returning a stable URL usable by the
    /// client to fetch the blob (presigned or public depending on impl).
    async fn put(&self, key: &str, bytes: &[u8], content_type: &str) -> StoreResult<String>;

    /// Stream a blob back. Returns the raw bytes; callers handle
    /// caching / disk writing on the client.
    async fn get(&self, key: &str) -> StoreResult<Vec<u8>>;

    /// Short-lived URL (`ttl_seconds`) the client can fetch without
    /// server-side proxying. Impls that don't support presigned URLs
    /// return the same URL [`put`] returned.
    async fn presigned_get(&self, key: &str, ttl_seconds: i64) -> StoreResult<String>;

    /// Short-lived PUT URL so clients upload directly to storage. Impls
    /// without presign support error out — the client falls back to
    /// proxying through the gateway `/v1/attachments/upload` endpoint.
    async fn presigned_put(&self, key: &str, ttl_seconds: i64) -> StoreResult<String>;

    /// Delete a blob. Idempotent — a missing key is not an error.
    async fn delete(&self, key: &str) -> StoreResult<()>;
}

/// Content-addressed key shape: `tenant/<user_id>/<sha256>/<filename>`.
pub fn key_for(user_id: &str, sha256: &str, filename: &str) -> String {
    let safe = filename
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    format!("tenant/{user_id}/{sha256}/{safe}")
}

/// Hex SHA-256 of `bytes`. Exposed so the gateway can precompute a key
/// before calling [`BlobStore::put`].
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

// ── Filesystem impl ──────────────────────────────────────────────────────────

pub struct FilesystemBlobStore {
    root: PathBuf,
    base_url: String,
}

impl FilesystemBlobStore {
    pub async fn new(data_dir: &Path) -> StoreResult<Self> {
        let root = data_dir.join("blobs");
        tokio::fs::create_dir_all(&root).await?;
        let base_url = format!("file://{}", root.display()).replace('\\', "/");
        Ok(Self { root, base_url })
    }

    fn path_for(&self, key: &str) -> PathBuf {
        // Two-level shard so directory listings stay small.
        let safe: String = key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' || c == '/' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.root.join(safe.trim_start_matches('/'))
    }
}

#[async_trait]
impl BlobStore for FilesystemBlobStore {
    async fn put(&self, key: &str, bytes: &[u8], _content_type: &str) -> StoreResult<String> {
        let path = self.path_for(key);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&path, bytes).await?;
        Ok(format!("{}/{key}", self.base_url))
    }

    async fn get(&self, key: &str) -> StoreResult<Vec<u8>> {
        Ok(tokio::fs::read(self.path_for(key)).await?)
    }

    async fn presigned_get(&self, key: &str, _ttl_seconds: i64) -> StoreResult<String> {
        Ok(format!("{}/{key}", self.base_url))
    }

    async fn presigned_put(&self, _key: &str, _ttl_seconds: i64) -> StoreResult<String> {
        Err(StoreError::Config(
            "FilesystemBlobStore does not support presigned PUT (use the /v1/attachments/upload \
             proxy instead)."
                .into(),
        ))
    }

    async fn delete(&self, key: &str) -> StoreResult<()> {
        let path = self.path_for(key);
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

// ── S3 impl (real, MinIO-compatible) ─────────────────────────────────────────

/// S3 / MinIO-compatible store backed by `rust-s3`. Uses **path-style**
/// addressing so MinIO's `http://host:9100/bucket/key` shape works out
/// of the box; for AWS S3 set `S3_VIRTUAL_HOSTED=1` to switch.
#[derive(Clone)]
pub struct S3BlobStore {
    bucket: Bucket,
    endpoint: String,
    bucket_name: String,
}

impl S3BlobStore {
    pub fn from_env() -> Option<Self> {
        let endpoint = std::env::var("MINIO_ENDPOINT")
            .or_else(|_| std::env::var("MEZAAM_S3_ENDPOINT"))
            .or_else(|_| std::env::var("S3_ENDPOINT"))
            .ok()?;
        let bucket_name = std::env::var("MINIO_BUCKET")
            .or_else(|_| std::env::var("MEZAAM_S3_BUCKET"))
            .or_else(|_| std::env::var("S3_BUCKET"))
            .ok()?;
        let access_key = std::env::var("MINIO_ACCESS_KEY")
            .or_else(|_| std::env::var("MEZAAM_S3_ACCESS_KEY"))
            .or_else(|_| std::env::var("AWS_ACCESS_KEY_ID"))
            .ok()?;
        let secret_key = std::env::var("MINIO_SECRET_KEY")
            .or_else(|_| std::env::var("MEZAAM_S3_SECRET_KEY"))
            .or_else(|_| std::env::var("AWS_SECRET_ACCESS_KEY"))
            .ok()?;
        let region = std::env::var("MINIO_REGION")
            .or_else(|_| std::env::var("MEZAAM_S3_REGION"))
            .or_else(|_| std::env::var("AWS_REGION"))
            .unwrap_or_else(|_| "us-east-1".to_owned());
        let virtual_hosted = std::env::var("S3_VIRTUAL_HOSTED")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let creds = Credentials::new(Some(&access_key), Some(&secret_key), None, None, None)
            .ok()?;
        let region = Region::Custom {
            region,
            endpoint: endpoint.clone(),
        };
        let mut bucket = Bucket::new(&bucket_name, region, creds).ok()?;
        if !virtual_hosted {
            bucket.set_path_style();
        }
        Some(Self {
            bucket: *bucket,
            endpoint,
            bucket_name,
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn bucket_name(&self) -> &str {
        &self.bucket_name
    }
}

#[async_trait]
impl BlobStore for S3BlobStore {
    async fn put(&self, key: &str, bytes: &[u8], content_type: &str) -> StoreResult<String> {
        let resp = self
            .bucket
            .put_object_with_content_type(key, bytes, content_type)
            .await
            .map_err(|e| StoreError::Config(format!("s3 put: {e}")))?;
        if resp.status_code() / 100 != 2 {
            return Err(StoreError::Config(format!(
                "s3 put status {}",
                resp.status_code()
            )));
        }
        Ok(format!("{}/{}/{}", self.endpoint, self.bucket_name, key))
    }

    async fn get(&self, key: &str) -> StoreResult<Vec<u8>> {
        let resp = self
            .bucket
            .get_object(key)
            .await
            .map_err(|e| StoreError::Config(format!("s3 get: {e}")))?;
        if resp.status_code() == 404 {
            return Err(StoreError::Config(format!("blob not found: {key}")));
        }
        if resp.status_code() / 100 != 2 {
            return Err(StoreError::Config(format!(
                "s3 get status {}",
                resp.status_code()
            )));
        }
        Ok(resp.to_vec())
    }

    async fn presigned_get(&self, key: &str, ttl_seconds: i64) -> StoreResult<String> {
        let ttl = ttl_seconds.clamp(60, 7 * 24 * 60 * 60) as u32;
        self.bucket
            .presign_get(key, ttl, None)
            .await
            .map_err(|e| StoreError::Config(format!("s3 presign get: {e}")))
    }

    async fn presigned_put(&self, key: &str, ttl_seconds: i64) -> StoreResult<String> {
        let ttl = ttl_seconds.clamp(60, 24 * 60 * 60) as u32;
        self.bucket
            .presign_put(key, ttl, None, None)
            .await
            .map_err(|e| StoreError::Config(format!("s3 presign put: {e}")))
    }

    async fn delete(&self, key: &str) -> StoreResult<()> {
        let resp = self
            .bucket
            .delete_object(key)
            .await
            .map_err(|e| StoreError::Config(format!("s3 delete: {e}")))?;
        if resp.status_code() / 100 != 2 && resp.status_code() != 404 {
            return Err(StoreError::Config(format!(
                "s3 delete status {}",
                resp.status_code()
            )));
        }
        Ok(())
    }
}

// ── Factory ──────────────────────────────────────────────────────────────────

/// Pick a blob store based on environment. Preference order:
/// S3 (if configured) → filesystem fallback.
pub async fn from_env(data_dir: &Path) -> StoreResult<Arc<dyn BlobStore>> {
    if let Some(s3) = S3BlobStore::from_env() {
        tracing::info!(
            endpoint = %s3.endpoint(),
            bucket = %s3.bucket_name(),
            "blob: S3/MinIO configured"
        );
        Ok(Arc::new(s3))
    } else {
        tracing::info!(
            "blob: using filesystem blob store — set MINIO_ENDPOINT + MINIO_BUCKET + \
             MINIO_ACCESS_KEY + MINIO_SECRET_KEY to switch to S3/MinIO"
        );
        Ok(Arc::new(FilesystemBlobStore::new(data_dir).await?))
    }
}
