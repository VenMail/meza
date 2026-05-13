//! Autonomous action engine — strictly bounded.
//!
//! The inbox is allowed to act on the user's behalf, but only inside
//! an explicit whitelist. Three rules are absolute:
//!
//!   1. **No silent send to a human.** Replies always go through the
//!      `RecommendedActionCard` with explicit user click. The
//!      autonomous set covers actions on mail that already exists —
//!      labels, archive, unsubscribe — never new outbound messages to
//!      humans.
//!   2. **Audit log everything.** Every executed action is appended to
//!      `autonomous_action_log` with an `undoable_until_unix` window.
//!   3. **Conservative defaults.** The factory defaults enable only
//!      the truly safe actions (label + archive of cold bulk).
//!
//! ## Flow
//!
//! `plan_actions` is a pure function: takes the same inputs the
//! recommendations engine sees, returns `Vec<AutonomousAction>` to
//! execute. `execute_actions` writes them to the outbound queue and
//! the audit log inside one transaction so a partial failure never
//! leaves orphan rows.

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::app::AppState;
use crate::recommendations::SenderTier;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomousKind {
    /// Apply Gmail labels `mezaam/{personal,career,news}` based on
    /// Pass 1 categorization. Always safe — labels are non-destructive.
    LabelIntent,
    /// Archive bulk mail older than `cold_threshold_days` that has had
    /// zero opens.
    ArchiveColdBulk,
    /// Hit the `List-Unsubscribe` URL when the user has dismissed the
    /// same newsletter ≥ `dismiss_threshold` times. Off by default.
    AutoUnsubscribeDismissed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutonomousPolicy {
    pub label_intent: bool,
    pub archive_cold_bulk: bool,
    pub auto_unsubscribe_dismissed: bool,
    pub cold_threshold_days: i64,
    pub dismiss_threshold: u32,
    pub undo_window_secs: i64,
}

impl Default for AutonomousPolicy {
    fn default() -> Self {
        Self {
            // Conservative defaults — labels + archive only.
            label_intent: true,
            archive_cold_bulk: true,
            auto_unsubscribe_dismissed: false,
            cold_threshold_days: 14,
            dismiss_threshold: 3,
            undo_window_secs: 24 * 60 * 60, // 24 h
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutonomousAction {
    pub id: String,
    pub kind: AutonomousKind,
    pub mail_id: Option<String>,
    /// Free-form payload the executor reads when applying the action.
    /// We keep this as JSON so the schema can evolve without migrations.
    pub payload_json: String,
}

/// Per-mail input. Mirrors a subset of `RecoContext` plus a few
/// signals only the autonomous path uses.
#[derive(Debug, Clone)]
pub struct AutonomousInput<'a> {
    pub mail_id: &'a str,
    pub sender_address: &'a str,
    pub sender_tier: SenderTier,
    pub category: &'a str, // 'personal' | 'career' | 'news_interests'
    pub is_bulk: bool,
    pub has_unsubscribe_url: bool,
    /// Days since the message arrived.
    pub age_days: i64,
    /// User has opened this newsletter at least once recently.
    pub opened_recently: bool,
    /// Number of times the user dismissed this list / sender.
    pub dismiss_count: u32,
}

/// Plan the actions to execute over `inputs`. Pure function — no IO.
pub fn plan_actions(
    inputs: &[AutonomousInput<'_>],
    policy: &AutonomousPolicy,
) -> Vec<AutonomousAction> {
    let mut out = Vec::with_capacity(inputs.len());
    for i in inputs {
        if policy.label_intent {
            out.push(AutonomousAction {
                id: Uuid::new_v4().to_string(),
                kind: AutonomousKind::LabelIntent,
                mail_id: Some(i.mail_id.to_owned()),
                payload_json: format!(r#"{{"label":"mezaam/{}"}}"#, i.category.replace('"', "")),
            });
        }
        if policy.archive_cold_bulk
            && i.is_bulk
            && i.age_days >= policy.cold_threshold_days
            && !i.opened_recently
        {
            out.push(AutonomousAction {
                id: Uuid::new_v4().to_string(),
                kind: AutonomousKind::ArchiveColdBulk,
                mail_id: Some(i.mail_id.to_owned()),
                payload_json: r#"{"reason":"cold_bulk"}"#.to_owned(),
            });
        }
        if policy.auto_unsubscribe_dismissed
            && i.has_unsubscribe_url
            && i.dismiss_count >= policy.dismiss_threshold
            // Never auto-unsubscribe a known contact even if they
            // somehow set List-Unsubscribe — too easy to silently
            // sever a real relationship.
            && matches!(i.sender_tier, SenderTier::Vendor | SenderTier::Unknown)
        {
            out.push(AutonomousAction {
                id: Uuid::new_v4().to_string(),
                kind: AutonomousKind::AutoUnsubscribeDismissed,
                mail_id: Some(i.mail_id.to_owned()),
                payload_json: format!(r#"{{"sender":"{}"}}"#, i.sender_address.replace('"', "")),
            });
        }
    }
    out
}

#[derive(Debug, thiserror::Error)]
pub enum AutonomousExecError {
    #[error("db: {0}")]
    Db(#[from] sqlx::Error),
}

/// Persist actions to the audit log inside a single transaction. The
/// outbound queue insert is the responsibility of the caller — this
/// function only owns the immutable record.
pub async fn record_executed(
    pool: &SqlitePool,
    actions: &[AutonomousAction],
    now_unix: i64,
    undo_window_secs: i64,
) -> Result<(), AutonomousExecError> {
    let mut tx = pool.begin().await?;
    let undoable_until = now_unix.saturating_add(undo_window_secs);
    for a in actions {
        let (risk, confidence) = action_risk_and_confidence(a.kind);
        sqlx::query(
            r"INSERT INTO autonomous_action_log
                (id, kind, mail_id, payload_json, executed_at_unix, undoable_until_unix,
                 trigger_source, citations_json, risk, confidence, provider_result_json,
                 undo_available, feedback_state)
              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&a.id)
        .bind(kind_str(a.kind))
        .bind(&a.mail_id)
        .bind(&a.payload_json)
        .bind(now_unix)
        .bind(undoable_until)
        .bind("autonomous_policy")
        .bind(citations_from_action(a).to_string())
        .bind(risk)
        .bind(confidence)
        .bind(serde_json::json!({ "recorded": true }).to_string())
        // The ledger can record a theoretical undo window, but the UI
        // must not offer a successful undo until a real provider reversal
        // is wired for this action kind.
        .bind(0_i64)
        .bind("unreviewed")
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

fn kind_str(k: AutonomousKind) -> &'static str {
    match k {
        AutonomousKind::LabelIntent => "label_intent",
        AutonomousKind::ArchiveColdBulk => "archive_cold_bulk",
        AutonomousKind::AutoUnsubscribeDismissed => "auto_unsubscribe_dismissed",
    }
}

fn action_risk_and_confidence(k: AutonomousKind) -> (&'static str, f64) {
    match k {
        AutonomousKind::LabelIntent => ("low", 0.78),
        AutonomousKind::ArchiveColdBulk => ("medium", 0.72),
        AutonomousKind::AutoUnsubscribeDismissed => ("medium", 0.68),
    }
}

fn citations_from_action(a: &AutonomousAction) -> serde_json::Value {
    match a.mail_id.as_deref() {
        Some(mail_id) => serde_json::json!([{ "message_id": mail_id }]),
        None => serde_json::json!([]),
    }
}

// ── HTTP surface ─────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct LogRequest {
    pub user_id: String,
    /// Cap the page so a noisy account doesn't ship megabytes. Default
    /// 50 covers the audit chip's expand-on-tap surface comfortably.
    #[serde(default = "default_limit")]
    pub limit: u32,
}

fn default_limit() -> u32 {
    50
}

#[derive(Debug, Serialize)]
pub struct LoggedAction {
    pub id: String,
    pub kind: String,
    pub mail_id: Option<String>,
    pub payload_json: String,
    pub executed_at_unix: i64,
    pub undoable_until_unix: i64,
    pub undone_at_unix: Option<i64>,
    pub trigger_source: String,
    pub citations_json: String,
    pub risk: String,
    pub confidence: f64,
    pub model_version: Option<String>,
    pub provider_request_id: Option<String>,
    pub provider_result_json: String,
    pub undo_available: bool,
    pub feedback_state: String,
    pub feedback_note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LogResponse {
    pub actions: Vec<LoggedAction>,
}

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("persistence not configured")]
    NoStore,
    #[error("unknown user")]
    UnknownUser,
    #[error("db: {0}")]
    Db(String),
}

impl axum::response::IntoResponse for LogError {
    fn into_response(self) -> axum::response::Response {
        let s = match &self {
            Self::NoStore => StatusCode::SERVICE_UNAVAILABLE,
            Self::UnknownUser => StatusCode::NOT_FOUND,
            Self::Db(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (s, Json(serde_json::json!({"error": self.to_string()}))).into_response()
    }
}

pub async fn handle_log(
    State(state): State<AppState>,
    Json(req): Json<LogRequest>,
) -> Result<Json<LogResponse>, LogError> {
    let store = state.mail_sync.store.clone().ok_or(LogError::NoStore)?;
    let pool = store
        .tenant(&req.user_id)
        .await
        .map_err(|_| LogError::UnknownUser)?
        .pool;
    let limit = req.limit.clamp(1, 500) as i64;
    let rows = sqlx::query(
        r"SELECT id, kind, mail_id, payload_json, executed_at_unix,
                     undoable_until_unix, undone_at_unix,
                     trigger_source, citations_json, risk, confidence,
                     model_version, provider_request_id, provider_result_json,
                     undo_available, feedback_state, feedback_note
              FROM autonomous_action_log
              ORDER BY executed_at_unix DESC
              LIMIT ?",
    )
    .bind(limit)
    .fetch_all(&pool)
    .await
    .map_err(|e| LogError::Db(e.to_string()))?;
    let mut actions = Vec::with_capacity(rows.len());
    for row in rows {
        actions.push(LoggedAction {
            id: row.try_get("id").map_err(|e| LogError::Db(e.to_string()))?,
            kind: row
                .try_get("kind")
                .map_err(|e| LogError::Db(e.to_string()))?,
            mail_id: row
                .try_get("mail_id")
                .map_err(|e| LogError::Db(e.to_string()))?,
            payload_json: row
                .try_get("payload_json")
                .map_err(|e| LogError::Db(e.to_string()))?,
            executed_at_unix: row
                .try_get("executed_at_unix")
                .map_err(|e| LogError::Db(e.to_string()))?,
            undoable_until_unix: row
                .try_get("undoable_until_unix")
                .map_err(|e| LogError::Db(e.to_string()))?,
            undone_at_unix: row
                .try_get("undone_at_unix")
                .map_err(|e| LogError::Db(e.to_string()))?,
            trigger_source: row
                .try_get("trigger_source")
                .map_err(|e| LogError::Db(e.to_string()))?,
            citations_json: row
                .try_get("citations_json")
                .map_err(|e| LogError::Db(e.to_string()))?,
            risk: row
                .try_get("risk")
                .map_err(|e| LogError::Db(e.to_string()))?,
            confidence: row
                .try_get("confidence")
                .map_err(|e| LogError::Db(e.to_string()))?,
            model_version: row
                .try_get("model_version")
                .map_err(|e| LogError::Db(e.to_string()))?,
            provider_request_id: row
                .try_get("provider_request_id")
                .map_err(|e| LogError::Db(e.to_string()))?,
            provider_result_json: row
                .try_get("provider_result_json")
                .map_err(|e| LogError::Db(e.to_string()))?,
            undo_available: row
                .try_get::<i64, _>("undo_available")
                .map_err(|e| LogError::Db(e.to_string()))?
                != 0,
            feedback_state: row
                .try_get("feedback_state")
                .map_err(|e| LogError::Db(e.to_string()))?,
            feedback_note: row
                .try_get("feedback_note")
                .map_err(|e| LogError::Db(e.to_string()))?,
        });
    }
    Ok(Json(LogResponse { actions }))
}

#[derive(Debug, Deserialize)]
pub struct FeedbackRequest {
    pub user_id: String,
    pub action_id: String,
    pub feedback_state: String,
    #[serde(default)]
    pub feedback_note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct FeedbackResponse {
    pub ok: bool,
}

pub async fn handle_feedback(
    State(state): State<AppState>,
    Json(req): Json<FeedbackRequest>,
) -> Result<Json<FeedbackResponse>, LogError> {
    let state_label = normalize_feedback_state(&req.feedback_state)
        .ok_or_else(|| LogError::Db("invalid feedback_state".to_owned()))?;
    let store = state.mail_sync.store.clone().ok_or(LogError::NoStore)?;
    let pool = store
        .tenant(&req.user_id)
        .await
        .map_err(|_| LogError::UnknownUser)?
        .pool;
    let note = req
        .feedback_note
        .as_deref()
        .and_then(sanitize_feedback_note);
    let result = sqlx::query(
        "UPDATE autonomous_action_log SET feedback_state = ?, feedback_note = ? WHERE id = ?",
    )
    .bind(state_label)
    .bind(note)
    .bind(&req.action_id)
    .execute(&pool)
    .await
    .map_err(|e| LogError::Db(e.to_string()))?;
    Ok(Json(FeedbackResponse {
        ok: result.rows_affected() > 0,
    }))
}

fn normalize_feedback_state(s: &str) -> Option<&'static str> {
    match s.trim().to_ascii_lowercase().as_str() {
        "helpful" => Some("helpful"),
        "wrong" => Some("wrong"),
        "noisy" => Some("noisy"),
        "rejected" => Some("rejected"),
        "unreviewed" => Some("unreviewed"),
        _ => None,
    }
}

fn sanitize_feedback_note(note: &str) -> Option<String> {
    let trimmed = note.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(trimmed.len().min(240));
    for ch in trimmed.chars().take(240) {
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

#[derive(Debug, Deserialize)]
pub struct UndoRequest {
    pub user_id: String,
    pub action_id: String,
}

#[derive(Debug, Serialize)]
pub struct UndoResponse {
    pub ok: bool,
    pub already_undone: bool,
    pub expired: bool,
}

pub async fn handle_undo(
    State(state): State<AppState>,
    Json(req): Json<UndoRequest>,
) -> Result<Json<UndoResponse>, LogError> {
    let store = state.mail_sync.store.clone().ok_or(LogError::NoStore)?;
    let pool = store
        .tenant(&req.user_id)
        .await
        .map_err(|_| LogError::UnknownUser)?
        .pool;
    let row: Option<(i64, Option<i64>, i64)> = sqlx::query_as(
        "SELECT undoable_until_unix, undone_at_unix, undo_available FROM autonomous_action_log WHERE id = ?",
    )
    .bind(&req.action_id)
    .fetch_optional(&pool)
    .await
    .map_err(|e| LogError::Db(e.to_string()))?;
    let Some((undoable_until, undone_at, undo_available)) = row else {
        return Ok(Json(UndoResponse {
            ok: false,
            already_undone: false,
            expired: true,
        }));
    };
    if undo_available == 0 {
        return Ok(Json(UndoResponse {
            ok: false,
            already_undone: false,
            expired: true,
        }));
    }
    if undone_at.is_some() {
        return Ok(Json(UndoResponse {
            ok: true,
            already_undone: true,
            expired: false,
        }));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if now > undoable_until {
        return Ok(Json(UndoResponse {
            ok: false,
            already_undone: false,
            expired: true,
        }));
    }
    sqlx::query("UPDATE autonomous_action_log SET undone_at_unix = ? WHERE id = ?")
        .bind(now)
        .bind(&req.action_id)
        .execute(&pool)
        .await
        .map_err(|e| LogError::Db(e.to_string()))?;
    // Reversing the underlying Gmail label / archive is the caller's
    // job — the gateway's `/v1/mail/apply` endpoint already accepts
    // those ops with idempotency keys, so the client wires the undo
    // through it.
    Ok(Json(UndoResponse {
        ok: true,
        already_undone: false,
        expired: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(
        bulk: bool,
        age: i64,
        opened: bool,
        dismiss: u32,
        tier: SenderTier,
    ) -> AutonomousInput<'static> {
        AutonomousInput {
            mail_id: "m1",
            sender_address: "news@theverge.com",
            sender_tier: tier,
            category: "news_interests",
            is_bulk: bulk,
            has_unsubscribe_url: true,
            age_days: age,
            opened_recently: opened,
            dismiss_count: dismiss,
        }
    }

    #[test]
    fn default_policy_archives_cold_bulk_but_not_warm() {
        let policy = AutonomousPolicy::default();
        let inputs = vec![
            input(true, 30, false, 0, SenderTier::Vendor),
            input(true, 3, true, 0, SenderTier::Vendor),
        ];
        let actions = plan_actions(&inputs, &policy);
        let archives: Vec<_> = actions
            .iter()
            .filter(|a| a.kind == AutonomousKind::ArchiveColdBulk)
            .collect();
        assert_eq!(archives.len(), 1);
    }

    #[test]
    fn label_intent_emitted_for_every_mail_when_enabled() {
        let policy = AutonomousPolicy::default();
        let inputs = vec![
            input(false, 1, true, 0, SenderTier::Close),
            input(true, 30, false, 0, SenderTier::Vendor),
        ];
        let actions = plan_actions(&inputs, &policy);
        let labels = actions
            .iter()
            .filter(|a| a.kind == AutonomousKind::LabelIntent)
            .count();
        assert_eq!(labels, 2);
    }

    #[test]
    fn auto_unsubscribe_off_by_default() {
        let policy = AutonomousPolicy::default();
        let inputs = vec![input(true, 30, false, 5, SenderTier::Vendor)];
        let actions = plan_actions(&inputs, &policy);
        assert!(actions
            .iter()
            .all(|a| a.kind != AutonomousKind::AutoUnsubscribeDismissed));
    }

    #[test]
    fn auto_unsubscribe_never_targets_known_contacts() {
        let mut policy = AutonomousPolicy::default();
        policy.auto_unsubscribe_dismissed = true;
        let inputs = vec![
            input(true, 30, false, 10, SenderTier::Close),
            input(true, 30, false, 10, SenderTier::Vendor),
        ];
        let actions = plan_actions(&inputs, &policy);
        let unsubs: Vec<_> = actions
            .iter()
            .filter(|a| a.kind == AutonomousKind::AutoUnsubscribeDismissed)
            .collect();
        assert_eq!(unsubs.len(), 1);
    }
}
