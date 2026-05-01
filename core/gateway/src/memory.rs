//! Memory HTTP surface.
//!
//! Four endpoints back the M2 memory spine:
//! * `POST /v1/memory/capture` — server-side redaction invariant check + store.
//! * `POST /v1/memory/retrieve` — top-k nearest snippets for the given query.
//! * `POST /v1/memory/forget` — synchronous purge; returns a forget receipt.
//! * `POST /v1/memory/version` — current `memory_version` for a user (used by
//!   the client to key L3 lookups, see `docs/02-cache-architecture.md`).
//!
//! These are the *contract* endpoints. The real backing store is still the
//! in-memory reference impl; the pgvector + AGE impl (ADR 0008) lands
//! behind the same [`mezaam_memory::MemoryStore`] trait. The HTTP surface
//! does not change.
//!
//! Invariant enforced here (belt-and-braces with the client): every
//! incoming note passes through [`mezaam_memory::check_redaction`] before
//! reaching the store. A failing check returns `400` with the specific
//! violation category — plaintext never enters the store's address space.

use axum::{extract::State, http::StatusCode, Json};
use mezaam_memory::{
    check_redaction, ForgetReceipt, ForgetScope, MemoryError, MemoryId, MemoryNote, MemorySnippet,
    RedactionCheck, RetrievalQuery,
};
use mezaam_proto::UserId;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::app::AppState;

// ------------------------------- DTOs --------------------------------------

#[derive(Debug, Deserialize)]
pub struct CaptureRequest {
    pub user_id: UserId,
    pub note: MemoryNote,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CaptureResponse {
    pub memory_id: MemoryId,
    pub memory_version: u64,
}

#[derive(Debug, Deserialize)]
pub struct RetrieveRequest {
    pub user_id: UserId,
    pub query: RetrievalQuery,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RetrieveResponse {
    pub snippets: Vec<MemorySnippet>,
    pub memory_version: u64,
}

#[derive(Debug, Deserialize)]
pub struct ForgetRequest {
    pub user_id: UserId,
    pub scope: ForgetScope,
}

#[derive(Debug, Deserialize)]
pub struct VersionRequest {
    pub user_id: UserId,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VersionResponse {
    pub user_id: UserId,
    pub memory_version: u64,
}

// ---------------------------- Handlers -------------------------------------

pub async fn handle_capture(
    State(state): State<AppState>,
    Json(req): Json<CaptureRequest>,
) -> Result<Json<CaptureResponse>, (StatusCode, String)> {
    // Invariant: the server refuses to store anything without evidence the
    // client ran the ADR 0010 redaction pipeline. The store also checks
    // `redacted`, but we additionally verify ciphertext length, embedding
    // shape, and label shape here — failing fast with a 400 makes client
    // bugs loud.
    let rc = check_redaction(&req.note);
    if !rc.is_ok() {
        return Err(bad_redaction(&rc));
    }

    let id = state
        .memory
        .capture(req.user_id, req.note)
        .await
        .map_err(memory_err_to_http)?;
    let version = state
        .memory
        .memory_version(req.user_id)
        .await
        .map_err(memory_err_to_http)?;
    info!(%req.user_id, memory_version = version, "memory captured");
    Ok(Json(CaptureResponse {
        memory_id: id,
        memory_version: version,
    }))
}

pub async fn handle_retrieve(
    State(state): State<AppState>,
    Json(req): Json<RetrieveRequest>,
) -> Result<Json<RetrieveResponse>, (StatusCode, String)> {
    // The query's embedding is assumed to have been computed on-device over
    // a redacted query string. We don't enforce this here — retrieval uses
    // cosine distance, so a malformed embedding only produces bad results,
    // not a privacy leak. But dimension mismatches we do catch.
    if req.query.query_embedding.values.len() != mezaam_memory::Embedding::DIM {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "query embedding dim {} != expected {}",
                req.query.query_embedding.values.len(),
                mezaam_memory::Embedding::DIM
            ),
        ));
    }
    let snippets = state
        .memory
        .retrieve(req.user_id, &req.query)
        .await
        .map_err(memory_err_to_http)?;
    let version = state
        .memory
        .memory_version(req.user_id)
        .await
        .map_err(memory_err_to_http)?;
    Ok(Json(RetrieveResponse {
        snippets,
        memory_version: version,
    }))
}

