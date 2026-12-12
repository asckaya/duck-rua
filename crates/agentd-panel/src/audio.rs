//! `/api/play`, `/api/mic` and `/api/heard`: the sound that goes in and out of the page.
//!
//! Three streams, each one producer to many viewers. Audio is not a value with a newest version —
//! a player needs every chunk, in order — so each direction is a broadcast channel: a viewer that
//! falls behind misses what it missed instead of holding up the producer or the other viewers.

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

/// Chunks a viewer may fall behind before the channel starts dropping them: 64 × 64 kB is four
/// seconds of 24 kHz stereo PCM, more than a browser playing an `<audio>` stream ever needs.
const BACKLOG: usize = 64;

/// What a player gets when the producer did not say: the rate the mouth speaks at.
const DEFAULT_RATE: u32 = 24000;
const DEFAULT_CHANNELS: u8 = 1;

/// The ears have one rate, the one the wake-word model was trained on.
const EARS_RATE: u32 = 16000;

const BUSY: &str = "someone else is holding the microphone";

/// How long a producer keeps the microphone after its last POST.
///
/// A browser cannot stream a request body without HTTP/2, so the page sends one POST per 100 ms
/// of audio. The microphone is therefore a lease renewed by each POST, not a lock held for the
/// length of one body: two seconds of silence is a page that stopped talking, and the next tab to
/// open the microphone takes over.
const LEASE: std::time::Duration = std::time::Duration::from_secs(2);

/// One block of PCM on its way to every viewer, with the format it was recorded in.
#[derive(Clone, Debug)]
pub(crate) struct Chunk {
    rate: u32,
    channels: u8,
    pcm: Bytes,
}

/// The panel's audio, in both directions.
#[derive(Debug)]
pub(crate) struct Audio {
    /// Chunks from `POST /api/play` to every `GET /api/play` player.
    playing: broadcast::Sender<Chunk>,
    /// Samples from the one `POST /api/mic` to every `GET /api/mic` consumer.
    recorded: broadcast::Sender<Chunk>,
    /// Events from the `listen` process to every `GET /api/heard` viewer, as the JSON text they
    /// arrived as — a relay that re-encodes is a relay that can change what it was told.
    heard: broadcast::Sender<Arc<str>>,
    /// Who holds the microphone and when its last `POST /api/mic` arrived. Two pages talking into
    /// the same ears would interleave their samples into noise, so one session holds it until it
    /// has been quiet for [`LEASE`].
    speaking: std::sync::Mutex<Option<(String, std::time::Instant)>>,
}

impl Audio {
    /// Three empty channels and a free microphone.
    pub(crate) fn new() -> Self {
        Self {
            playing: broadcast::channel(BACKLOG).0,
            recorded: broadcast::channel(BACKLOG).0,
            heard: broadcast::channel(BACKLOG).0,
            speaking: std::sync::Mutex::new(None),
        }
    }

    /// How many processes are on the other end of the room right now.
    ///
    /// `GET /api/mic` is what `agentd listen` opens, and it is the only thing that turns uploaded
    /// samples into a wake word. A page that switches its ears on with nobody reading that channel
    /// would be talking to an open door, so the panel asks before it claims to be listening.
    pub(crate) fn listeners(&self) -> usize {
        self.recorded.receiver_count()
    }

    /// Whether this session may speak, and the renewal that comes with it.
    ///
    /// The lease is per session because a browser sends one POST per 100 ms: renewing the lease
    /// must not look like a second producer arriving.
    fn hold(&self, session: &str) -> bool {
        let mut held = self
            .speaking
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match held.as_ref() {
            Some((holder, at)) if holder != session && at.elapsed() < LEASE => false,
            _ => {
                *held = Some((session.to_owned(), std::time::Instant::now()));
                true
            }
        }
    }

    /// Say that audio is still arriving, and that the lease is renewed.
    fn renew(&self, session: &str) {
        let mut held = self
            .speaking
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *held = Some((session.to_owned(), std::time::Instant::now()));
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self::new()
    }
}

/// The microphone, or the answer a second producer gets. Separate from the handler so the refusal
/// can be checked without a robot attached.
fn take_microphone(audio: &Audio, session: &str) -> Result<(), Response> {
    if audio.hold(session) {
        Ok(())
    } else {
        Err(refuse(StatusCode::CONFLICT, BUSY))
    }
}

