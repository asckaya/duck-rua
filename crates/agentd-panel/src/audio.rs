use std::sync::Arc;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::state::Panel;

const BACKLOG: usize = 64;

const DEFAULT_RATE: u32 = 24000;
const DEFAULT_CHANNELS: u8 = 1;

const EARS_RATE: u32 = 16000;

const BUSY: &str = "someone else is holding the microphone";

const LEASE: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Debug)]
pub(crate) struct Chunk {
    rate: u32,
    channels: u8,
    pcm: Bytes,
}

#[derive(Debug)]
pub(crate) struct Audio {
    playing: broadcast::Sender<Chunk>,
    recorded: broadcast::Sender<Chunk>,
    heard: broadcast::Sender<Arc<str>>,
    speaking: std::sync::Mutex<Option<(String, std::time::Instant)>>,
}

impl Audio {
    pub(crate) fn new() -> Self {
        Self {
            playing: broadcast::channel(BACKLOG).0,
            recorded: broadcast::channel(BACKLOG).0,
            heard: broadcast::channel(BACKLOG).0,
            speaking: std::sync::Mutex::new(None),
        }
    }

    pub(crate) fn listeners(&self) -> usize {
        self.recorded.receiver_count()
    }

    fn hold(&self, session: &str) -> bool {
        let mut held = self.speaking.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match held.as_ref() {
            Some((holder, at)) if holder != session && at.elapsed() < LEASE => false,
            _ => {
                *held = Some((session.to_owned(), std::time::Instant::now()));
                true
            }
        }
    }

    fn renew(&self, session: &str) {
        let mut held = self.speaking.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *held = Some((session.to_owned(), std::time::Instant::now()));
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self::new()
    }
}

fn take_microphone(audio: &Audio, session: &str) -> Result<(), Response> {
    if audio.hold(session) { Ok(()) } else { Err(refuse(StatusCode::CONFLICT, BUSY)) }
}

fn ears_rate(query: &str) -> Result<u32, String> {
    let rate: u32 = param(query, "rate").and_then(|value| value.parse().ok()).unwrap_or(0);
    if rate == EARS_RATE { Ok(rate) } else { Err(format!("the ears run at {EARS_RATE} Hz, and this is {rate} Hz")) }
}

fn param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

fn refuse(status: StatusCode, error: impl Into<String>) -> Response {
    (status, Json(json!({ "error": error.into() }))).into_response()
}

fn relay<T, F>(rx: broadcast::Receiver<T>, frame: F) -> Response
where
    T: Clone + Send + 'static,
    F: Fn(&T) -> String + Send + 'static,
{
    let stream = BroadcastStream::new(rx)
        .filter_map(|received| received.ok())
        .map(move |payload| Ok::<_, std::convert::Infallible>(SseEvent::default().data(frame(&payload))));
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

pub(crate) async fn play(State(panel): State<Panel>, RawQuery(query): RawQuery, body: Body) -> Response {
    let query = query.unwrap_or_default();
    let rate: u32 = param(&query, "rate").and_then(|value| value.parse().ok()).unwrap_or(DEFAULT_RATE);
    let channels: u8 = param(&query, "channels").and_then(|value| value.parse().ok()).unwrap_or(DEFAULT_CHANNELS);

    let mut chunks = body.into_data_stream();
    let mut bytes = 0;
    while let Some(chunk) = chunks.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => return refuse(StatusCode::BAD_REQUEST, error.to_string()),
        };
        if chunk.is_empty() {
            continue;
        }
        bytes += chunk.len();
        let _ = panel.audio.playing.send(Chunk { rate, channels, pcm: chunk });
    }

    Json(json!({
        "ok": true,
        "viewers": panel.audio.playing.receiver_count(),
        "bytes": bytes,
    }))
    .into_response()
}

pub(crate) async fn play_stream(State(panel): State<Panel>) -> Response {
    relay(panel.audio.playing.subscribe(), |chunk| {
        json!({
            "kind": "audio",
            "rate": chunk.rate,
            "channels": chunk.channels,
            "pcm": BASE64.encode(&chunk.pcm),
        })
        .to_string()
    })
}

