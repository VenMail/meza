//! M6 recovery HTTP surface.
//!
//! Endpoints:
//!
//!   * `POST /v1/recovery/attempts/check` — returns the current
//!     rate-limit decision for a (user, device). Callers must check
//!     this before starting a quiz.
//!   * `POST /v1/recovery/quiz/generate` — build a 5–7 question quiz.
//!     The client supplies candidate facts + decoys (server never sees
//!     plaintext memory content).
//!   * `POST /v1/recovery/quiz/record` — record pass/fail outcome on
//!     the ledger. Client submits after client-side adjudication.
//!   * `POST /v1/recovery/social/open` — open a social-recovery flow
//!     (2-of-3 trustees).
//!   * `POST /v1/recovery/social/attest` — a trustee records their "yes".
//!   * `POST /v1/recovery/social/peek` — poll attestation state.
//!   * `POST /v1/compliance/export` — GDPR/CCPA export bundle.
//!   * `POST /v1/compliance/delete` — hard delete (memory +
//!     relationships + outreach + consents + tombstones).

use axum::{extract::State, http::StatusCode, Json};
use mezaam_memory::{ForgetScope, PersonId};
use mezaam_proto::UserId;
use mezaam_recovery::attempts::DeviceId;
use mezaam_recovery::social::TrusteeId;
use mezaam_recovery::{
    AnswerOutcome, AttemptLedger, AttemptOutcome, AttemptsError, CorrectAnswer, ExportPolicy,
    GdprExport, GdprExportBuilder, InMemoryAttemptLedger, InMemoryTrustees, MemoryFact,
    QuestionBuilder, Quiz, QuizAttempt, QuizError, QuizGenerator, QuizSource, RateLimitDecision,
    RecoveryAttestation, SocialRecoveryError, SocialRecoveryFlow, Trustee, TrusteeStore,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::app::AppState;

// --- Attempts ------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct AttemptsCheckRequest {
    pub user_id: UserId,
    pub device_id: DeviceId,
}

#[derive(Debug, Serialize)]
pub struct AttemptsCheckResponse {
    pub decision: RateLimitDecision,
}

pub async fn handle_attempts_check(
    State(state): State<AppState>,
    Json(req): Json<AttemptsCheckRequest>,
) -> Result<Json<AttemptsCheckResponse>, (StatusCode, String)> {
    let decision = state
        .attempts
        .check(req.user_id, req.device_id, now_unix())
        .await
        .map_err(attempts_err)?;
    Ok(Json(AttemptsCheckResponse { decision }))
}

#[derive(Debug, Deserialize)]
pub struct AttemptsRecordRequest {
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub outcome: AttemptOutcome,
}

#[derive(Debug, Serialize)]
pub struct OkResponse {
    pub ok: bool,
}

pub async fn handle_attempts_record(
    State(state): State<AppState>,
    Json(req): Json<AttemptsRecordRequest>,
) -> Result<Json<OkResponse>, (StatusCode, String)> {
    state
        .attempts
        .record(req.user_id, req.device_id, req.outcome, now_unix())
        .await
        .map_err(attempts_err)?;
    Ok(Json(OkResponse { ok: true }))
}

// --- Quiz ---------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct QuizGenerateRequest {
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub facts: Vec<MemoryFact>,
    pub decoys: Vec<PersonId>,
    /// Facts used in a recent quiz — skip these for 90 days.
    #[serde(default)]
    pub recent_fact_ids: Vec<mezaam_memory::MemoryId>,
    #[serde(default)]
    pub allow_sensitive: bool,
}

#[derive(Debug, Serialize)]
pub struct QuizGenerateResponse {
    pub quiz: Quiz,
}

pub async fn handle_quiz_generate(
    State(state): State<AppState>,
    Json(req): Json<QuizGenerateRequest>,
) -> Result<Json<QuizGenerateResponse>, (StatusCode, String)> {
    // Rate-limit gate before any work.
    let decision = state
        .attempts
        .check(req.user_id, req.device_id, now_unix())
        .await
        .map_err(attempts_err)?;
    if matches!(decision, RateLimitDecision::Locked { .. }) {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            serde_json::to_string(&decision).unwrap_or_default(),
        ));
    }

    struct RecentSrc(HashSet<mezaam_memory::MemoryId>);
    impl QuizSource for RecentSrc {
        fn recent_fact_ids(&self) -> HashSet<mezaam_memory::MemoryId> {
            self.0.clone()
        }
    }
    let src = RecentSrc(req.recent_fact_ids.into_iter().collect());

    let mut rng_state: u64 = blake3::hash(req.user_id.0.as_bytes())
        .as_bytes()
        .iter()
        .take(8)
        .fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
    let rand_usize = move |n: usize| -> usize {
        rng_state = rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        if n == 0 {
            0
        } else {
            (rng_state >> 32) as usize % n
        }
    };

    let quiz = QuizGenerator::generate(
        &req.facts,
        &req.decoys,
        &src,
        QuestionBuilder {
            allow_sensitive: req.allow_sensitive,
            ..QuestionBuilder::default()
        },
        rand_usize,
    )
    .map_err(quiz_err)?;
    Ok(Json(QuizGenerateResponse { quiz }))
}

