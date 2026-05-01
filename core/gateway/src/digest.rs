//! `/v1/digest/*` — the morning briefing.
//!
//! `POST /v1/digest/compose` takes the same [`DigestInputs`] shape the
//! Flutter client uses offline, runs it through the pure composer,
//! and returns a `Digest` payload ready for flash-card playback.
//!
//! `POST /v1/digest/generate` is the higher-level "fetch real email and
//! build a briefing" endpoint. It:
//!
//!   1. Calls the Gmail REST API with the user's OAuth access token.
//!   2. Fetches metadata for the 20 most-recent inbox messages.
//!   3. Runs `mezaam_triage::classify` on each (rule + relationship layer;
//!      no LLM needed for the wow moment).
//!   4. Passes the scored verdicts to `mezaam_digest::compose`.
//!   5. Appends an "app download" nudge card at the end.
//!
//! Phase 2: server-side Gmail sync workers will replace the per-request
//! token-forwarding. The response shape is stable either way.

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use mezaam_digest::compose::{
    compose as digest_compose, DigestInputs, EnrichedVerdict, GrowthNudge,
};
use mezaam_digest::Digest;
use mezaam_triage::{classify, Bucket, EnvelopeSignals, HeaderFacts};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

#[derive(Clone, Default)]
pub struct DigestState;

impl DigestState {
    pub fn new() -> Self {
        Self
    }
}

impl axum::extract::FromRef<crate::app::AppState> for DigestState {
    fn from_ref(s: &crate::app::AppState) -> Self {
        s.digest.clone()
    }
}

#[derive(Debug, Error)]
pub enum DigestError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
}

impl IntoResponse for DigestError {
    fn into_response(self) -> axum::response::Response {
        (StatusCode::UNPROCESSABLE_ENTITY, self.to_string()).into_response()
    }
}

// ── compose: pure offline path ─────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ComposeRequest {
    #[serde(flatten)]
    pub inputs: DigestInputs,
}

#[derive(Debug, Serialize)]
pub struct ComposeResponse {
    /// `None` means "nothing worth surfacing" — the UI should stay
    /// silent rather than render an empty shell.
    pub digest: Option<Digest>,
}

pub async fn handle_compose(
    State(_state): State<DigestState>,
    Json(req): Json<ComposeRequest>,
) -> Result<Json<ComposeResponse>, DigestError> {
    let digest = digest_compose(&req.inputs);
    Ok(Json(ComposeResponse { digest }))
}

// ── generate: real Gmail → triage → cards ──────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct GenerateRequest {
    /// Client-supplied user identifier (reserved for future user store).
    pub user_id: String,
    /// Optional display name. Used in the spoken intro.
    #[serde(default)]
    pub greeting_name: Option<String>,
    /// Google OAuth access token. When present, the gateway fetches real
    /// Gmail messages and triages them. When absent, returns a static
    /// welcome briefing.
    #[serde(default)]
    pub access_token: Option<String>,
}

/// `POST /v1/digest/generate`
///
/// High-level endpoint: fetch Gmail inbox → triage → compose digest.
///
/// Returns a `Digest`-shaped JSON payload the Flutter client can feed
/// directly to `DigestCard.fromJson`. The response always contains the
/// `spoken_intro`, `generated_at_unix`, and `cards` fields regardless of
/// whether real mail or static welcome cards are returned.
pub async fn handle_generate(
    State(_state): State<DigestState>,
    Json(req): Json<GenerateRequest>,
) -> impl IntoResponse {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let name = req.greeting_name.as_deref().unwrap_or("").trim().to_owned();

    // Real Gmail path — only if the client supplied a token.
    if let Some(ref token) = req.access_token {
        match fetch_and_compose(token, &name, now).await {
            Ok(body) => {
                tracing::info!(
                    user_id = %req.user_id,
                    cards = body["cards"].as_array().map(|a| a.len()).unwrap_or(0),
                    "digest/generate: real Gmail cards delivered"
                );
                return (StatusCode::OK, Json(body));
            }
            Err(e) => {
                tracing::warn!(
                    user_id = %req.user_id,
                    error = %e,
                    "digest/generate: Gmail fetch failed, falling back to welcome cards"
                );
            }
        }
    }

    // Fallback: static welcome briefing for first-run or token-less calls.
    tracing::info!(user_id = %req.user_id, "digest/generate: welcome briefing");
    let spoken_intro = if name.is_empty() {
        "Here's your Mezaam briefing.".to_owned()
    } else {
        format!("Here's your briefing, {name}.")
    };

    let body = json!({
        "generated_at_unix": now,
        "spoken_intro": spoken_intro,
        "cards": welcome_cards()
    });
    (StatusCode::OK, Json(body))
}

// ── Gmail fetch + triage pipeline ─────────────────────────────────────────