pub(crate) async fn mic(State(panel): State<Panel>, RawQuery(query): RawQuery, body: Body) -> Response {
    let query = query.unwrap_or_default();
    if let Err(error) = ears_rate(&query) {
        return refuse(StatusCode::BAD_REQUEST, error);
    }
    let session = param(&query, "session").unwrap_or("anonymous").to_owned();
    if let Err(response) = take_microphone(&panel.audio, &session) {
        return response;
    }

    let mut samples = Samples::default();
    let mut chunks = body.into_data_stream();
    let mut bytes = 0;
    while let Some(chunk) = chunks.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => return refuse(StatusCode::BAD_REQUEST, error.to_string()),
        };
        bytes += chunk.len();
        panel.audio.renew(&session);
        let pcm = samples.even(&chunk);
        if pcm.is_empty() {
            continue;
        }
        let _ = panel.audio.recorded.send(Chunk { rate: EARS_RATE, channels: 1, pcm: Bytes::from(pcm) });
    }

    Json(json!({ "ok": true, "bytes": bytes })).into_response()
}

pub(crate) async fn mic_stream(State(panel): State<Panel>) -> Response {
    relay(panel.audio.recorded.subscribe(), |chunk| {
        json!({
            "kind": "pcm",
            "rate": chunk.rate,
            "pcm": BASE64.encode(&chunk.pcm),
        })
        .to_string()
    })
}

pub(crate) async fn mic_ws(
    upgrade: WebSocketUpgrade,
    State(panel): State<Panel>,
    RawQuery(query): RawQuery,
) -> Response {
    let query = query.unwrap_or_default();
    if let Err(error) = ears_rate(&query) {
        return refuse(StatusCode::BAD_REQUEST, error);
    }
    let session = param(&query, "session").unwrap_or("anonymous").to_owned();
    upgrade.on_upgrade(move |socket| stream_mic(socket, panel, session))
}

