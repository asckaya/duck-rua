use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio_stream::StreamExt;

pub mod audio;
mod chat;
mod controls;
pub mod depth;
mod frames;
mod openapi;
mod page;
mod routes;
mod settings;
mod state;
mod telemetry;
mod voice;

pub use routes::serve;
pub use state::{camera_from, view_from};

pub use agentd_mcp::think::render;

pub use controls::sounds;

pub(crate) fn stream_of(events: Vec<Value>) -> Response {
    let stream = tokio_stream::iter(events)
        .map(|value| Ok::<_, std::convert::Infallible>(SseEvent::default().data(value.to_string())));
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
            Event::Tool { name: "goto".into(), args: json!({"x": 1.0, "y": 0.0}) },
            Event::Result { name: "goto".into(), text: "reached".into(), failed: false, pictures: Vec::new() },
            Event::Reply("done".into()),
            Event::Failure("no model".into()),
        ];
        for event in events {
            let line = render(&event);
            assert!(!line.contains('\n'), "{line:?}");
        }
    }
}