/// Fetch the Gmail inbox, triage each message, compose real digest cards.
async fn fetch_and_compose(token: &str, name: &str, now: i64) -> anyhow::Result<Value> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;

    // Step 1: list message IDs (max 25, last 60 days).
    let list_resp: Value = client
        .get("https://gmail.googleapis.com/gmail/v1/users/me/messages")
        .bearer_auth(token)
        .query(&[
            ("maxResults", "25"),
            ("labelIds", "INBOX"),
            ("q", "newer_than:60d"),
        ])
        .send()
        .await?
        .json()
        .await?;

    let ids: Vec<String> = list_resp["messages"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    if ids.is_empty() {
        anyhow::bail!("inbox empty or token insufficient scope");
    }

    // Step 2: fetch metadata in parallel (cap at 20 requests).
    let fetch_futs = ids.iter().take(20).map(|id| {
        let c = client.clone();
        let t = token.to_owned();
        let i = id.clone();
        async move {
            c.get(format!(
                "https://gmail.googleapis.com/gmail/v1/users/me/messages/{i}"
            ))
            .bearer_auth(&t)
            .query(&[
                ("format", "metadata"),
                ("metadataHeaders", "From"),
                ("metadataHeaders", "Subject"),
                ("metadataHeaders", "Date"),
                ("metadataHeaders", "List-Unsubscribe"),
                ("metadataHeaders", "Precedence"),
                ("metadataHeaders", "In-Reply-To"),
            ])
            .send()
            .await?
            .json::<Value>()
            .await
        }
    });

    let raw_msgs: Vec<Value> = futures::future::join_all(fetch_futs)
        .await
        .into_iter()
        .filter_map(|r| r.ok())
        .collect();

    // Step 3: parse headers + triage.
    let mut verdicts: Vec<EnrichedVerdict> = Vec::new();
    for msg in &raw_msgs {
        if let Some(ev) = triage_msg(msg) {
            verdicts.push(ev);
        }
    }

    // Step 4: compose.
    let inputs = DigestInputs {
        verdicts,
        people_gaps: vec![],
        growth: Some(GrowthNudge {
            event_id: "app-download".to_owned(),
            headline: "Get the best of Mezaam".to_owned(),
            body: "Download the app for voice replies, proactive nudges, and all your inboxes in one place — even when you're on the go.".to_owned(),
        }),
        greeting_name: if name.is_empty() { None } else { Some(name.to_owned()) },
        now_unix: now,
    };

    let digest = digest_compose(&inputs);

    // Serialise — whether digest_compose succeeded or we need a minimal fallback.
    if let Some(d) = digest {
        let mut v = serde_json::to_value(&d)?;
        // Append app-download card if not already last.
        append_download_card(&mut v, now);
        return Ok(v);
    }

    // Compose returned None (fewer than MIN_CARDS worthwhile signals).
    // Build a minimal digest directly from the raw messages we fetched.
    minimal_digest_from_raw(&raw_msgs, name, now)
}

/// Extract envelope signals from a Gmail API message JSON and run triage.
/// Returns `None` if the message is clearly noise/spam.
fn triage_msg(msg: &Value) -> Option<EnrichedVerdict> {
    let thread_id = msg["threadId"].as_str().unwrap_or("").to_owned();
    let headers = msg["payload"]["headers"].as_array()?;

    let mut from = String::new();
    let mut subject = String::new();
    let mut list_unsub: Option<String> = None;
    let mut precedence_bulk = false;
    let mut in_reply_to: Option<String> = None;

    for h in headers {
        match h["name"].as_str().unwrap_or("").to_lowercase().as_str() {
            "from" => from = h["value"].as_str().unwrap_or("").to_owned(),
            "subject" => subject = h["value"].as_str().unwrap_or("").to_owned(),
            "list-unsubscribe" => {
                list_unsub = Some(h["value"].as_str().unwrap_or("").to_owned());
            }
            "precedence" => {
                let v = h["value"].as_str().unwrap_or("").to_lowercase();
                if v == "bulk" || v == "list" || v == "junk" {
                    precedence_bulk = true;
                }
            }
            "in-reply-to" => {
                in_reply_to = Some(h["value"].as_str().unwrap_or("").to_owned());
            }
            _ => {}
        }
    }

    if from.is_empty() {
        return None;
    }

    let from_domain = from
        .split('@')
        .nth(1)
        .unwrap_or("")
        .trim_end_matches('>')
        .to_lowercase();

    let signals = EnvelopeSignals {
        headers: HeaderFacts {
            subject: subject.clone(),
            from_address: from.clone(),
            list_unsubscribe: list_unsub,
            precedence_bulk,
            in_reply_to,
            dmarc_pass: true, // optimistic for demo; real: parse Authentication-Results
        },
        relationship: None, // phase 2: resolve sender from people graph
        from_domain: from_domain.clone(),
        body_text: String::new(), // metadata-only, no body
    };

    let verdict = classify(&signals);

    // Skip true noise.
    if verdict.bucket == Bucket::Noise {
        return None;
    }

    // Extract display name from "Name <addr>" format.
    let from_display = if let Some(bracket) = from.find('<') {
        from[..bracket].trim().trim_matches('"').to_owned()
    } else {
        from.clone()
    };
    let from_display = if from_display.is_empty() {
        from
    } else {
        from_display
    };

    Some(EnrichedVerdict {
        verdict,
        thread_id,
        subject,
        summary: String::new(), // phase 2: LLM summary
        from_display,
    })
}

