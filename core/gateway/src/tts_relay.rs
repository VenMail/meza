//! Realtime TTS WebSocket relay.
//!
//! Client opens `GET /v1/tts/stream` as a WebSocket, sends one `speak`
//! frame, and receives PCM s16le 24 kHz audio chunks + phoneme-timed
//! viseme events back. Cartesia Sonic is primary; Kokoro (MP3-encoded
//! HTTP fallback) takes over on connect failure.
//!
//! ### Wire protocol
//! ```text
//! C→G  {"type":"speak","text":"…","voice":"sonic-english","speed":1.0}
//! C→G  {"type":"cancel"}                   // barge-in, halts stream
//! G→C  {"type":"ready","backend":"cartesia"}
//! G→C  binary: raw PCM s16le 24 kHz mono
//! G→C  {"type":"viseme","shape":"ahh","offset_ms":420,"duration_ms":80}
//! G→C  {"type":"complete"}
//! G→C  {"type":"error","message":"…"}
//! ```
//!
//! Mezaam viseme vocabulary matches `app/lib/companion/meza_visemes.dart`.
//! Cartesia emits timed phonemes (ARPABET-ish); we map them to the
//! 8-entry enum. Kokoro returns a completed MP3 → we decode with
//! `symphonia`, emit PCM in ~40 ms frames, and fake viseme timing
//! from grapheme cadence (good enough for fallback).

use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{ws::Message, State, WebSocketUpgrade},
    response::IntoResponse,
};
use futures::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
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

// ── Config ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct TtsRelayConfig {
    pub cartesia_api_key: Option<String>,
    /// Optional Cartesia voice id (falls back to their default).
    pub cartesia_voice_id: Option<String>,
    /// Kokoro fallback endpoint (defaults to the public HTTPS relay).
    pub kokoro_base_url: String,
}

impl TtsRelayConfig {
    pub fn from_env() -> Self {
        fn env(n: &str) -> Option<String> {
            std::env::var(n).ok().filter(|s| !s.is_empty())
        }
        Self {
            cartesia_api_key: env("CARTESIA_API_KEY"),
            cartesia_voice_id: env("CARTESIA_VOICE_ID"),
            kokoro_base_url: env("KOKORO_BASE_URL")
                .unwrap_or_else(|| "https://api.kokorotts.com".to_owned()),
        }
    }
}

// ── Viseme vocabulary (mirror of meza_visemes.dart) ──────────────────────────

#[derive(Debug, Clone, Copy)]
enum Viseme {
    Ahh,
    Eee,
    Ohh,
    Ooo,
    Fv,
    Lnt,
    Mbp,
    Rest,
}

impl Viseme {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ahh => "ahh",
            Self::Eee => "eee",
            Self::Ohh => "ohh",
            Self::Ooo => "ooo",
            Self::Fv => "fv",
            Self::Lnt => "lnt",
            Self::Mbp => "mbp",
            Self::Rest => "rest",
        }
    }
}

/// Map a Cartesia phoneme (rough ARPABET / IPA hybrid) to our enum.
/// Cartesia documents phonemes loosely; we normalise on first char class
/// + a few well-known digraphs. Unknown phonemes fall back to `rest`.
fn phoneme_to_viseme(raw: &str) -> Viseme {
    let p = raw.trim().to_ascii_lowercase();
    if p.is_empty() {
        return Viseme::Rest;
    }
    let head: String = p.chars().take(2).collect();
    match head.as_str() {
        "aa" | "ae" | "ah" | "ao" | "aw" | "ay" => Viseme::Ahh,
        "iy" | "ih" | "ey" | "eh" => Viseme::Eee,
        "ow" | "oh" | "ov" => Viseme::Ohh,
        "uw" | "uh" | "oo" => Viseme::Ooo,
        "f" | "v" | "fv" => Viseme::Fv,
        "m" | "b" | "p" | "mb" | "bp" | "mp" => Viseme::Mbp,
        "l" | "n" | "t" | "d" | "s" | "z" | "th" | "ln" | "nt" => Viseme::Lnt,
        _ => match p.chars().next().unwrap_or(' ') {
            'a' | 'e' | 'i' => Viseme::Ahh,
            'o' => Viseme::Ohh,
            'u' => Viseme::Ooo,
            'f' | 'v' => Viseme::Fv,
            'm' | 'b' | 'p' => Viseme::Mbp,
            _ => Viseme::Lnt,
        },
    }
}

// ── Axum handler ──────────────────────────────────────────────────────────────

pub async fn handle_stream(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let cfg = state.tts_relay.clone();
    tracing::info!("tts/stream: upgrade");
    ws.on_upgrade(move |socket| async move {
        if let Err(e) = run_relay(socket, cfg).await {
            tracing::warn!(error=%e, "tts/stream: relay ended");
        }
    })
}

