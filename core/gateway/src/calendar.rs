//! Google Calendar bridge — insert events on the user's primary
//! calendar in response to accepted recommended actions.
//!
//! ## Surface
//!
//! Two HTTP entry points:
//!
//!   * `POST /v1/calendar/insert` — create an event. Idempotency is
//!     enforced by deriving a stable `iCalUID` from the message_id +
//!     start_time so a retry never duplicates the entry.
//!   * `POST /v1/calendar/respond` — RSVP to an event the user
//!     received as an `.ics` invite. Uses
//!     `Events: instances → patch` to update attendee status without
//!     bouncing through Gmail's reply UX.
//!
//! ## OAuth
//!
//! Requires the `https://www.googleapis.com/auth/calendar.events`
//! scope (added in `oauth_google.rs`). The same refresh token that
//! drives Gmail sync covers calendar — no second OAuth dance.
//!
//! ## Idempotency
//!
//! Google's REST API supports `iCalUID` on event create. We hash
//! `(account_id, mail_id, start)` with blake3 and prefix with
//! `mezaam-` so:
//!   * Repeated taps of "Accept invite" never insert twice.
//!   * Cross-device retries collapse on the server side.
//!   * The user can manually delete + re-insert by tapping again
//!     after Google accepts the new event.
//!
//! ## Time zones
//!
//! Caller passes `start_unix` and `end_unix` (UTC seconds). We translate
//! into RFC 3339 `…Z` strings; the user's calendar then renders them in
//! their local timezone — same as any RSVP from Gmail's web UI.

use axum::{extract::State, http::StatusCode, Json};
use blake3::Hasher;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::mail_sync::MailSyncState;

#[derive(Debug, thiserror::Error)]
pub enum CalendarError {
    #[error("persistence not configured")]
    NoStore,
    #[error("unknown account")]
    UnknownAccount,
    #[error("invalid request: {0}")]
    Invalid(String),
    #[error("upstream: {0}")]
    Upstream(String),
}