pub async fn handle_forget(
    State(state): State<AppState>,
    Json(req): Json<ForgetRequest>,
) -> Result<Json<ForgetReceipt>, (StatusCode, String)> {
    // Forget is first-class — synchronous purge with a receipt. The receipt
    // carries `new_memory_version`, which the client uses to invalidate any
    // L3 entries keyed under the prior version (see docs/02-cache-*).
    let receipt = state
        .memory
        .forget(req.user_id, req.scope)
        .await
        .map_err(memory_err_to_http)?;
    info!(
        %req.user_id,
        memories_purged = receipt.memories_purged,
        new_version = receipt.new_memory_version,
        "forget completed",
    );
    Ok(Json(receipt))
}

pub async fn handle_version(
    State(state): State<AppState>,
    Json(req): Json<VersionRequest>,
) -> Result<Json<VersionResponse>, (StatusCode, String)> {
    let v = state
        .memory
        .memory_version(req.user_id)
        .await
        .map_err(memory_err_to_http)?;
    Ok(Json(VersionResponse {
        user_id: req.user_id,
        memory_version: v,
    }))
}

// ---------------------------- Helpers --------------------------------------

fn bad_redaction(rc: &RedactionCheck) -> (StatusCode, String) {
    // Mirror the RedactionCheck variants into specific 400s. The messages
    // are intentionally machine-readable (short tags) so the client can
    // branch on them without parsing English.
    let msg = match rc {
        RedactionCheck::Ok => "ok".to_string(),
        RedactionCheck::NotMarkedRedacted => "redaction/not-marked".to_string(),
        RedactionCheck::SuspiciousCiphertext => "redaction/ciphertext-too-small".to_string(),
        RedactionCheck::WrongEmbeddingDim => "redaction/embedding-dim".to_string(),
        RedactionCheck::EmbeddingNotNormalized => "redaction/embedding-not-normalized".to_string(),
        RedactionCheck::LabelLooksLikePII { offending_label } => {
            format!("redaction/label-pii:{offending_label}")
        }
    };
    warn!(%msg, "capture rejected by server-side redaction invariant");
    (StatusCode::BAD_REQUEST, msg)
}