async fn run_relay(
    client: axum::extract::ws::WebSocket,
    cfg: TtsRelayConfig,
) -> Result<(), String> {
    let (client_tx, mut client_rx) = client.split();
    let client_tx = Arc::new(Mutex::new(client_tx));

    // Wait for the client's first `speak` frame.
    let first = match client_rx.next().await {
        Some(Ok(Message::Text(t))) => t,
        _ => {
            let _ = send_err(&client_tx, "expected speak frame").await;
            return Ok(());
        }
    };
    let req: serde_json::Value = serde_json::from_str(&first).unwrap_or_default();
    if req["type"].as_str() != Some("speak") {
        let _ = send_err(&client_tx, "first frame must be type=speak").await;
        return Ok(());
    }
    let text = req["text"].as_str().unwrap_or("").trim();
    if text.is_empty() {
        let _ = send_err(&client_tx, "empty text").await;
        return Ok(());
    }
    let speed = req["speed"].as_f64().unwrap_or(1.0);
    let voice = req["voice"].as_str().map(ToOwned::to_owned);

    // Try Cartesia first
    if let Some(key) = cfg.cartesia_api_key.as_deref() {
        let voice_id = voice
            .clone()
            .or_else(|| cfg.cartesia_voice_id.clone())
            .unwrap_or_else(|| "a0e99841-438c-4a64-b679-ae501e7d6091".to_owned());
        match speak_cartesia(client_tx.clone(), client_rx, key, text, &voice_id, speed).await {
            Ok(()) => return Ok(()),
            Err((rx_back, e)) => {
                tracing::warn!("cartesia failed: {e} — falling back to kokoro");
                client_rx = rx_back;
            }
        }
    }

    // Fallback: Kokoro
    speak_kokoro(client_tx, client_rx, &cfg.kokoro_base_url, text, speed).await
}

// ── Cartesia ──────────────────────────────────────────────────────────────────