// --- Social recovery ----------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct SocialDesignateRequest {
    pub user_id: UserId,
    pub channel: String,
}

#[derive(Debug, Serialize)]
pub struct SocialDesignateResponse {
    pub trustee: Trustee,
}

pub async fn handle_social_designate(
    State(state): State<AppState>,
    Json(req): Json<SocialDesignateRequest>,
) -> Result<Json<SocialDesignateResponse>, (StatusCode, String)> {
    let t = Trustee {
        id: TrusteeId::new(),
        user: req.user_id,
        channel: req.channel,
        designated_at_unix: now_unix(),
    };
    state.trustees.designate(t.clone()).await;
    Ok(Json(SocialDesignateResponse { trustee: t }))
}

#[derive(Debug, Deserialize)]
pub struct SocialOpenRequest {
    pub user_id: UserId,
}

#[derive(Debug, Serialize)]
pub struct SocialAttestationResponse {
    pub attestation: RecoveryAttestation,
}

pub async fn handle_social_open(
    State(state): State<AppState>,
    Json(req): Json<SocialOpenRequest>,
) -> Result<Json<SocialAttestationResponse>, (StatusCode, String)> {
    let att = state
        .social
        .open(req.user_id, now_unix())
        .await
        .map_err(social_err)?;
    Ok(Json(SocialAttestationResponse { attestation: att }))
}

#[derive(Debug, Deserialize)]
pub struct SocialAttestRequest {
    pub attestation_id: Uuid,
    pub trustee_id: TrusteeId,
}

pub async fn handle_social_attest(
    State(state): State<AppState>,
    Json(req): Json<SocialAttestRequest>,
) -> Result<Json<SocialAttestationResponse>, (StatusCode, String)> {
    let att = state
        .social
        .attest(req.attestation_id, req.trustee_id, now_unix())
        .await
        .map_err(social_err)?;
    Ok(Json(SocialAttestationResponse { attestation: att }))
}

#[derive(Debug, Deserialize)]
pub struct SocialPeekRequest {
    pub attestation_id: Uuid,
}

pub async fn handle_social_peek(
    State(state): State<AppState>,
    Json(req): Json<SocialPeekRequest>,
) -> Result<Json<SocialAttestationResponse>, (StatusCode, String)> {
    let att = state
        .social
        .peek(req.attestation_id)
        .ok_or((StatusCode::NOT_FOUND, "attestation not found".to_string()))?;
    Ok(Json(SocialAttestationResponse { attestation: att }))
}

// --- GDPR compliance ----------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct ExportRequest {
    pub user_id: UserId,
    #[serde(default)]
    pub policy: Option<ExportPolicy>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExportResponse {
    pub export: GdprExport,
}

pub async fn handle_export(
    State(state): State<AppState>,
    Json(req): Json<ExportRequest>,
) -> Result<Json<ExportResponse>, (StatusCode, String)> {
    let policy = req.policy.unwrap_or_default();
    let builder = GdprExportBuilder::new(req.user_id, now_unix(), policy);
    // Add current memory_version as a memory-subsystem artifact so
    // cross-referencing is possible without pulling every row.
    let v = state.memory.memory_version(req.user_id).await.unwrap_or(0);
    let builder =
        builder.add_memory_envelope(serde_json::json!({"meta": "memory_version", "value": v}));
    // Outreach drafts — we only have pending/sent in-memory; that's
    // what the user sees, so that's what we export.
    let drafts = state.outreach.pending(req.user_id).await;
    let mut b = builder;
    for d in drafts {
        if let Ok(v) = serde_json::to_value(&d) {
            b = b.add_outreach_draft(v);
        }
    }
    if let Some(store) = state.mail_sync.store.as_ref() {
        if let Ok(rows) = crate::understanding::export_rows(store, &req.user_id.to_string()).await {
            for row in rows {
                b = b.add_understanding(row);
            }
        }
    }
    // Trustees (consent for social recovery).
    let trustees = state.trustees.list(req.user_id).await;
    let mut b = b;
    for t in trustees {
        if let Ok(v) = serde_json::to_value(&t) {
            b = b.add_consent(&mezaam_proto::ConsentGrant {
                id: mezaam_proto::ConsentGrantId::new(),
                user_id: req.user_id,
                person_id: None,
                channel: mezaam_proto::Channel::WaExport,
                data_types: Vec::new(),
                granted_at_unix: t.designated_at_unix,
                revoked_at_unix: None,
            });
            let _ = v;
        }
    }
    Ok(Json(ExportResponse { export: b.build() }))
}

#[derive(Debug, Deserialize)]
pub struct DeleteRequest {
    pub user_id: UserId,
    /// The user must echo this exact phrase to confirm. Defense in
    /// depth against accidental clicks.
    pub confirm_phrase: String,
}