/// The ears' rate, or the sentence that says why not.
fn ears_rate(query: &str) -> Result<u32, String> {
    let rate: u32 = param(query, "rate")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if rate == EARS_RATE {
        Ok(rate)
    } else {
        Err(format!(
            "the ears run at {EARS_RATE} Hz, and this is {rate} Hz"
        ))
    }
}

/// One `name=value` from a query string. The page builds these; a missing or unparsable value
/// falls back to the endpoint's default rather than failing the request.
fn param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

/// A refusal the page can read: the same `error` field as the rest of the panel.
fn refuse(status: StatusCode, error: impl Into<String>) -> Response {
    (status, Json(json!({ "error": error.into() }))).into_response()
}

/// One SSE stream per viewer, fed by a broadcast channel.
///
/// A lagged viewer is skipped, not ended and not waited for: the channel has already dropped the
/// chunks it missed, and the alternatives are stalling every other viewer or closing a stream
/// because a tab was paused.
fn relay<T, F>(rx: broadcast::Receiver<T>, frame: F) -> Response
where
    T: Clone + Send + 'static,
    F: Fn(&T) -> String + Send + 'static,
{
    let stream = BroadcastStream::new(rx)
        .filter_map(|received| received.ok())
        .map(move |payload| {
            Ok::<_, std::convert::Infallible>(SseEvent::default().data(frame(&payload)))
        });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// `POST /api/play`: PCM16LE from the page, fanned out to every player.
///
/// The body is streamed rather than collected, so the first chunk is on its way to the speaker
/// before the last one has arrived. No viewer is not an error: the samples are dropped, which is
/// what playing to an empty room is.
pub(crate) async fn play(
    State(panel): State<Panel>,
    RawQuery(query): RawQuery,
    body: Body,
) -> Response {
    let query = query.unwrap_or_default();
    let rate: u32 = param(&query, "rate")
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_RATE);
    let channels: u8 = param(&query, "channels")
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_CHANNELS);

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
        let _ = panel.audio.playing.send(Chunk {
            rate,
            channels,
            pcm: chunk,
        });
    }

    Json(json!({
        "ok": true,
        "viewers": panel.audio.playing.receiver_count(),
        "bytes": bytes,
    }))
    .into_response()
}

/// `GET /api/play`: the same chunks, as they arrive.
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

/// `POST /api/mic`: the browser's microphone, as raw mono PCM16LE.
///
/// One producer at a time, held for the length of a lease rather than a body: the page posts
/// 100 ms of audio at a time, so a body ending says nothing about whether anybody is still
/// talking.
pub(crate) async fn mic(
    State(panel): State<Panel>,
    RawQuery(query): RawQuery,
    body: Body,
) -> Response {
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
        let _ = panel.audio.recorded.send(Chunk {
            rate: EARS_RATE,
            channels: 1,
            pcm: Bytes::from(pcm),
        });
    }

    Json(json!({ "ok": true, "bytes": bytes })).into_response()
}

/// `GET /api/mic`: what the page sent, one chunk at a time.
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

/// `POST /api/heard`: one event from the `listen` process, relayed to every viewer.
///
/// The body is relayed as the text it arrived as, so the page sees the same JSON the ears wrote.
/// A `kind` is the only thing required — it is what tells a viewer how to read the rest.
/// The microphone over a socket, which is what the page uses.
///
/// One request per 100 ms block competes with the panel's own streams for the browser's six
/// connections per host: two MJPEG streams, the relay, and the polling leave almost nothing, so a
/// block waits, the queue overflows, and the audio that arrives has holes in it — speech that is
/// recognisable as a voice and not as words. A socket takes one connection for the whole session
/// and never has to be re-requested.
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
        // A socket cannot answer 409, so the reason is the last thing said on it.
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
                let _ = panel.audio.recorded.send(Chunk {
                    rate: EARS_RATE,
                    channels: 1,
                    pcm: Bytes::from(pcm),
                });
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
        return refuse(
            StatusCode::BAD_REQUEST,
            "a heard event is one JSON object with a string `kind`",
        );
    }

    let _ = panel.audio.heard.send(Arc::from(text));
    Json(json!({
        "ok": true,
        "viewers": panel.audio.heard.receiver_count(),
    }))
    .into_response()
}

/// `GET /api/heard`: what the ears heard, as it is posted.
pub(crate) async fn heard_stream(State(panel): State<Panel>) -> Response {
    relay(panel.audio.heard.subscribe(), |text| text.to_string())
}