async fn speak_cartesia(
    client_tx: Arc<Mutex<ClientTx>>,
    mut client_rx: ClientRx,
    api_key: &str,
    text: &str,
    voice_id: &str,
    speed: f64,
) -> Result<(), (ClientRx, String)> {
    let url = "wss://api.cartesia.ai/tts/websocket?cartesia_version=2024-11-13";
    let req = match HttpReq::builder()
        .uri(url)
        .header("X-API-Key", api_key)
        .header("Host", "api.cartesia.ai")
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", generate_key())
        .body(())
    {
        Ok(r) => r,
        Err(e) => return Err((client_rx, format!("cartesia req: {e}"))),
    };

    let (mut ws, _) = match timeout(
        Duration::from_secs(3),
        tokio_tungstenite::connect_async(req),
    )
    .await
    {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return Err((client_rx, format!("cartesia connect: {e}"))),
        Err(_) => return Err((client_rx, "cartesia connect timeout".into())),
    };

    // Start synthesis
    let synth = serde_json::json!({
        "model_id": "sonic-english",
        "transcript": text,
        "voice": { "mode": "id", "id": voice_id },
        "output_format": {
            "container": "raw",
            "encoding": "pcm_s16le",
            "sample_rate": 24000
        },
        "language": "en",
        "speed": speed,
        "add_timestamps": true,
        "add_phoneme_timestamps": true,
        "context_id": uuid::Uuid::new_v4().to_string(),
    });
    if let Err(e) = ws.send(WsMsg::Text(synth.to_string())).await {
        return Err((client_rx, format!("cartesia send: {e}")));
    }

    if send_ready(&client_tx, "cartesia").await.is_err() {
        return Err((client_rx, "client closed".into()));
    }

    // Pump: watch client for cancel, upstream for audio/phonemes.
    let mut audio_offset_ms: u32 = 0;
    const BYTES_PER_MS_24K_S16LE: u32 = 48; // 24000 Hz * 2 bytes / 1000 ms

    loop {
        tokio::select! {
            biased;
            c = client_rx.next() => {
                match c {
                    Some(Ok(Message::Text(t))) => {
                        let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                        if v["type"].as_str() == Some("cancel") {
                            let _ = ws.send(WsMsg::Close(None)).await;
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
            up = ws.next() => {
                let msg = match up {
                    Some(Ok(m)) => m,
                    Some(Err(e)) => {
                        tracing::warn!("cartesia upstream: {e}");
                        break;
                    }
                    None => break,
                };
                match msg {
                    WsMsg::Text(t) => {
                        let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                        match v["type"].as_str().unwrap_or("") {
                            "chunk" => {
                                // Cartesia emits base64-encoded audio on text frames too
                                if let Some(b64) = v["data"].as_str() {
                                    if let Ok(bytes) = base64_decode(b64) {
                                        audio_offset_ms = audio_offset_ms
                                            .saturating_add((bytes.len() as u32) / BYTES_PER_MS_24K_S16LE);
                                        let mut g = client_tx.lock().await;
                                        if g.send(Message::Binary(bytes)).await.is_err() { break; }
                                    }
                                }
                            }
                            "timestamps" => {
                                // Word-level timestamps (optional; skipped — we use phonemes)
                            }
                            "phoneme_timestamps" => {
                                // Shape: {"phonemes":["AH","B",...], "start_times":[...], "end_times":[...]}
                                if let (Some(ph), Some(s), Some(e)) = (
                                    v["phonemes"].as_array(),
                                    v["start_times"].as_array(),
                                    v["end_times"].as_array(),
                                ) {
                                    for (i, p) in ph.iter().enumerate() {
                                        let phoneme = p.as_str().unwrap_or("");
                                        let start = s.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
                                        let end = e.get(i).and_then(|x| x.as_f64()).unwrap_or(start);
                                        let offset_ms = (start * 1000.0) as u32;
                                        let duration_ms = ((end - start) * 1000.0).max(40.0) as u32;
                                        let viseme = phoneme_to_viseme(phoneme);
                                        let frame = serde_json::json!({
                                            "type":"viseme",
                                            "shape": viseme.as_str(),
                                            "offset_ms": offset_ms,
                                            "duration_ms": duration_ms,
                                        });
                                        let mut g = client_tx.lock().await;
                                        if g.send(Message::Text(frame.to_string())).await.is_err() {
                                            return Ok(());
                                        }
                                    }
                                }
                            }
                            "done" => {
                                let _ = client_tx
                                    .lock()
                                    .await
                                    .send(Message::Text(r#"{"type":"complete"}"#.to_owned()))
                                    .await;
                                break;
                            }
                            "error" => {
                                let msg = v["error"].as_str().unwrap_or("cartesia error");
                                tracing::warn!("cartesia error: {msg}");
                                return Err((client_rx, msg.to_owned()));
                            }
                            _ => {}
                        }
                    }
                    WsMsg::Binary(b) => {
                        audio_offset_ms = audio_offset_ms
                            .saturating_add((b.len() as u32) / BYTES_PER_MS_24K_S16LE);
                        let mut g = client_tx.lock().await;
                        if g.send(Message::Binary(b)).await.is_err() { break; }
                    }
                    WsMsg::Close(_) => break,
                    _ => {}
                }
            }
        }
    }

    let _ = client_tx
        .lock()
        .await
        .send(Message::Text(r#"{"type":"complete"}"#.to_owned()))
        .await;
    Ok(())
}

fn base64_decode(s: &str) -> Result<Vec<u8>, base64::DecodeError> {
    use base64::{engine::general_purpose, Engine as _};
    general_purpose::STANDARD.decode(s)
}

// ── Kokoro fallback ───────────────────────────────────────────────────────────

async fn speak_kokoro(
    client_tx: Arc<Mutex<ClientTx>>,
    mut client_rx: ClientRx,
    base_url: &str,
    text: &str,
    speed: f64,
) -> Result<(), String> {
    if send_ready(&client_tx, "kokoro").await.is_err() {
        return Ok(());
    }

    // Fire a single HTTP request to Kokoro's /v1/audio/speech
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("reqwest: {e}"))?;
    let resp = client
        .post(format!("{base_url}/v1/audio/speech"))
        .json(&serde_json::json!({
            "model": "kokoro",
            "voice": "af_bella",
            "input": text,
            "response_format": "mp3",
            "speed": speed,
        }))
        .send()
        .await
        .map_err(|e| format!("kokoro send: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("kokoro status {}", resp.status()));
    }
    let mp3 = resp
        .bytes()
        .await
        .map_err(|e| format!("kokoro body: {e}"))?;

    // Decode MP3 → PCM s16le mono 24 kHz
    let pcm = match decode_mp3_to_pcm_s16_24k(&mp3) {
        Ok(p) => p,
        Err(e) => {
            let _ = send_err(&client_tx, &format!("kokoro decode: {e}")).await;
            return Err(e);
        }
    };

    // Emit faked visemes first so the client can start animating as audio plays.
    emit_faked_visemes(&client_tx, text, pcm.len()).await;

    // Ship PCM in ~40 ms frames (24 kHz * 2 bytes * 0.04 s = 1920 bytes)
    const FRAME: usize = 1920;
    let mut i = 0;
    while i < pcm.len() {
        // Non-blocking check for cancel
        if let Ok(Some(Ok(msg))) = tokio::time::timeout(
            Duration::from_millis(1),
            client_rx.next(),
        )
        .await
        {
            if let Message::Text(t) = msg {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                if v["type"].as_str() == Some("cancel") {
                    break;
                }
            }
        }
        let end = (i + FRAME).min(pcm.len());
        let chunk = pcm[i..end].to_vec();
        i = end;
        let mut g = client_tx.lock().await;
        if g.send(Message::Binary(chunk)).await.is_err() {
            break;
        }
        drop(g);
        // Pace at wall-clock so the client doesn't buffer the whole thing.
        tokio::time::sleep(Duration::from_millis(38)).await;
    }

    let _ = client_tx
        .lock()
        .await
        .send(Message::Text(r#"{"type":"complete"}"#.to_owned()))
        .await;
    Ok(())
}

/// Decode an MP3 byte blob into 24 kHz s16le mono PCM using symphonia.
fn decode_mp3_to_pcm_s16_24k(mp3: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Cursor;
    use symphonia::core::audio::{AudioBufferRef, Signal};
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let cursor = Cursor::new(mp3.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("probe: {e}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or("no default track")?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("codec: {e}"))?;

    let src_rate = track.codec_params.sample_rate.unwrap_or(24000) as f32;
    let resample_ratio = 24000.0 / src_rate;

    let mut out: Vec<u8> = Vec::with_capacity(mp3.len() * 4);
    let mut pending: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(symphonia::core::errors::Error::IoError(_)) => break,
            Err(e) => return Err(format!("packet: {e}")),
        };
        if packet.track_id() != track.id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("decode: {e}")),
        };
        let samples: Vec<f32> = match decoded {
            AudioBufferRef::F32(buf) => {
                let ch = buf.spec().channels.count();
                let mut mono: Vec<f32> = Vec::with_capacity(buf.frames());
                if ch == 1 {
                    mono.extend_from_slice(buf.chan(0));
                } else {
                    let l = buf.chan(0);
                    let r = buf.chan(1);
                    for i in 0..buf.frames() {
                        mono.push((l[i] + r[i]) * 0.5);
                    }
                }
                mono
            }
            AudioBufferRef::S16(buf) => {
                let ch = buf.spec().channels.count();
                let mut mono: Vec<f32> = Vec::with_capacity(buf.frames());
                if ch == 1 {
                    mono.extend(buf.chan(0).iter().map(|s| *s as f32 / 32768.0));
                } else {
                    let l = buf.chan(0);
                    let r = buf.chan(1);
                    for i in 0..buf.frames() {
                        mono.push((l[i] as f32 + r[i] as f32) * 0.5 / 32768.0);
                    }
                }
                mono
            }
            _ => continue,
        };
        pending.extend(samples);

        // Cheap linear resample. Source count → target = count * ratio.
        let src = std::mem::take(&mut pending);
        let target_n = (src.len() as f32 * resample_ratio).floor() as usize;
        if target_n == 0 {
            pending = src;
            continue;
        }
        for i in 0..target_n {
            let sx = (i as f32) / resample_ratio;
            let sj = sx.floor() as usize;
            let frac = sx - sj as f32;
            let a = src.get(sj).copied().unwrap_or(0.0);
            let b = src.get(sj + 1).copied().unwrap_or(a);
            let s = a + (b - a) * frac;
            let clamped = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            out.extend_from_slice(&clamped.to_le_bytes());
        }
        // Keep remainder for next packet
        let consumed = (target_n as f32 / resample_ratio).ceil() as usize;
        if consumed < src.len() {
            pending = src[consumed..].to_vec();
        }
    }
    Ok(out)
}

/// Fake viseme timing by stepping graphemes across the total audio
/// duration. Only used on the Kokoro fallback where no real phoneme
/// track is available.
async fn emit_faked_visemes(
    client_tx: &Arc<Mutex<ClientTx>>,
    text: &str,
    pcm_bytes: usize,
) {
    let total_ms: u32 = ((pcm_bytes as u64) * 1000 / (24000 * 2)) as u32;
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.is_empty() || total_ms == 0 {
        return;
    }
    let per = (total_ms as f32) / (chars.len() as f32);
    let mut offset: f32 = 0.0;
    for c in chars {
        let viseme = match c.to_ascii_lowercase() {
            'a' | 'e' | 'i' => Viseme::Ahh,
            'o' => Viseme::Ohh,
            'u' => Viseme::Ooo,
            'f' | 'v' => Viseme::Fv,
            'm' | 'b' | 'p' => Viseme::Mbp,
            _ => Viseme::Lnt,
        };
        let frame = serde_json::json!({
            "type":"viseme",
            "shape": viseme.as_str(),
            "offset_ms": offset as u32,
            "duration_ms": per.max(40.0) as u32,
        });
        let mut g = client_tx.lock().await;
        if g.send(Message::Text(frame.to_string())).await.is_err() {
            return;
        }
        drop(g);
        offset += per;
    }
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