async fn stream_mic(mut socket: WebSocket, panel: Panel, session: String) {
    if !panel.audio.hold(&session) {
        let _ = socket.send(Message::Text(BUSY.to_owned().into())).await;
        return;
    }

    let mut samples = Samples::default();
    let mut bytes = 0usize;
    while let Some(message) = socket.recv().await {
        match message {
            Ok(Message::Binary(chunk)) => {
                bytes += chunk.len();
                panel.audio.renew(&session);
                let pcm = samples.even(&chunk);
                if pcm.is_empty() {
                    continue;
                }
                let _ = panel.audio.recorded.send(Chunk { rate: EARS_RATE, channels: 1, pcm: Bytes::from(pcm) });
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let _ = bytes;
}

pub(crate) async fn heard(State(panel): State<Panel>, body: Bytes) -> Response {
    let Ok(text) = std::str::from_utf8(&body) else {
        return refuse(StatusCode::BAD_REQUEST, "a heard event is UTF-8 JSON");
    };
    let parsed: Value = match serde_json::from_str(text) {
        Ok(parsed) => parsed,
        Err(error) => return refuse(StatusCode::BAD_REQUEST, error.to_string()),
    };
    if parsed.get("kind").and_then(Value::as_str).is_none() {
        return refuse(StatusCode::BAD_REQUEST, "a heard event is one JSON object with a string `kind`");
    }

    let _ = panel.audio.heard.send(Arc::from(text));
    Json(json!({
        "ok": true,
        "viewers": panel.audio.heard.receiver_count(),
    }))
    .into_response()
}

pub(crate) async fn heard_stream(State(panel): State<Panel>) -> Response {
    relay(panel.audio.heard.subscribe(), |text| text.to_string())
}

#[derive(Debug, Default)]
struct Samples {
    carry: Option<u8>,
}

impl Samples {
    fn even(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(chunk.len() + 1);
        if let Some(carry) = self.carry.take() {
            bytes.push(carry);
        }
        bytes.extend_from_slice(chunk);
        let even = bytes.len() & !1;
        self.carry = bytes.get(even).copied();
        bytes.truncate(even);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_odd_body_loses_only_its_last_byte() {
        let mut samples = Samples::default();
        assert_eq!(samples.even(&[0x01, 0x02, 0x03]), [0x01, 0x02]);
        assert_eq!(samples.even(&[0x04]), [0x03, 0x04]);
        assert!(samples.even(&[]).is_empty());

        let mut samples = Samples::default();
        let sent: usize =
            [&[1u8, 2][..], &[3, 4], &[5, 6], &[7]].into_iter().map(|chunk| samples.even(chunk).len()).sum();
        assert_eq!(sent, 6);
    }

    #[test]
    fn a_second_producer_is_refused_the_microphone() {
        let audio = Audio::new();
        take_microphone(&audio, "one").expect("the first producer gets the microphone");
        assert_eq!(take_microphone(&audio, "two").unwrap_err().status(), StatusCode::CONFLICT);
        assert_eq!(BUSY, "someone else is holding the microphone");

        audio.renew("one");
        assert!(take_microphone(&audio, "one").is_ok());
        assert!(take_microphone(&audio, "two").is_err());
        *audio.speaking.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(("one".to_owned(), std::time::Instant::now() - LEASE - std::time::Duration::from_millis(1)));
        assert!(take_microphone(&audio, "two").is_ok());
    }

    #[test]
    fn the_ears_refuse_any_other_rate() {
        assert_eq!(ears_rate("rate=16000"), Ok(16000));
        assert_eq!(ears_rate("rate=24000"), Err("the ears run at 16000 Hz, and this is 24000 Hz".to_owned()));
        assert_eq!(ears_rate(""), Err("the ears run at 16000 Hz, and this is 0 Hz".to_owned()));
        assert_eq!(ears_rate("rate=fast"), Err("the ears run at 16000 Hz, and this is 0 Hz".to_owned()));
    }

    #[test]
    fn a_query_names_its_parameters() {
        assert_eq!(param("rate=24000&channels=2", "rate"), Some("24000"));
        assert_eq!(param("rate=24000&channels=2", "channels"), Some("2"));
        assert_eq!(param("rate=24000", "channels"), None);
        assert_eq!(param("", "rate"), None);
    }

    #[tokio::test]
    async fn a_player_gets_one_frame_per_chunk() {
        let (tx, _) = broadcast::channel::<Chunk>(4);
        let response = relay(tx.subscribe(), |chunk: &Chunk| {
            json!({
                "kind": "audio",
                "rate": chunk.rate,
                "channels": chunk.channels,
                "pcm": BASE64.encode(&chunk.pcm),
            })
            .to_string()
        });
        assert_eq!(response.headers().get("content-type").unwrap(), "text/event-stream");
        let _ = tx.send(Chunk { rate: 24000, channels: 1, pcm: Bytes::from_static(&[1, 2]) });
        drop(tx);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.expect("the body");
        let text = String::from_utf8_lossy(&body);
        let frame = text.trim().strip_prefix("data: ").expect("a data frame");
        assert_eq!(
            serde_json::from_str::<Value>(frame).expect("json"),
            json!({ "kind": "audio", "rate": 24000, "channels": 1, "pcm": "AQI=" })
        );
    }

    #[tokio::test]
    async fn a_laggard_viewer_is_skipped_not_stalled() {
        let (tx, rx) = broadcast::channel::<Chunk>(1);
        for byte in 1..=3u8 {
            let _ = tx.send(Chunk { rate: EARS_RATE, channels: 1, pcm: Bytes::from(vec![byte, byte]) });
        }
        drop(tx);
        let response =
            relay(rx, |chunk: &Chunk| json!({ "kind": "pcm", "pcm": BASE64.encode(&chunk.pcm) }).to_string());
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.expect("the body");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("AwM="), "the newest chunk is missing: {text}");
        assert!(!text.contains("AQE="), "a chunk the channel dropped came back: {text}");
        assert_eq!(text.matches("data: ").count(), 1, "frames: {text}");
    }
}
