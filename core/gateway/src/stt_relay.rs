//! Realtime STT WebSocket relay.
//!
//! Client opens `GET /v1/stt/stream?lang=en` as a WebSocket. The gateway
//! picks a provider (Speechmatics → Deepgram → Groq Whisper batch) at
//! connect time and proxies audio frames + transcription events back.
//!
//! ### Wire protocol
//! ```text
//! C→G  binary: raw PCM s16le 16 kHz mono, ~100 ms per frame
//! C→G  {"type":"end_of_audio"}        // gracefully stop
//! C→G  {"type":"cancel"}              // abort (barge-in)
//! G→C  {"type":"ready","backend":"speechmatics"}
//! G→C  {"type":"partial","text":"…"}  // interim transcript
//! G→C  {"type":"final","text":"…","is_endpoint":true}
//! G→C  {"type":"error","message":"…"}
//! ```
//!
//! Failover policy: probe-at-connect. Try Speechmatics → Deepgram;
//! if neither accepts the connection within 3 s, fall through to the
//! Groq Whisper batch terminal. Mid-stream failover is not supported
//! (would require keeping two providers warm and replaying audio).

use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{ws::Message, Query, State, WebSocketUpgrade},
    response::IntoResponse,
};
use futures::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::timeout;
use tokio_tungstenite::{
    tungstenite::{
        handshake::client::generate_key, http::Request as HttpReq, Message as WsMsg,
    },
    MaybeTlsStream, WebSocketStream,
};

use crate::app::AppState;

type ClientTx = SplitSink<axum::extract::ws::WebSocket, Message>;
type ClientRx = SplitStream<axum::extract::ws::WebSocket>;
type UpstreamWs = WebSocketStream<MaybeTlsStream<TcpStream>>;
type UpTx = SplitSink<UpstreamWs, WsMsg>;
type UpRx = SplitStream<UpstreamWs>;

// ── Config ────────────────────────────────────────────────────────────────────

/// Env-loaded keys. Built once at startup, cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct SttRelayConfig {
    pub speechmatics_api_key: Option<String>,
    pub deepgram_api_key: Option<String>,
    pub groq_api_key: Option<String>,
}

impl SttRelayConfig {
    pub fn from_env() -> Self {
        fn env(name: &str) -> Option<String> {
            std::env::var(name).ok().filter(|s| !s.is_empty())
        }
        Self {
            speechmatics_api_key: env("SPEECHMATICS_API_KEY"),
            deepgram_api_key: env("DEEPGRAM_API_KEY"),
            groq_api_key: env("GROQ_API_KEY"),
        }
    }
}

// ── Query params ──────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct StreamQuery {
    #[serde(default)]
    pub lang: Option<String>,
    /// "auto" (default) | "speechmatics" | "deepgram" | "groq".
    #[serde(default)]
    pub backend: Option<String>,
}

// ── Axum handler ──────────────────────────────────────────────────────────────

pub async fn handle_stream(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Query(q): Query<StreamQuery>,
) -> impl IntoResponse {
    let lang = q.lang.unwrap_or_else(|| "en".to_owned());
    let backend = q.backend.unwrap_or_else(|| "auto".to_owned());
    let cfg = state.stt_relay.clone();
    tracing::info!(lang, backend, "stt/stream: upgrade");

    ws.on_upgrade(move |socket| async move {
        if let Err(e) = run_relay(socket, cfg, backend, lang).await {
            tracing::warn!(error=%e, "stt/stream: relay ended");
        }
    })
}

// ── Orchestration ─────────────────────────────────────────────────────────────

