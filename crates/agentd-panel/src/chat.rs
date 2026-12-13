use axum::Json;
use axum::extract::State;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::UnboundedReceiverStream;

use crate::state::Panel;
use crate::stream_of;

#[derive(Debug, Deserialize)]
pub(crate) struct Chat {
    text: String,
}

pub(crate) async fn chat(State(panel): State<Panel>, Json(chat): Json<Chat>) -> Response {
    let brain = panel.shared.read().await.brain.clone();
    let Some(brain) = brain else {
        let note = json!({
            "kind": "failure",
            "text": "no model yet. Open the settings pane, fill in a base URL and a model name, \
                     and press Save — the duck works without one, but then only the buttons do.",
        });
        return stream_of(vec![note]);
    };

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let text = chat.text.trim().to_owned();
    tokio::spawn(async move {
        let mut brain = brain.lock().await;
        brain
            .ask_with(&text, |event| {
                let _ = tx.send(event.to_json());
            })
            .await;
        let _ = tx.send(json!({ "kind": "done" }));
    });

    let stream = UnboundedReceiverStream::new(rx)
        .map(|value| Ok::<_, std::convert::Infallible>(SseEvent::default().data(value.to_string())));
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

pub(crate) async fn chat_new(State(panel): State<Panel>) -> Json<Value> {
    let brain = panel.shared.read().await.brain.clone();
    let Some(brain) = brain else {
        return Json(json!({ "ok": false, "why": "no model yet" }));
    };
    brain.lock().await.reset();
    Json(json!({ "ok": true }))
}