fn memory_err_to_http(e: MemoryError) -> (StatusCode, String) {
    match e {
        MemoryError::NotFound => (StatusCode::NOT_FOUND, e.to_string()),
        MemoryError::NotRedacted
        | MemoryError::SuspiciousCiphertext(_)
        | MemoryError::WrongEmbeddingDim(_, _)
        | MemoryError::EmbeddingNotNormalized
        | MemoryError::LabelLooksLikePII(_) => (StatusCode::BAD_REQUEST, e.to_string()),
        MemoryError::Backend(_) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use mezaam_memory::{Embedding, MemoryNote};
    use tower::util::ServiceExt;

    // Shared fixture — built by crate::app::tests::state() so every
    // handler test agrees on backends.
    fn state() -> AppState {
        crate::app::tests::state()
    }

    fn unit_embedding() -> Embedding {
        let mut v = vec![0.0; Embedding::DIM];
        v[0] = 1.0;
        Embedding {
            values: v,
            model_version: "bge-small-en-v1.5".into(),
        }
    }

    fn good_note() -> MemoryNote {
        MemoryNote {
            content_ciphertext: vec![0u8; 32],
            content_nonce: [0; 24],
            embedding: unit_embedding(),
            redacted: true,
            labels: vec!["trip".into()],
        }
    }

    async fn post_json(
        app: axum::Router,
        uri: &str,
        body: serde_json::Value,
    ) -> (StatusCode, Vec<u8>) {
        let resp = app
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 256 * 1024)
            .await
            .unwrap()
            .to_vec();
        (status, bytes)
    }

    #[tokio::test]
    async fn capture_roundtrip_and_version_bumps() {
        let app = crate::app::build_app(state());
        let user = UserId::new();

        // Check version is 0 before any capture.
        let (st, body) = post_json(
            app.clone(),
            "/v1/memory/version",
            serde_json::json!({ "user_id": user }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let v: VersionResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(v.memory_version, 0);

        // Capture a good note.
        let (st, body) = post_json(
            app.clone(),
            "/v1/memory/capture",
            serde_json::json!({ "user_id": user, "note": good_note() }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "body: {}",
            String::from_utf8_lossy(&body)
        );
        let c: CaptureResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(c.memory_version, 1);

        // Retrieve it.
        let (st, body) = post_json(
            app,
            "/v1/memory/retrieve",
            serde_json::json!({
                "user_id": user,
                "query": {
                    "query_embedding": unit_embedding(),
                    "top_k": 6,
                    "labels": [],
                },
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let r: RetrieveResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(r.snippets.len(), 1);
        assert_eq!(r.memory_version, 1);
    }

    #[tokio::test]
    async fn capture_rejects_non_redacted_note_with_400() {
        let app = crate::app::build_app(state());
        let user = UserId::new();
        let mut note = good_note();
        note.redacted = false;
        let (st, body) = post_json(
            app,
            "/v1/memory/capture",
            serde_json::json!({ "user_id": user, "note": note }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let msg = String::from_utf8_lossy(&body);
        assert!(msg.contains("redaction/not-marked"), "got: {msg}");
    }

    #[tokio::test]
    async fn capture_rejects_suspicious_ciphertext() {
        let app = crate::app::build_app(state());
        let user = UserId::new();
        let mut note = good_note();
        note.content_ciphertext = vec![1, 2]; // too small
        let (st, body) = post_json(
            app,
            "/v1/memory/capture",
            serde_json::json!({ "user_id": user, "note": note }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let msg = String::from_utf8_lossy(&body);
        assert!(msg.contains("ciphertext-too-small"), "got: {msg}");
    }

    #[tokio::test]
    async fn capture_rejects_label_that_looks_like_pii() {
        let app = crate::app::build_app(state());
        let user = UserId::new();
        let mut note = good_note();
        note.labels.push("alice@example.com".into());
        let (st, body) = post_json(
            app,
            "/v1/memory/capture",
            serde_json::json!({ "user_id": user, "note": note }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let msg = String::from_utf8_lossy(&body);
        assert!(msg.contains("label-pii"), "got: {msg}");
    }

    #[tokio::test]
    async fn forget_everything_returns_receipt_and_bumps_version() {
        let app = crate::app::build_app(state());
        let user = UserId::new();

        // Seed two notes.
        for _ in 0..2 {
            let (st, _) = post_json(
                app.clone(),
                "/v1/memory/capture",
                serde_json::json!({ "user_id": user, "note": good_note() }),
            )
            .await;
            assert_eq!(st, StatusCode::OK);
        }
        let (st, body) = post_json(
            app.clone(),
            "/v1/memory/forget",
            serde_json::json!({
                "user_id": user,
                "scope": { "everything_for_user": user },
            }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "body: {}",
            String::from_utf8_lossy(&body)
        );
        let receipt: ForgetReceipt = serde_json::from_slice(&body).unwrap();
        assert_eq!(receipt.memories_purged, 2);
        assert!(receipt.new_memory_version > 2);
    }

    #[tokio::test]
    async fn retrieve_rejects_wrong_dim_embedding_with_400() {
        let app = crate::app::build_app(state());
        let user = UserId::new();
        let (st, _) = post_json(
            app,
            "/v1/memory/retrieve",
            serde_json::json!({
                "user_id": user,
                "query": {
                    "query_embedding": {
                        "values": [1.0, 0.0, 0.0],
                        "model_version": "wrong",
                    },
                    "top_k": 3,
                    "labels": [],
                },
            }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }
}