/// PCM16LE split into whole samples.
///
/// A sample is two bytes, so a chunk that ends mid-sample keeps its odd byte for the next one.
/// Whatever is still carried when the body ends is dropped: half a sample is not audio.
#[derive(Debug, Default)]
struct Samples {
    carry: Option<u8>,
}

impl Samples {
    /// The whole samples in this chunk, including a byte carried from the last one.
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
        // The carried 0x03 finishes with this chunk's 0x04, so no sample is shifted.
        assert_eq!(samples.even(&[0x04]), [0x03, 0x04]);
        assert!(samples.even(&[]).is_empty());

        // Three chunks of two, then one byte: the byte is dropped, the rest is five samples.
        let mut samples = Samples::default();
        let sent: usize = [&[1u8, 2][..], &[3, 4], &[5, 6], &[7]]
            .into_iter()
            .map(|chunk| samples.even(chunk).len())
            .sum();
        assert_eq!(sent, 6);
    }

    #[test]
    fn a_second_producer_is_refused_the_microphone() {
        let audio = Audio::new();
        take_microphone(&audio, "one").expect("the first producer gets the microphone");
        assert_eq!(
            take_microphone(&audio, "two").unwrap_err().status(),
            StatusCode::CONFLICT
        );
        assert_eq!(BUSY, "someone else is holding the microphone");

        // The same session renews; a second one is refused until the lease runs out.
        audio.renew("one");
        assert!(take_microphone(&audio, "one").is_ok());
        assert!(take_microphone(&audio, "two").is_err());
        *audio
            .speaking
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((
            "one".to_owned(),
            std::time::Instant::now() - LEASE - std::time::Duration::from_millis(1),
        ));
        assert!(take_microphone(&audio, "two").is_ok());
    }

    #[test]
    fn the_ears_refuse_any_other_rate() {
        assert_eq!(ears_rate("rate=16000"), Ok(16000));
        assert_eq!(
            ears_rate("rate=24000"),
            Err("the ears run at 16000 Hz, and this is 24000 Hz".to_owned())
        );
        assert_eq!(
            ears_rate(""),
            Err("the ears run at 16000 Hz, and this is 0 Hz".to_owned())
        );
        assert_eq!(
            ears_rate("rate=fast"),
            Err("the ears run at 16000 Hz, and this is 0 Hz".to_owned())
        );
    }

    #[test]
    fn a_query_names_its_parameters() {
        assert_eq!(param("rate=24000&channels=2", "rate"), Some("24000"));
        assert_eq!(param("rate=24000&channels=2", "channels"), Some("2"));
        assert_eq!(param("rate=24000", "channels"), None);
        assert_eq!(param("", "rate"), None);
    }

    /// One chunk in, one frame out. `to_bytes` only returns because dropping the sender ends the
    /// stream, which is the same thing a closed channel does to a viewer.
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
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "text/event-stream"
        );
        let _ = tx.send(Chunk {
            rate: 24000,
            channels: 1,
            pcm: Bytes::from_static(&[1, 2]),
        });
        drop(tx);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("the body");
        let text = String::from_utf8_lossy(&body);
        let frame = text.trim().strip_prefix("data: ").expect("a data frame");
        assert_eq!(
            serde_json::from_str::<Value>(frame).expect("json"),
            json!({ "kind": "audio", "rate": 24000, "channels": 1, "pcm": "AQI=" })
        );
    }

    /// A viewer that fell behind gets the newest chunks and misses the rest: the stream skips
    /// what the channel dropped instead of ending or waiting.
    #[tokio::test]
    async fn a_laggard_viewer_is_skipped_not_stalled() {
        let (tx, rx) = broadcast::channel::<Chunk>(1);
        for byte in 1..=3u8 {
            let _ = tx.send(Chunk {
                rate: EARS_RATE,
                channels: 1,
                pcm: Bytes::from(vec![byte, byte]),
            });
        }
        drop(tx);
        let response = relay(rx, |chunk: &Chunk| {
            json!({ "kind": "pcm", "pcm": BASE64.encode(&chunk.pcm) }).to_string()
        });
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("the body");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("AwM="), "the newest chunk is missing: {text}");
        assert!(
            !text.contains("AQE="),
            "a chunk the channel dropped came back: {text}"
        );
        assert_eq!(text.matches("data: ").count(), 1, "frames: {text}");
    }
}
