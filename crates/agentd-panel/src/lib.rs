//! The panel: a page, a picture, and a box to type into.
//!
//! This is the same 22 tools again, reached by a person instead of a model. That is the whole
//! design — the page is not a simulator with controls bolted on, it is a client of the robot,
//! and it works unchanged against the fake daemon, against MuJoCo, and against the duck on the
//! floor. Point `--socket` somewhere else and the same page drives something else.
//!
//! Deliberate choices:
//!
//! - **The picture is proxied, not embedded.** mediad listens on loopback with no access
//!   control. Putting its URL in the page would either fail (the browser is not on the robot)
//!   or require exposing the camera to the network. One hop through this server solves both.
//! - **Stop does not go through the model.** It calls the tool directly, because the moment a
//!   person reaches for the stop button is the moment the model is not to be trusted with a
//!   turn of the conversation.
//! - **The key never leaves the robot.** The page learns whether a key is stored, never what it
//!   is; an empty field means "keep the one you have".
//! - **Nothing is hosted.** The page is a string in this binary, so there is no asset directory
//!   to lose on an A/B update and no MIME type to guess.

use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio_stream::StreamExt;

pub mod audio;
mod chat;
pub mod depth;
mod frames;
mod openapi;
mod page;
mod routes;
mod settings;
mod state;
mod voice;

pub use routes::serve;
pub use state::{camera_from, view_from};

/// The CLI's terminal spelling of these events lives with the events themselves; one copy, so a
/// log line and a page cannot drift into saying different things about the same call.
pub use agentd_mcp::think::render;

pub use settings::sounds;

pub(crate) fn stream_of(events: Vec<Value>) -> Response {
    let stream = tokio_stream::iter(events).map(|value| {
        Ok::<_, std::convert::Infallible>(SseEvent::default().data(value.to_string()))
    });
    Sse::new(stream).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentd_mcp::think::Event;
    use serde_json::json;

    #[test]
    fn a_render_of_each_event_is_one_line() {
        let events = [
            Event::Tool {
                name: "goto".into(),
                args: json!({"x": 1.0, "y": 0.0}),
            },
            Event::Result {
                name: "goto".into(),
                text: "reached".into(),
                failed: false,
                pictures: Vec::new(),
            },
            Event::Reply("done".into()),
            Event::Failure("no model".into()),
        ];
        for event in events {
            let line = render(&event);
            assert!(!line.contains('\n'), "{line:?}");
        }
    }
}