async fn run_relay(
    client: axum::extract::ws::WebSocket,
    cfg: SttRelayConfig,
    backend: String,
    lang: String,
) -> Result<(), String> {
    let (client_tx, client_rx) = client.split();
    let client_tx = Arc::new(Mutex::new(client_tx));

    let want_sm = cfg.speechmatics_api_key.is_some()
        && matches!(backend.as_str(), "auto" | "speechmatics");
    let want_dg = cfg.deepgram_api_key.is_some()
        && matches!(backend.as_str(), "auto" | "deepgram");
    let want_gq = cfg.groq_api_key.is_some()
        && matches!(backend.as_str(), "auto" | "groq");

    if !want_sm && !want_dg && !want_gq {
        let _ = send_err(&client_tx, "no STT backend configured").await;
        return Err("no provider available".into());
    }

    // Try Speechmatics
    let (rx_after_sm, sm_result) = if want_sm {
        let key = cfg.speechmatics_api_key.as_deref().unwrap();
        match connect_speechmatics(key, &lang).await {
            Ok(up) => {
                send_ready(&client_tx, "speechmatics").await.ok();
                return pump_speechmatics(client_tx, client_rx, up).await;
            }
            Err(e) => {
                tracing::warn!("speechmatics connect failed: {e}");
                (client_rx, Err::<(), String>(e))
            }
        }
    } else {
        (client_rx, Err("skipped".into()))
    };
    let _ = sm_result;

    // Try Deepgram
    let (rx_after_dg, dg_result) = if want_dg {
        let key = cfg.deepgram_api_key.as_deref().unwrap();
        match connect_deepgram(key, &lang).await {
            Ok(up) => {
                send_ready(&client_tx, "deepgram").await.ok();
                return pump_deepgram(client_tx, rx_after_sm, up).await;
            }
            Err(e) => {
                tracing::warn!("deepgram connect failed: {e}");
                (rx_after_sm, Err::<(), String>(e))
            }
        }
    } else {
        (rx_after_sm, Err("skipped".into()))
    };
    let _ = dg_result;

    // Terminal fallback: Groq Whisper batch at end_of_audio
    if want_gq {
        let key = cfg.groq_api_key.as_deref().unwrap().to_owned();
        send_ready(&client_tx, "groq-batch").await.ok();
        return pump_groq_batch(client_tx, rx_after_dg, key).await;
    }

    let _ = send_err(&client_tx, "all STT providers failed").await;
    Err("exhausted providers".into())
}

// ── Speechmatics ──────────────────────────────────────────────────────────────

