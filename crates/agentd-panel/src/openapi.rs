use axum::Json;
use axum::response::{Html, IntoResponse, Response};
use serde_json::{Value, json};
type Endpoint = (&'static str, &'static str, &'static str, &'static str, Option<(&'static str, &'static str)>);
#[rustfmt::skip]
const ENDPOINTS: &[Endpoint] = &[ ("get", "/", "text/html", "The panel page", None), ("get", "/api/status", "application/json", "Configured pieces, model, tools and daemon features", None), ("get", "/api/state", "application/json", "Observation, sentence and ready frame", None), ("get", "/api/skills", "application/json", "Built-in and named skills", None), ("get", "/api/sounds", "application/json", "Sound names", None), ("get", "/api/tof", "application/json", "Depth grid and forward cone", None), ("get", "/api/frame", "image/jpeg", "One head-camera picture", None), ("get", "/api/frame.mjpg", "multipart/x-mixed-replace", "Head-camera stream", None), ("get", "/api/view", "image/jpeg", "One outside-view picture", None), ("get", "/api/view.mjpg", "multipart/x-mixed-replace", "Outside-view stream", None), ("get", "/api/config", "application/json", "Settings with keys replaced by key_set", None), ("post", "/api/config", "application/json", "Save settings; absent fields stay", Some(("ConfigUpdate", "application/json"))), ("post", "/api/test", "application/json", "Probe the stored model", Some(("Probe", "application/json"))), ("post", "/api/chat", "text/event-stream", "One utterance and its events", Some(("Chat", "application/json"))), ("post", "/api/chat/new", "application/json", "Forget the conversation", None), ("post", "/api/voice", "text/event-stream", "Transcribe, answer and speak one recording", None), ("post", "/api/speak", "application/json, or audio/pcm when stream is set", "Speak without a model", Some(("Speak", "application/json"))), ("post", "/api/tool", "application/json", "Call one tool by name", Some(("ToolCall", "application/json"))), ("post", "/api/teleop", "application/json", "Drive by keyboard twist", Some(("Twist", "application/json"))), ("post", "/api/play", "application/json", "Send PCM16LE to the speaker", Some(("Pcm", "audio/pcm"))), ("get", "/api/play", "text/event-stream", "Speaker PCM frames", None), ("post", "/api/mic", "application/json", "Send mono PCM16LE at 16000 Hz", Some(("Pcm", "audio/pcm"))), ("get", "/api/mic", "text/event-stream", "Microphone PCM frames", None), ("post", "/api/heard", "application/json", "Relay a listen event", Some(("Heard", "application/json"))), ("get", "/api/heard", "text/event-stream", "Listen events", None), ];
fn components() -> Value {
    json!({ "ToolCall": { "type": "object", "required": ["name"], "properties": { "name": { "type": "string" }, "args": { "type": "object" } } }, "Twist": { "type": "object", "properties": { "vx": { "type": "number", "default": 0 }, "vy": { "type": "number", "default": 0 }, "vyaw": { "type": "number", "default": 0 } } }, "Speak": { "type": "object", "required": ["text"], "properties": { "text": { "type": "string" }, "stream": { "type": "boolean", "default": false } } }, "Pcm": { "type": "string", "format": "binary", "contentMediaType": "audio/pcm" }, "Heard": { "type": "object", "required": ["kind"], "properties": { "kind": { "type": "string" } } }, "Chat": { "type": "object", "required": ["text"], "properties": { "text": { "type": "string" } } }, "Probe": { "type": "object", "properties": { "base": { "type": "string" }, "model": { "type": "string" }, "key": { "type": "string" } } }, "ConfigUpdate": { "type": "object", "properties": { "llm": { "$ref": "#/components/schemas/ModelUpdate" }, "camera": { "$ref": "#/components/schemas/CameraUpdate" }, "view": { "$ref": "#/components/schemas/ViewUpdate" }, "asr": { "$ref": "#/components/schemas/SpeechUpdate" }, "tts": { "$ref": "#/components/schemas/SpeechUpdate" } } }, "ModelUpdate": { "type": "object", "properties": { "base": { "type": "string" }, "model": { "type": "string" }, "key": { "type": ["string", "null"] }, "reasoning": { "type": "string" }, "vision": { "type": "string" }, "max_steps": { "type": "integer" } } }, "CameraUpdate": { "type": "object", "properties": { "url": { "type": "string" }, "width": { "type": "integer" }, "degrade": { "type": "boolean" } } }, "ViewUpdate": { "type": "object", "properties": { "host": { "type": "string" }, "width": { "type": "integer" } } }, "SpeechUpdate": { "type": "object", "properties": { "base": { "type": "string" }, "model": { "type": "string" }, "key": { "type": ["string", "null"] }, "language": { "type": "string" }, "voice": { "type": "string" }, "format": { "type": "string" } } } })
}
pub fn document() -> Value {
    let mut paths = serde_json::Map::new();
    for &(method, path, answers, summary, request) in ENDPOINTS {
        let media = answers.split(',').next().unwrap_or("application/json").trim();
        let mut op = json!({ "summary": summary, "operationId": format!("{method}{}", path.trim_start_matches("/api/").replace(['/', '.'], "_")), "responses": { "200": { "description": if answers.starts_with("text/event-stream") { "a stream of data frames" } else { "the answer" }, "content": { media: { "schema": { "type": "string", "format": "binary" } } } }, "400": { "description": "bad request or arguments" }, "404": { "description": "missing tool, camera or view" }, "503": { "description": "piece not configured" }, "504": { "description": "handler timed out" } } });
        if let Some((schema, media)) = request {
            op["requestBody"] = json!({ "required": true, "content": { media: { "schema": { "$ref": format!("#/components/schemas/{schema}") } } } });
        }
        paths
            .entry(path.to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .unwrap()
            .insert(method.to_owned(), op);
    }
    let tools: Vec<Value> = agentd_mcp::catalog::openai_tools() .as_array().unwrap().iter() .map(|t| json!({ "name": t["function"]["name"], "description": t["function"]["description"], "input": t["function"]["parameters"] })) .collect();
    json!({ "openapi": "3.1.0", "info": { "title": "agentd", "version": env!("CARGO_PKG_VERSION"), "description": "Panel, camera and tools over HTTP; tools are also served on /mcp." }, "paths": Value::Object(paths), "components": { "schemas": components() }, "x-tools": tools })
}
pub(crate) async fn spec() -> Json<Value> {
    Json(document())
}
pub(crate) async fn docs() -> Response {
    Html(include_str!("../pages/docs.html")).into_response()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_operation_has_a_success_and_a_shape() {
        let doc = document();
        let paths = doc["paths"].as_object().expect("paths");
        assert!(paths.len() > 15, "{} operations", paths.len());
        for (path, ops) in paths {
            assert!(path.starts_with('/'), "{path}");
            for (method, op) in ops.as_object().expect("ops") {
                assert!(["get", "post", "put", "delete"].contains(&method.as_str()), "{path}: {method}");
                assert!(op["responses"]["200"].is_object(), "{method} {path}");
            }
        }
    }
    #[test]
    fn the_tool_names_come_from_the_catalog() {
        let doc = document();
        let named: Vec<&str> = doc["x-tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(named, agentd_mcp::catalog::names());
    }
    #[test]
    fn the_page_does_not_call_anything_undocumented() {
        let page = include_str!("../../../web/src/api.ts");
        let doc = document();
        let paths = doc["paths"].as_object().unwrap();
        let mut checked = 0;
        for (at, _) in page.match_indices("'/api/") {
            let rest = &page[at + 1..];
            let end = rest.find(['\'', '?', '`', ' ']).expect("quote");
            let called = &rest[..end];
            checked += 1;
            assert!(paths.contains_key(called), "page calls undocumented {called}");
        }
        assert!(checked >= 10, "only {checked} calls found");
    }
}