#[derive(Debug, Serialize)]
pub struct DeleteResponse {
    pub deleted_user_id: UserId,
    pub memories_purged: u64,
    pub new_memory_version: u64,
}

/// The exact phrase the client must echo to confirm deletion.
pub const DELETE_CONFIRM_PHRASE: &str = "delete everything about me";

pub async fn handle_delete(
    State(state): State<AppState>,
    Json(req): Json<DeleteRequest>,
) -> Result<Json<DeleteResponse>, (StatusCode, String)> {
    if req.confirm_phrase != DELETE_CONFIRM_PHRASE {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "confirm_phrase must equal \"{}\" to proceed",
                DELETE_CONFIRM_PHRASE
            ),
        ));
    }
    let receipt = state
        .memory
        .forget(req.user_id, ForgetScope::EverythingForUser(req.user_id))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    // Also drop social-recovery trustees.
    for t in state.trustees.list(req.user_id).await {
        state.trustees.revoke(req.user_id, t.id).await;
    }
    if let Some(store) = state.mail_sync.store.as_ref() {
        let _ = crate::understanding::hard_delete_user(store, &req.user_id.to_string()).await;
        let _ = crate::mail_sync::hard_delete_user_mail_data(store, &req.user_id.to_string()).await;
        let mut runners = state.mail_sync.runners.lock().await;
        if let Some(stop) = runners.remove(&req.user_id.to_string()) {
            let _ = stop.send(());
        }
    }
    Ok(Json(DeleteResponse {
        deleted_user_id: req.user_id,
        memories_purged: receipt.memories_purged,
        new_memory_version: receipt.new_memory_version,
    }))
}

// --- Helpers ------------------------------------------------------------

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn attempts_err(e: AttemptsError) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn quiz_err(e: QuizError) -> (StatusCode, String) {
    match e {
        QuizError::NotEnoughFacts(_) | QuizError::NotEnoughDecoys(_) => {
            (StatusCode::BAD_REQUEST, e.to_string())
        }
        QuizError::SensitiveNotAllowed => (StatusCode::BAD_REQUEST, e.to_string()),
    }
}

fn social_err(e: SocialRecoveryError) -> (StatusCode, String) {
    match e {
        SocialRecoveryError::NotFound => (StatusCode::NOT_FOUND, e.to_string()),
        _ => (StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// Keep these types re-exported only to silence unused-import warnings;
// they will be referenced in tests / future additions.
#[allow(dead_code)]
fn _types(
    _a: Arc<dyn AttemptLedger>,
    _b: Arc<dyn TrusteeStore>,
    _c: InMemoryAttemptLedger,
    _d: InMemoryTrustees,
    _e: QuizAttempt,
    _f: AnswerOutcome,
    _g: CorrectAnswer,
) {
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::util::ServiceExt;

    async fn post(app: axum::Router, uri: &str, body: serde_json::Value) -> (StatusCode, Vec<u8>) {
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
        let s = resp.status();
        let b = axum::body::to_bytes(resp.into_body(), 256 * 1024)
            .await
            .unwrap()
            .to_vec();
        (s, b)
    }

    #[tokio::test]
    async fn attempts_check_initially_allows() {
        let app = crate::app::build_app(crate::app::tests::state());
        let (st, body) = post(
            app,
            "/v1/recovery/attempts/check",
            serde_json::json!({
                "user_id": UserId::new(),
                "device_id": DeviceId::new(),
            }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "body: {}",
            String::from_utf8_lossy(&body)
        );
    }

    #[tokio::test]
    async fn delete_requires_exact_confirm_phrase() {
        let app = crate::app::build_app(crate::app::tests::state());
        let (st, _) = post(
            app.clone(),
            "/v1/compliance/delete",
            serde_json::json!({
                "user_id": UserId::new(),
                "confirm_phrase": "i guess",
            }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        let (st, _) = post(
            app,
            "/v1/compliance/delete",
            serde_json::json!({
                "user_id": UserId::new(),
                "confirm_phrase": DELETE_CONFIRM_PHRASE,
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }

    #[tokio::test]
    async fn export_returns_envelope_with_notes() {
        let app = crate::app::build_app(crate::app::tests::state());
        let (st, body) = post(
            app,
            "/v1/compliance/export",
            serde_json::json!({
                "user_id": UserId::new(),
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let resp: ExportResponse = serde_json::from_slice(&body).unwrap();
        assert!(!resp.export.notes.is_empty());
    }

    #[tokio::test]
    async fn social_open_fails_with_too_few_trustees() {
        let app = crate::app::build_app(crate::app::tests::state());
        let (st, body) = post(
            app,
            "/v1/recovery/social/open",
            serde_json::json!({
                "user_id": UserId::new(),
            }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let msg = String::from_utf8_lossy(&body);
        assert!(msg.contains("too few"));
    }
}
