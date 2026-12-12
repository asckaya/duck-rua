//! `/api/chat` and `/api/chat/new`: a typed turn, streamed, and a fresh transcript.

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

/// Answer one utterance, streaming what the model does as it does it.
///
/// The stream is the point: a turn that reaches for `goto` takes as long as the walk, and a
/// page that shows nothing for eight seconds looks broken.
pub(crate) async fn chat(State(panel): State<Panel>, Json(chat): Json<Chat>) -> Response {
    // The brain is cloned out from under the short read lock, then held for the turn. A settings
    // change swaps the `Arc`; a turn already in flight finishes on the model it started with,
    // which is the only model its transcript makes sense against.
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
        // Typed chat is read, not heard. A duck that narrates every instruction it is given is a
        // duck nobody can work next to; speech comes from a voice turn (somebody talked to it) or
        // from the model choosing the `speak` tool on purpose.
        brain
            .ask_with(&text, |event| {
                // A closed page is not an error worth reporting: the duck finishes the action
                // it started either way, because every action has its own end.
                let _ = tx.send(event.to_json());
            })
            .await;
        let _ = tx.send(json!({ "kind": "done" }));
    });

    let stream = UnboundedReceiverStream::new(rx).map(|value| {
        Ok::<_, std::convert::Infallible>(SseEvent::default().data(value.to_string()))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// Start over: the words on the page and the transcript the model keeps.
///
/// Clearing the page alone was a lie — the next question arrived with the whole previous
/// conversation still attached, which is exactly what someone pressing this button does not
/// want. The briefing survives; nothing else does.
pub(crate) async fn chat_new(State(panel): State<Panel>) -> Json<Value> {
    let brain = panel.shared.read().await.brain.clone();
    let Some(brain) = brain else {
        return Json(json!({ "ok": false, "why": "no model yet" }));
    };
    brain.lock().await.reset();
    Json(json!({ "ok": true }))
}
