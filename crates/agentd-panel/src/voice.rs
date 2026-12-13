use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, header, header::CONTENT_TYPE};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::{ReceiverStream, UnboundedReceiverStream};

use agentd_core::voice::{AudioFormat, Clip};

use crate::state::Panel;
use crate::stream_of;

fn audio_json(clip: &Clip) -> Value {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    json!({
        "mime": clip.format.mime(),
        "b64": BASE64.encode(&clip.bytes),
        "bytes": clip.bytes.len(),
    })
}

pub(crate) async fn voice(State(panel): State<Panel>, headers: HeaderMap, body: Bytes) -> Response {
    let ears = panel.tools.voice();
    if !ears.asr.available() {
        return stream_of(vec![json!({
            "kind": "failure",
            "text": "no speech recognition configured. Set [asr] base and model in the settings \
                     pane — an SGLang, vLLM or faster-whisper server all speak this endpoint.",
        })]);
    }
    if body.is_empty() {
        return stream_of(vec![json!({
            "kind": "failure",
            "text": "the recording was empty — hold the button while you speak",
        })]);
    }

    let declared = headers.get(CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or("audio/webm");
    let clip = Clip {
        format: AudioFormat::from_mime(declared).unwrap_or(AudioFormat::Webm),
        sample_rate_hz: 0,
        channels: 0,
        bytes: body.to_vec(),
    };
    let brain = panel.shared.read().await.brain.clone();

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let transcript = match ears.asr.transcribe(clip).await {
            Ok(transcript) => transcript,
            Err(error) => {
                let _ = tx.send(json!({ "kind": "failure", "text": error.to_string() }));
                return;
            }
        };
        let heard = transcript.text.trim().to_owned();
        let _ = tx.send(json!({
            "kind": "heard",
            "text": heard,
            "language": transcript.language,
        }));
        if heard.is_empty() {
            let _ = tx.send(json!({
                "kind": "failure",
                "text": "I heard nothing in that. Closer to the microphone, a little slower.",
            }));
            return;
        }

        let said = match brain {
            None => {
                let _ = tx.send(json!({
                    "kind": "failure",
                    "text": "I heard you, but there is no model configured to think about it. \
                             The buttons still work.",
                }));
                return;
            }
            Some(brain) => {
                let mut brain = brain.lock().await;
                let mut reply = String::new();
                brain
                    .ask_with(&heard, |event| {
                        if let agentd_mcp::think::Event::Reply(text) = &event {
                            reply = text.clone();
                        }
                        let _ = tx.send(event.to_json());
                    })
                    .await;
                reply
            }
        };

        if said.trim().is_empty() {
            return;
        }
        match ears.speaker.clone() {
            Some(speaker) => {
                let tts = ears.tts.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    match speaker.say(tts.as_ref(), said).await {
                        Ok(spoken) => {
                            let _ = tx.send(json!({
                                "kind": "spoke",
                                "bytes": spoken.bytes,
                                "ms": spoken.took.as_millis() as u64,
                            }));
                        }
                        Err(error) => {
                            let _ = tx.send(json!({
                                "kind": "notice",
                                "text": format!("说出来了，但没出声：{error}"),
                            }));
                        }
                    }
                });
            }
            None => {
                let _ = tx.send(json!({ "kind": "speak", "text": said }));
            }
        }
        let _ = tx.send(json!({ "kind": "done" }));
    });

    let stream = UnboundedReceiverStream::new(rx)
        .map(|value| Ok::<_, std::convert::Infallible>(SseEvent::default().data(value.to_string())));
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct Speak {
    text: String,
    #[serde(default)]
    stream: bool,
}

pub(crate) async fn speak(State(panel): State<Panel>, Json(speak): Json<Speak>) -> Response {
    let mouth = panel.tools.voice();
    if !mouth.tts.available() {
        return Json(json!({
            "ok": false,
            "error": "no speech synthesis configured. Set [tts] base, model and voice in the \
                      settings pane.",
        }))
        .into_response();
    }
    if let Some(speaker) = mouth.speaker.clone() {
        return match speaker.say(mouth.tts.as_ref(), speak.text).await {
            Ok(spoken) => Json(json!({
                "ok": true,
                "spoken": true,
                "bytes": spoken.bytes,
                "ms": spoken.took.as_millis() as u64,
            }))
            .into_response(),
            Err(error) => Json(json!({ "ok": false, "error": error.to_string() })).into_response(),
        };
    }
    if speak.stream {
        return match mouth.tts.speak_stream(speak.text).await {
            Ok(stream) => {
                let rate = stream.meta.sample_rate_hz;
                let channels = stream.meta.channels;
                let body = ReceiverStream::new(stream.chunks)
                    .map(move |chunk| chunk.map_err(|error| std::io::Error::other(error.to_string())));
                let mut response = Response::new(Body::from_stream(body));
                {
                    let headers = response.headers_mut();
                    headers.insert(CONTENT_TYPE, header::HeaderValue::from_static("audio/pcm"));
                    headers.insert(
                        "x-sample-rate",
                        header::HeaderValue::from_str(&rate.to_string())
                            .unwrap_or(header::HeaderValue::from_static("24000")),
                    );
                    headers.insert(
                        "x-channels",
                        header::HeaderValue::from_str(&channels.to_string())
                            .unwrap_or(header::HeaderValue::from_static("1")),
                    );
                    headers.insert("cache-control", header::HeaderValue::from_static("no-store"));
                }
                response
            }
            Err(error) => Json(json!({ "ok": false, "error": error.to_string() })).into_response(),
        };
    }
    match mouth.tts.speak(speak.text).await {
        Ok(clip) => Json(json!({ "ok": true, "audio": audio_json(&clip) })).into_response(),
        Err(error) => Json(json!({ "ok": false, "error": error.to_string() })).into_response(),
    }
}
