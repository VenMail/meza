//! M4 outreach HTTP surface.
//!
//! Five endpoints that together drive the consent-first outreach flow:
//!
//!   * `POST /v1/outreach/draft` — create a draft. Server refuses if the
//!     consent grant is missing/revoked or the body is empty, and
//!     requires an explicit `acknowledge_first_contact=true` on the
//!     user's first draft to a person.
//!   * `POST /v1/outreach/approve` — user confirmation (PendingReview →
//!     Approved).
//!   * `POST /v1/outreach/dispatch` — send an Approved draft through the
//!     configured `MessageDeliverer`.
//!   * `POST /v1/outreach/discard` — user discards a draft.
//!   * `POST /v1/outreach/pending` — list a user's PendingReview drafts.
//!
//! All five run through `mezaam_outreach::OutreachEngine`, which is the
//! ONE crate allowed to reach an outbound messaging endpoint (enforced
//! by CI).

use axum::{extract::State, http::StatusCode, Json};
use mezaam_memory::PersonId;
use mezaam_outreach::{Draft, DraftId, DraftRequest, OutreachError};
use mezaam_proto::{ConsentGrantId, UserId};
use serde::{Deserialize, Serialize};

use crate::app::AppState;

// ------------------------------- DTOs --------------------------------------

#[derive(Debug, Deserialize)]
pub struct DraftCreateRequest {
    pub user_id: UserId,
    pub person_id: PersonId,
    pub consent_grant: ConsentGrantId,
    pub body: String,
    #[serde(default)]
    pub acknowledge_first_contact: bool,
}

#[derive(Debug, Deserialize)]
pub struct DraftIdRequest {
    pub draft_id: DraftId,
}

#[derive(Debug, Deserialize)]
pub struct PendingRequest {
    pub user_id: UserId,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PendingResponse {
    pub drafts: Vec<Draft>,
}

// ---------------------------- Handlers -------------------------------------

pub async fn handle_draft_create(
    State(state): State<AppState>,
    Json(req): Json<DraftCreateRequest>,
) -> Result<Json<Draft>, (StatusCode, String)> {
    let d = state
        .outreach
        .draft(&DraftRequest {
            user: req.user_id,
            person: req.person_id,
            consent_grant: req.consent_grant,
            body: req.body,
            acknowledge_first_contact: req.acknowledge_first_contact,
        })
        .await
        .map_err(outreach_err_to_http)?;
    Ok(Json(d))
}

pub async fn handle_approve(
    State(state): State<AppState>,
    Json(req): Json<DraftIdRequest>,
) -> Result<Json<Draft>, (StatusCode, String)> {
    let d = state
        .outreach
        .approve(req.draft_id)
        .await
        .map_err(outreach_err_to_http)?;
    Ok(Json(d))
}

pub async fn handle_dispatch(
    State(state): State<AppState>,
    Json(req): Json<DraftIdRequest>,
) -> Result<Json<Draft>, (StatusCode, String)> {
    let d = state
        .outreach
        .dispatch(req.draft_id)
        .await
        .map_err(outreach_err_to_http)?;
    Ok(Json(d))
}

pub async fn handle_discard(
    State(state): State<AppState>,
    Json(req): Json<DraftIdRequest>,
) -> Result<Json<Draft>, (StatusCode, String)> {
    let d = state
        .outreach
        .discard(req.draft_id)
        .await
        .map_err(outreach_err_to_http)?;
    Ok(Json(d))
}

pub async fn handle_pending(
    State(state): State<AppState>,
    Json(req): Json<PendingRequest>,
) -> Result<Json<PendingResponse>, (StatusCode, String)> {
    let drafts = state.outreach.pending(req.user_id).await;
    Ok(Json(PendingResponse { drafts }))
}

// --- Error mapping -------------------------------------------------------

fn outreach_err_to_http(e: OutreachError) -> (StatusCode, String) {
    match &e {
        OutreachError::NotFound(_) => (StatusCode::NOT_FOUND, e.to_string()),
        OutreachError::EmptyBody
        | OutreachError::InvalidTransition { .. }
        | OutreachError::FirstContactHandshakeRequired
        | OutreachError::GrantNotActive(_) => (StatusCode::BAD_REQUEST, e.to_string()),
        OutreachError::Delivery(_) | OutreachError::Other(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use mezaam_proto::{Channel, ConsentGrant, DataType};
    use tower::util::ServiceExt;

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
        let s = resp.status();
        let b = axum::body::to_bytes(resp.into_body(), 256 * 1024)
            .await
            .unwrap()
            .to_vec();
        (s, b)
    }

    #[tokio::test]
    async fn full_outreach_flow_through_http() {
        let (state, grant) = crate::app::tests::state_with_active_grant();
        let app = crate::app::build_app(state);
        let user = grant.user_id;
        let person = PersonId::new();

        // 1. Create draft with first-contact ack.
        let (st, body) = post_json(
            app.clone(),
            "/v1/outreach/draft",
            serde_json::json!({
                "user_id": user,
                "person_id": person,
                "consent_grant": grant.id,
                "body": "hi there",
                "acknowledge_first_contact": true,
            }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "body: {}",
            String::from_utf8_lossy(&body)
        );
        let d: Draft = serde_json::from_slice(&body).unwrap();

        // 2. Pending list shows it.
        let (st, body) = post_json(
            app.clone(),
            "/v1/outreach/pending",
            serde_json::json!({ "user_id": user }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let p: PendingResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(p.drafts.len(), 1);

        // 3. Approve + dispatch.
        let (st, _) = post_json(
            app.clone(),
            "/v1/outreach/approve",
            serde_json::json!({ "draft_id": d.id }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, body) = post_json(
            app,
            "/v1/outreach/dispatch",
            serde_json::json!({ "draft_id": d.id }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "body: {}",
            String::from_utf8_lossy(&body)
        );
        let d_sent: Draft = serde_json::from_slice(&body).unwrap();
        assert_eq!(d_sent.status, mezaam_outreach::DraftStatus::Sent);
    }

    #[tokio::test]
    async fn draft_without_first_contact_ack_is_400() {
        let (state, grant) = crate::app::tests::state_with_active_grant();
        let app = crate::app::build_app(state);
        let (st, _) = post_json(
            app,
            "/v1/outreach/draft",
            serde_json::json!({
                "user_id": grant.user_id,
                "person_id": PersonId::new(),
                "consent_grant": grant.id,
                "body": "hi",
                "acknowledge_first_contact": false,
            }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn draft_with_revoked_grant_is_400() {
        let (state, grant) = crate::app::tests::state_with_revoked_grant();
        let app = crate::app::build_app(state);
        let (st, _) = post_json(
            app,
            "/v1/outreach/draft",
            serde_json::json!({
                "user_id": grant.user_id,
                "person_id": PersonId::new(),
                "consent_grant": grant.id,
                "body": "hi",
                "acknowledge_first_contact": true,
            }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }

    // Silence unused warning for the local helper import in the test module
    // when the tests don't reference Channel/DataType directly.
    #[allow(dead_code)]
    fn _types(_c: Channel, _d: DataType, _g: ConsentGrant) {}
}