/// Build a minimal digest from raw message JSON when compose() returns None.
/// Uses a simpler threshold than the strict composer.
fn minimal_digest_from_raw(msgs: &[Value], name: &str, now: i64) -> anyhow::Result<Value> {
    let spoken_intro = if name.is_empty() {
        "Here's what's in your inbox.".to_owned()
    } else {
        format!("Here's what's in your inbox, {name}.")
    };

    let mut cards: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for msg in msgs.iter().take(15) {
        if cards.len() >= 5 {
            break;
        }
        let headers = match msg["payload"]["headers"].as_array() {
            Some(h) => h,
            None => continue,
        };

        let mut from = String::new();
        let mut subject = String::new();
        for h in headers {
            match h["name"].as_str().unwrap_or("").to_lowercase().as_str() {
                "from" => from = h["value"].as_str().unwrap_or("").to_owned(),
                "subject" => subject = h["value"].as_str().unwrap_or("").to_owned(),
                _ => {}
            }
        }

        if from.is_empty() || subject.is_empty() {
            continue;
        }
        if !seen.insert(subject.clone()) {
            continue; // deduplicate
        }

        let from_display = if let Some(bracket) = from.find('<') {
            from[..bracket].trim().trim_matches('"').to_owned()
        } else {
            from.clone()
        };
        let from_display = if from_display.is_empty() {
            from
        } else {
            from_display
        };

        let thread_id = msg["threadId"].as_str().unwrap_or("").to_owned();
        let id = msg["id"].as_str().unwrap_or("").to_owned();
        let headline = if subject.len() > 60 {
            format!("{}…", &subject[..57])
        } else {
            subject.clone()
        };
        let body = format!("From {from_display}. {subject}");
        let spoken = format!("{from_display} — {subject}");

        cards.push(json!({
            "id": id,
            "kind": "important",
            "headline": headline,
            "body": body,
            "spoken_line": spoken,
            "intent": { "kind": "open_thread", "thread_id": thread_id },
            "mood": 0
        }));
    }

    // Always append the download nudge.
    cards.push(download_card());

    Ok(json!({
        "generated_at_unix": now,
        "spoken_intro": spoken_intro,
        "cards": cards
    }))
}

/// Append (or replace) the last card with the app-download nudge.
fn append_download_card(v: &mut Value, _now: i64) {
    if let Some(cards) = v["cards"].as_array_mut() {
        // Only add if not already there.
        let already = cards
            .last()
            .and_then(|c| c["id"].as_str())
            .map(|id| id == "app-download")
            .unwrap_or(false);
        if !already {
            cards.push(download_card());
        }
    }
}

fn download_card() -> Value {
    json!({
        "id": "app-download",
        "kind": "growth_nudge",
        "headline": "Get the full Mezaam experience",
        "body": "You're on web — download the app for voice replies, proactive nudges, push alerts, and all your inboxes in one place.",
        "spoken_line": "You're on the web app. Download Mezaam for Android to get voice replies, proactive nudges, and the full experience.",
        "intent": { "kind": "dismiss" },
        "mood": 3
    })
}

fn welcome_cards() -> Value {
    json!([
        {
            "id": "welcome-connected",
            "kind": "important",
            "headline": "Your inbox is connected",
            "body": "Meza now has access to your Gmail. Pass your access token to get a real briefing from your inbox.",
            "spoken_line": "Your inbox is connected. I'm ready to brief you whenever you need.",
            "intent": { "kind": "dismiss" },
            "mood": 3
        },
        {
            "id": "welcome-voice",
            "kind": "people_gap",
            "headline": "Try speaking to me",
            "body": "Hold the mic button and say anything: 'What's in my inbox?', 'Who should I follow up with?' I'll respond out loud.",
            "spoken_line": "Hold the mic button and just speak. Ask me what's in your inbox, or who to follow up with.",
            "intent": { "kind": "dismiss" },
            "mood": 0
        },
        {
            "id": "welcome-founders",
            "kind": "growth_nudge",
            "headline": "From the founders of Venmail",
            "body": "We built Venmail to rethink business email. Mezaam is the next step — your AI-powered email memory, working for you across every account you have.",
            "spoken_line": "From the founders of Venmail. We built this because your email should work for you, not the other way around.",
            "intent": { "kind": "dismiss" },
            "mood": 3
        }
    ])
}