async fn connect_speechmatics(api_key: &str, lang: &str) -> Result<UpstreamWs, String> {
    let url = "wss://eu2.rt.speechmatics.com/v2/";
    let req = HttpReq::builder()
        .uri(url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Host", "eu2.rt.speechmatics.com")
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", generate_key())
        .body(())
        .map_err(|e| format!("speechmatics req: {e}"))?;

    let (mut ws, _) = timeout(Duration::from_secs(3), tokio_tungstenite::connect_async(req))
        .await
        .map_err(|_| "speechmatics connect timeout".to_owned())?
        .map_err(|e| format!("speechmatics connect: {e}"))?;

    let cfg = serde_json::json!({
        "message": "StartRecognition",
        "audio_format": { "type": "raw", "encoding": "pcm_s16le", "sample_rate": 16000 },
        "transcription_config": {
            "language": lang,
            "operating_point": "enhanced",
            "enable_partials": true,
            "max_delay": 1.5
        }
    });
    ws.send(WsMsg::Text(cfg.to_string()))
        .await
        .map_err(|e| format!("speechmatics cfg send: {e}"))?;
    Ok(ws)
}

async fn pump_speechmatics(
    client_tx: Arc<Mutex<ClientTx>>,
    client_rx: ClientRx,
    up: UpstreamWs,
) -> Result<(), String> {
    let (up_tx, up_rx) = up.split();
    let up_tx = Arc::new(Mutex::new(up_tx));

    let ctx_for_down = client_tx.clone();
    let up_tx_for_close = up_tx.clone();

    let down = tokio::spawn(async move {
        downlink_speechmatics(up_rx, ctx_for_down).await
    });
    let up = tokio::spawn(async move {
        uplink_speechmatics(client_rx, up_tx).await
    });

    let (_u, d) = tokio::join!(up, down);
    // Tell upstream to close cleanly
    let _ = up_tx_for_close.lock().await.send(WsMsg::Close(None)).await;
    d.unwrap_or(Err("downlink task panicked".into()))
}

async fn uplink_speechmatics(mut client_rx: ClientRx, up_tx: Arc<Mutex<UpTx>>) {
    let mut seq: u32 = 0;
    while let Some(Ok(msg)) = client_rx.next().await {
        match msg {
            Message::Binary(b) => {
                let mut g = up_tx.lock().await;
                if g.send(WsMsg::Binary(b)).await.is_err() {
                    break;
                }
                seq += 1;
            }
            Message::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                match v["type"].as_str() {
                    Some("end_of_audio") => {
                        let eos = serde_json::json!({
                            "message": "EndOfStream",
                            "last_seq_no": seq
                        });
                        let _ = up_tx.lock().await.send(WsMsg::Text(eos.to_string())).await;
                        break;
                    }
                    Some("cancel") => {
                        let _ = up_tx.lock().await.send(WsMsg::Close(None)).await;
                        break;
                    }
                    _ => {}
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
}

async fn downlink_speechmatics(
    mut up_rx: UpRx,
    client_tx: Arc<Mutex<ClientTx>>,
) -> Result<(), String> {
    while let Some(msg) = up_rx.next().await {
        let msg = msg.map_err(|e| format!("speechmatics down: {e}"))?;
        let text = match msg {
            WsMsg::Text(t) => t,
            WsMsg::Close(_) => break,
            _ => continue,
        };
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        match v["message"].as_str().unwrap_or("") {
            "AddPartialTranscript" => {
                let t = v["metadata"]["transcript"].as_str().unwrap_or("");
                if t.is_empty() {
                    continue;
                }
                let frame = serde_json::json!({"type":"partial","text":t});
                if client_tx
                    .lock()
                    .await
                    .send(Message::Text(frame.to_string()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            "AddTranscript" => {
                let t = v["metadata"]["transcript"].as_str().unwrap_or("");
                if t.is_empty() {
                    continue;
                }
                let frame =
                    serde_json::json!({"type":"final","text":t,"is_endpoint":true});
                if client_tx
                    .lock()
                    .await
                    .send(Message::Text(frame.to_string()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            "EndOfTranscript" => break,
            "Error" | "Warning" => {
                tracing::warn!("speechmatics: {text}");
            }
            _ => {}
        }
    }
    Ok(())
}

// ── Deepgram ──────────────────────────────────────────────────────────────────

async fn connect_deepgram(api_key: &str, lang: &str) -> Result<UpstreamWs, String> {
    let url = format!(
        "wss://api.deepgram.com/v1/listen?model=nova-3&encoding=linear16&sample_rate=16000&channels=1&interim_results=true&endpointing=300&smart_format=true&language={lang}"
    );
    let req = HttpReq::builder()
        .uri(&url)
        .header("Authorization", format!("Token {api_key}"))
        .header("Host", "api.deepgram.com")
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", generate_key())
        .body(())
        .map_err(|e| format!("deepgram req: {e}"))?;

    let (ws, _) = timeout(Duration::from_secs(3), tokio_tungstenite::connect_async(req))
        .await
        .map_err(|_| "deepgram connect timeout".to_owned())?
        .map_err(|e| format!("deepgram connect: {e}"))?;
    Ok(ws)
}

async fn pump_deepgram(
    client_tx: Arc<Mutex<ClientTx>>,
    client_rx: ClientRx,
    up: UpstreamWs,
) -> Result<(), String> {
    let (up_tx, up_rx) = up.split();
    let up_tx = Arc::new(Mutex::new(up_tx));

    let ctx_for_down = client_tx.clone();
    let down = tokio::spawn(async move {
        downlink_deepgram(up_rx, ctx_for_down).await
    });
    let up = tokio::spawn(async move {
        uplink_deepgram(client_rx, up_tx).await
    });

    let (_u, d) = tokio::join!(up, down);
    d.unwrap_or(Err("downlink task panicked".into()))
}

async fn uplink_deepgram(mut client_rx: ClientRx, up_tx: Arc<Mutex<UpTx>>) {
    while let Some(Ok(msg)) = client_rx.next().await {
        match msg {
            Message::Binary(b) => {
                let mut g = up_tx.lock().await;
                if g.send(WsMsg::Binary(b)).await.is_err() {
                    break;
                }
            }
            Message::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                match v["type"].as_str() {
                    Some("end_of_audio") => {
                        let mut g = up_tx.lock().await;
                        let _ = g
                            .send(WsMsg::Text(r#"{"type":"CloseStream"}"#.to_owned()))
                            .await;
                        break;
                    }
                    Some("cancel") => {
                        let _ = up_tx.lock().await.send(WsMsg::Close(None)).await;
                        break;
                    }
                    _ => {}
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
}

async fn downlink_deepgram(
    mut up_rx: UpRx,
    client_tx: Arc<Mutex<ClientTx>>,
) -> Result<(), String> {
    while let Some(msg) = up_rx.next().await {
        let msg = msg.map_err(|e| format!("deepgram down: {e}"))?;
        let text = match msg {
            WsMsg::Text(t) => t,
            WsMsg::Close(_) => break,
            _ => continue,
        };
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let alt = &v["channel"]["alternatives"][0]["transcript"];
        let t = alt.as_str().unwrap_or("");
        if t.is_empty() {
            continue;
        }
        let is_final = v["is_final"].as_bool().unwrap_or(false);
        let speech_final = v["speech_final"].as_bool().unwrap_or(false);
        let frame = if is_final {
            serde_json::json!({"type":"final","text":t,"is_endpoint":speech_final})
        } else {
            serde_json::json!({"type":"partial","text":t})
        };
        if client_tx
            .lock()
            .await
            .send(Message::Text(frame.to_string()))
            .await
            .is_err()
        {
            break;
        }
    }
    Ok(())
}

// ── Groq terminal fallback ───────────────────────────────────────────────────

async fn pump_groq_batch(
    client_tx: Arc<Mutex<ClientTx>>,
    mut client_rx: ClientRx,
    api_key: String,
) -> Result<(), String> {
    let mut pcm: Vec<u8> = Vec::with_capacity(64 * 1024);
    while let Some(Ok(msg)) = client_rx.next().await {
        match msg {
            Message::Binary(b) => {
                if pcm.len() + b.len() <= 960 * 1024 {
                    pcm.extend_from_slice(&b);
                }
            }
            Message::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                if matches!(v["type"].as_str(), Some("end_of_audio") | Some("cancel")) {
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    if pcm.len() < 2048 {
        let _ = send_err(&client_tx, "recording too short").await;
        return Ok(());
    }

    let wav = pcm_to_wav(&pcm).map_err(|e| format!("wav: {e}"))?;
    let text = upload_groq(&wav, &api_key)
        .await
        .map_err(|e| format!("groq: {e}"))?;

    let frame = serde_json::json!({"type":"final","text":text,"is_endpoint":true});
    let _ = client_tx
        .lock()
        .await
        .send(Message::Text(frame.to_string()))
        .await;
    Ok(())
}

fn pcm_to_wav(pcm_s16le_mono_16k: &[u8]) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = std::io::Cursor::new(Vec::with_capacity(pcm_s16le_mono_16k.len() + 44));
    {
        let mut writer =
            hound::WavWriter::new(&mut cursor, spec).map_err(|e| format!("wav w: {e}"))?;
        for chunk in pcm_s16le_mono_16k.chunks_exact(2) {
            let s = i16::from_le_bytes([chunk[0], chunk[1]]);
            writer
                .write_sample(s)
                .map_err(|e| format!("wav s: {e}"))?;
        }
        writer.finalize().map_err(|e| format!("wav f: {e}"))?;
    }
    Ok(cursor.into_inner())
}

async fn upload_groq(wav: &[u8], api_key: &str) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("reqwest: {e}"))?;
    let part = reqwest::multipart::Part::bytes(wav.to_vec())
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .map_err(|e| format!("mime: {e}"))?;
    let form = reqwest::multipart::Form::new()
        .part("file", part)
        .text("model", "whisper-large-v3-turbo")
        .text("language", "en")
        .text("response_format", "json");
    let resp = client
        .post("https://api.groq.com/openai/v1/audio/transcriptions")
        .bearer_auth(api_key)
        .multipart(form)
        .send()
        .await
        .map_err(|e| format!("send: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("status {}", resp.status()));
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| format!("parse: {e}"))?;
    Ok(v["text"].as_str().unwrap_or("").trim().to_owned())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

async fn send_ready(tx: &Arc<Mutex<ClientTx>>, backend: &str) -> Result<(), axum::Error> {
    let f = serde_json::json!({"type":"ready","backend":backend});
    tx.lock().await.send(Message::Text(f.to_string())).await
}

async fn send_err(tx: &Arc<Mutex<ClientTx>>, msg: &str) -> Result<(), axum::Error> {
    let f = serde_json::json!({"type":"error","message":msg});
    tx.lock().await.send(Message::Text(f.to_string())).await
}
