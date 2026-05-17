use axum::{extract::Json, response::IntoResponse};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct ClientLogRequest {
    #[serde(default)]
    pub user_id: String,
    pub event: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub fields: Value,
}

pub async fn handle_client_log(Json(req): Json<ClientLogRequest>) -> impl IntoResponse {
    tracing::warn!(
        user_id = %req.user_id,
        event = %req.event,
        message = %req.message,
        fields = %req.fields,
        "client diagnostic"
    );
    Json(serde_json::json!({"ok": true}))
}