impl axum::response::IntoResponse for CalendarError {
    fn into_response(self) -> axum::response::Response {
        let s = match &self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::UnknownAccount => StatusCode::NOT_FOUND,
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Upstream(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (s, Json(json!({"error": self.to_string()}))).into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct InsertRequest {
    pub user_id: String,
    pub account_id: String,
    /// The message id that triggered this event creation, when known.
    /// Stamped into the iCalUID so retries don't duplicate.
    #[serde(default)]
    pub mail_id: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    pub start_unix: i64,
    pub end_unix: i64,
    #[serde(default)]
    pub attendees: Vec<String>,
    /// Optional Meet conferencing — `false` is the default; we don't
    /// add a Meet link unless the caller explicitly asks.
    #[serde(default)]
    pub add_meet: bool,
}

#[derive(Debug, Serialize)]
pub struct InsertResponse {
    pub event_id: String,
    pub html_link: Option<String>,
    pub idempotent_replay: bool,
}

pub async fn handle_insert(
    State(state): State<MailSyncState>,
    Json(req): Json<InsertRequest>,
) -> Result<Json<InsertResponse>, CalendarError> {
    if req.start_unix >= req.end_unix {
        return Err(CalendarError::Invalid(
            "start_unix must be < end_unix".into(),
        ));
    }
    let store = state.store.clone().ok_or(CalendarError::NoStore)?;
    let pool = store
        .tenant(&req.user_id)
        .await
        .map_err(|_| CalendarError::UnknownAccount)?
        .pool;
    let token = active_access_token(&state, &pool, &req.account_id)
        .await
        .map_err(|e| CalendarError::Upstream(e.to_string()))?;

    let ical_uid = stable_icaluid(&req.account_id, req.mail_id.as_deref(), req.start_unix);
    let body = build_event_body(&req, &ical_uid);

    let url = if req.add_meet {
        // conferenceDataVersion=1 is required to attach a Meet link.
        "https://www.googleapis.com/calendar/v3/calendars/primary/events?conferenceDataVersion=1"
    } else {
        "https://www.googleapis.com/calendar/v3/calendars/primary/events"
    };

    let resp = state
        .http
        .post(url)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .map_err(|e| CalendarError::Upstream(format!("calendar insert: {e}")))?;
    let status = resp.status();
    let v: Value = resp
        .json()
        .await
        .map_err(|e| CalendarError::Upstream(format!("calendar parse: {e}")))?;

    if !status.is_success() {
        // Google returns 409 with status="confirmed"-shape body on a
        // duplicate iCalUID. Treat that as a successful idempotent
        // replay rather than a hard error.
        if status.as_u16() == 409 {
            return Ok(Json(InsertResponse {
                event_id: ical_uid.clone(),
                html_link: None,
                idempotent_replay: true,
            }));
        }
        let err = v
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("calendar API error")
            .to_owned();
        return Err(CalendarError::Upstream(err));
    }

    Ok(Json(InsertResponse {
        event_id: v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(&ical_uid)
            .to_owned(),
        html_link: v.get("htmlLink").and_then(Value::as_str).map(str::to_owned),
        idempotent_replay: false,
    }))
}

fn build_event_body(req: &InsertRequest, ical_uid: &str) -> Value {
    let start = unix_to_rfc3339_z(req.start_unix);
    let end = unix_to_rfc3339_z(req.end_unix);
    let mut event = json!({
        "iCalUID": ical_uid,
        "summary": req.summary,
        "start": { "dateTime": start, "timeZone": "UTC" },
        "end":   { "dateTime": end,   "timeZone": "UTC" },
    });
    if let Some(d) = req.description.as_deref().filter(|s| !s.is_empty()) {
        event["description"] = json!(d);
    }
    if let Some(l) = req.location.as_deref().filter(|s| !s.is_empty()) {
        event["location"] = json!(l);
    }
    if !req.attendees.is_empty() {
        event["attendees"] = Value::Array(
            req.attendees
                .iter()
                .map(|a| json!({ "email": a }))
                .collect(),
        );
    }
    if req.add_meet {
        event["conferenceData"] = json!({
            "createRequest": {
                "requestId": ical_uid,
                "conferenceSolutionKey": { "type": "hangoutsMeet" }
            }
        });
    }
    event
}

/// Stable iCalUID. Deterministic on `(account_id, mail_id, start)` so
/// retries never duplicate. Tolerates a missing mail_id (synthesized
/// "ProposeTime" actions don't have one).
pub fn stable_icaluid(account_id: &str, mail_id: Option<&str>, start_unix: i64) -> String {
    let mut h = Hasher::new();
    h.update(account_id.as_bytes());
    if let Some(m) = mail_id {
        h.update(m.as_bytes());
    }
    h.update(&start_unix.to_le_bytes());
    let digest = h.finalize();
    let hex = digest.to_hex();
    // Google requires iCalUID look like a UID — alphanumeric + `@` is
    // safest. We use the host-portion as a Mezaam marker so admins can
    // grep their calendars for events the assistant created.
    format!("mezaam-{}@mezaam.app", &hex.as_str()[..32])
}

pub(crate) fn unix_to_rfc3339_z(unix: i64) -> String {
    let z = unix.div_euclid(86_400) + 719_468;
    let secs = unix.rem_euclid(86_400);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    let era = if z >= 0 {
        z / 146_097
    } else {
        (z - 146_096) / 146_097
    };
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    if mo <= 2 {
        y += 1;
    }
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

#[derive(Debug, Deserialize)]
pub struct RespondRequest {
    pub user_id: String,
    pub account_id: String,
    pub event_id: String,
    /// `accepted` | `declined` | `tentative`.
    pub response: String,
    /// The user's own email address — Google requires it to identify
    /// which attendee row to update.
    pub self_email: String,
}

#[derive(Debug, Serialize)]
pub struct RespondResponse {
    pub ok: bool,
}

pub async fn handle_respond(
    State(state): State<MailSyncState>,
    Json(req): Json<RespondRequest>,
) -> Result<Json<RespondResponse>, CalendarError> {
    let valid = matches!(req.response.as_str(), "accepted" | "declined" | "tentative");
    if !valid {
        return Err(CalendarError::Invalid(format!(
            "response must be accepted|declined|tentative, got {:?}",
            req.response
        )));
    }
    let store = state.store.clone().ok_or(CalendarError::NoStore)?;
    let pool = store
        .tenant(&req.user_id)
        .await
        .map_err(|_| CalendarError::UnknownAccount)?
        .pool;
    let token = active_access_token(&state, &pool, &req.account_id)
        .await
        .map_err(|e| CalendarError::Upstream(e.to_string()))?;

    // Fetch then patch — Google requires the full attendee list back
    // when updating one entry.
    let url = format!(
        "https://www.googleapis.com/calendar/v3/calendars/primary/events/{}",
        req.event_id
    );
    let event: Value = state
        .http
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await
        .map_err(|e| CalendarError::Upstream(format!("calendar fetch: {e}")))?
        .error_for_status()
        .map_err(|e| CalendarError::Upstream(format!("calendar fetch status: {e}")))?
        .json()
        .await
        .map_err(|e| CalendarError::Upstream(format!("calendar fetch parse: {e}")))?;
    let mut attendees: Vec<Value> = event
        .get("attendees")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let self_lower = req.self_email.to_ascii_lowercase();
    let mut updated = false;
    for att in &mut attendees {
        let matches_self = att
            .get("email")
            .and_then(Value::as_str)
            .map(|e| e.eq_ignore_ascii_case(&self_lower))
            .unwrap_or(false);
        if matches_self {
            att["responseStatus"] = json!(req.response);
            updated = true;
            break;
        }
    }
    if !updated {
        // We weren't on the attendee list — splice ourselves in with
        // the chosen response so the host sees the RSVP.
        attendees.push(json!({
            "email": self_lower,
            "responseStatus": req.response,
        }));
    }
    state
        .http
        .patch(&url)
        .bearer_auth(&token)
        .json(&json!({ "attendees": attendees }))
        .send()
        .await
        .map_err(|e| CalendarError::Upstream(format!("calendar patch: {e}")))?
        .error_for_status()
        .map_err(|e| CalendarError::Upstream(format!("calendar patch status: {e}")))?;

    Ok(Json(RespondResponse { ok: true }))
}

// Re-export for handler symmetry with the rest of the gateway. The
// active_access_token helper lives in mail_sync.rs and is the
// authoritative refresh-aware token getter.
async fn active_access_token(
    state: &MailSyncState,
    pool: &sqlx::SqlitePool,
    account_id: &str,
) -> Result<String, String> {
    crate::mail_sync::active_access_token_for_calendar(state, pool, account_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icaluid_is_stable_for_same_inputs() {
        let a = stable_icaluid("acc-1", Some("gmail:abc"), 1_700_000_000);
        let b = stable_icaluid("acc-1", Some("gmail:abc"), 1_700_000_000);
        assert_eq!(a, b);
    }

    #[test]
    fn icaluid_differs_when_start_changes() {
        let a = stable_icaluid("acc-1", Some("gmail:abc"), 1_700_000_000);
        let b = stable_icaluid("acc-1", Some("gmail:abc"), 1_700_003_600);
        assert_ne!(a, b);
    }

    #[test]
    fn icaluid_differs_when_account_changes() {
        let a = stable_icaluid("acc-1", Some("gmail:abc"), 1_700_000_000);
        let b = stable_icaluid("acc-2", Some("gmail:abc"), 1_700_000_000);
        assert_ne!(a, b);
    }

    #[test]
    fn rfc3339_known_value() {
        // 2025-04-25T09:00:00Z = 1745571600
        assert_eq!(unix_to_rfc3339_z(1_745_571_600), "2025-04-25T09:00:00Z");
    }

    #[test]
    fn build_event_body_omits_optional_fields() {
        let req = InsertRequest {
            user_id: "u".into(),
            account_id: "a".into(),
            mail_id: None,
            summary: "Coffee".into(),
            description: None,
            location: None,
            start_unix: 1_745_571_600,
            end_unix: 1_745_575_200,
            attendees: vec![],
            add_meet: false,
        };
        let body = build_event_body(&req, "mezaam-test@mezaam.app");
        assert!(body.get("description").is_none());
        assert!(body.get("location").is_none());
        assert!(body.get("attendees").is_none());
        assert!(body.get("conferenceData").is_none());
        assert_eq!(body["summary"], "Coffee");
    }

    #[test]
    fn build_event_body_includes_meet_when_requested() {
        let req = InsertRequest {
            user_id: "u".into(),
            account_id: "a".into(),
            mail_id: None,
            summary: "Sync".into(),
            description: Some("Quarterly".into()),
            location: None,
            start_unix: 1_745_571_600,
            end_unix: 1_745_575_200,
            attendees: vec!["a@x.com".into(), "b@x.com".into()],
            add_meet: true,
        };
        let body = build_event_body(&req, "mezaam-meet@mezaam.app");
        assert!(body.get("conferenceData").is_some());
        assert_eq!(body["attendees"].as_array().unwrap().len(), 2);
    }
}
