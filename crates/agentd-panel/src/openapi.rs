use axum::Json;
use axum::response::{Html, IntoResponse, Response};
use serde_json::{Value, json};

/// `(method, path, answers, summary, request body)`. The table is the document's only source.
type Endpoint = (&'static str, &'static str, &'static str, &'static str, Option<(&'static str, &'static str)>);

const ENDPOINTS: &[Endpoint] = &[
    ("get", "/", "text/html", "The panel itself: one file, with the page's script and style inlined", None),
    (
        "get",
        "/api/status",
        "application/json",
        "Which pieces are configured, the model in use, the tool names, and what the daemon on the other \
         end speaks",
        None,
    ),
    (
        "get",
        "/api/state",
        "application/json",
        "The observation, the observation as a sentence, and a frame if one is ready",
        None,
    ),
    ("get", "/api/skills", "application/json", "What the daemon says the duck can do, built in or named", None),
    ("get", "/api/sounds", "application/json", "The sound names worth a button", None),
    ("get", "/api/tof", "application/json", "The head's 8x8 depth grid, and what the forward cone makes of it", None),
    ("get", "/api/frame", "image/jpeg", "One picture from the head camera", None),
    (
        "get",
        "/api/frame.mjpg",
        "multipart/x-mixed-replace",
        "The head camera as a stream; one producer however many pages watch",
        None,
    ),
    ("get", "/api/view", "image/jpeg", "One picture from the outside view, if this deployment has one", None),
    ("get", "/api/view.mjpg", "multipart/x-mixed-replace", "The outside view as a stream", None),
    ("get", "/api/config", "application/json", "The settings, with the key replaced by whether one is stored", None),
    (
        "post",
        "/api/config",
        "application/json",
        "Save settings; absent fields are left alone, `key: \"\"` clears one",
        Some(("ConfigUpdate", "application/json")),
    ),
    (
        "post",
        "/api/test",
        "application/json",
        "One round trip to the model with the settings as they are stored",
        Some(("Probe", "application/json")),
    ),
    (
        "post",
        "/api/chat",
        "text/event-stream",
        "One utterance, with the model's tool calls and reply as they happen",
        Some(("Chat", "application/json")),
    ),
    ("post", "/api/chat/new", "application/json", "Forget the conversation so far", None),
    (
        "post",
        "/api/voice",
        "text/event-stream",
        "One recorded utterance: transcribe, answer, and say it if there is a mouth",
        None,
    ),
    (
        "post",
        "/api/speak",
        "application/json, or audio/pcm when `stream` is set",
        "Say something without involving a model",
        Some(("Speak", "application/json")),
    ),
    (
        "post",
        "/api/tool",
        "application/json",
        "Call one tool by name, with arguments as JSON — every button on the page uses this",
        Some(("ToolCall", "application/json")),
    ),
    (
        "post",
        "/api/teleop",
        "application/json",
        "A keyboard driving the duck; a zero twist only stops the motion it started",
        Some(("Twist", "application/json")),
    ),
    (
        "post",
        "/api/play",
        "application/json",
        "PCM16LE for the speaker; `rate` and `channels` are the format, and every open player gets the bytes as they arrive",
        Some(("Pcm", "audio/pcm")),
    ),
    (
        "get",
        "/api/play",
        "text/event-stream",
        "The audio to play, one `{\"kind\":\"audio\"}` frame per chunk, base64 PCM16LE",
        None,
    ),
    (
        "post",
        "/api/mic",
        "application/json",
        "Mono PCM16LE at 16000 Hz from the page; one producer at a time, 409 for the second",
        Some(("Pcm", "audio/pcm")),
    ),
    (
        "get",
        "/api/mic",
        "text/event-stream",
        "What the page sent the microphone, one `{\"kind\":\"pcm\"}` frame per chunk",
        None,
    ),
    (
        "post",
        "/api/heard",
        "application/json",
        "One event from the `listen` process, relayed verbatim to every `heard` viewer",
        Some(("Heard", "application/json")),
    ),
    ("get", "/api/heard", "text/event-stream", "What the ears heard, as the JSON the `listen` process posted", None),
];

fn components() -> Value {
    json!({
        "ToolCall": {
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "description": "one of the names in GET /api/status" },
                "args": { "type": "object", "description": "that tool's arguments, as its schema says" }
            }
        },
        "Twist": {
            "type": "object",
            "properties": {
                "vx": { "type": "number", "description": "m/s forward, positive is forward", "default": 0 },
                "vy": { "type": "number", "description": "m/s left; refused on a walking duck", "default": 0 },
                "vyaw": { "type": "number", "description": "rad/s, positive turns left", "default": 0 }
            }
        },
        "Speak": {
            "type": "object",
            "required": ["text"],
            "properties": {
                "text": { "type": "string" },
                "stream": { "type": "boolean", "default": false, "description": "raw PCM as it is synthesised, instead of one container at the end" }
            }
        },
        "Pcm": {
            "type": "string",
            "format": "binary",
            "contentMediaType": "audio/pcm",
            "description": "raw PCM16LE: signed 16-bit little-endian samples, interleaved by channel, no header and no container"
        },
        "Heard": {
            "type": "object",
            "required": ["kind"],
            "description": "one event from the `listen` process, relayed as posted; every field but `kind` belongs to the kind",
            "properties": { "kind": { "type": "string" } }
        },
        "Chat": {
            "type": "object",
            "required": ["text"],
            "properties": { "text": { "type": "string" } }
        },
        "Probe": {
            "type": "object",
            "properties": {
                "base": { "type": "string", "description": "tried instead of the stored endpoint" },
                "model": { "type": "string" },
                "key": { "type": "string", "description": "tried instead of the stored key" }
            }
        },
        "ConfigUpdate": {
            "type": "object",
            "description": "each table is optional; a table that is present is merged field by field",
            "properties": {
                "llm": { "$ref": "#/components/schemas/ModelUpdate" },
                "camera": { "$ref": "#/components/schemas/CameraUpdate" },
                "view": { "$ref": "#/components/schemas/ViewUpdate" },
                "asr": { "$ref": "#/components/schemas/SpeechUpdate" },
                "tts": { "$ref": "#/components/schemas/SpeechUpdate" }
            }
        },
        "ModelUpdate": {
            "type": "object",
            "properties": {
                "base": { "type": "string" },
                "model": { "type": "string" },
                "key": { "type": ["string", "null"], "description": "absent keeps the stored key" }
            }
        },
        "CameraUpdate": {
            "type": "object",
            "properties": {
                "url": { "type": "string", "description": "empty or `off` for no camera" },
                "width": { "type": "integer" }
            }
        },
        "ViewUpdate": {
            "type": "object",
            "properties": {
                "host": { "type": "string", "description": "host:port of the outside view, empty for none" },
                "width": { "type": "integer" }
            }
        },
        "SpeechUpdate": {
            "type": "object",
            "properties": {
                "base": { "type": "string" },
                "model": { "type": "string" },
                "key": { "type": ["string", "null"] },
                "language": { "type": "string" },
                "voice": { "type": "string" },
                "format": { "type": "string" }
            }
        }
    })
}

pub fn document() -> Value {
    let mut paths = serde_json::Map::new();
    for &(method, path, answers, summary, request) in ENDPOINTS {
        let media = answers.split(',').next().unwrap_or("application/json").trim();
        let mut operation = json!({
            "summary": summary,
            "operationId": format!("{method}{}", path.trim_start_matches("/api/").replace(['/', '.'], "_")),
            "responses": {
                "200": {
                    "description": if answers.starts_with("text/event-stream") {
                        "a stream of `data:` frames, each one JSON"
                    } else {
                        "the answer"
                    },
                    "content": { media: { "schema": { "type": "string", "format": "binary" } } }
                },
                "400": { "description": "the body did not parse, or the tool refused the arguments" },
                "404": { "description": "this deployment has no camera, no view, or no such tool" },
                "503": { "description": "the piece that would answer is not configured" },
                "504": { "description": "the handler ran past its ceiling" }
            }
        });
        if let Some((schema, media)) = request {
            operation["requestBody"] = json!({
                "required": true,
                "content": { media: { "schema": { "$ref": format!("#/components/schemas/{schema}") } } }
            });
        }
        paths
            .entry(path.to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("a path is an object")
            .insert(method.to_owned(), operation);
    }

    let tools: Vec<Value> = agentd_mcp::catalog::openai_tools(agentd_core::duck::Speaks::default())
        .as_array()
        .expect("the catalog is an array")
        .iter()
        .map(|tool| {
            json!({
                "name": tool["function"]["name"],
                "description": tool["function"]["description"],
                "input": tool["function"]["parameters"],
            })
        })
        .collect();

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "agentd",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "The duck's panel, its camera, and the tools a model drives it with. The tool surface is also on `/mcp` as JSON-RPC; this document is the same verbs over plain HTTP.",
        },
        "paths": Value::Object(paths),
        "components": { "schemas": components() },
        "x-tools": tools,
    })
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
        let document = document();
        let paths = document["paths"].as_object().expect("paths");
        assert!(paths.len() > 15, "{} operations", paths.len());
        for (path, operations) in paths {
            assert!(path.starts_with('/'), "{path} is not a path");
            for (method, operation) in operations.as_object().expect("operations") {
                assert!(["get", "post", "put", "delete"].contains(&method.as_str()), "{path} has method {method}");
                assert!(
                    operation["responses"]["200"].is_object(),
                    "{method} {path} does not say what success looks like"
                );
            }
        }
    }

    #[test]
    fn the_tool_names_come_from_the_catalog() {
        let document = document();
        let named: Vec<&str> = document["x-tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("a name"))
            .collect();
        assert_eq!(named, agentd_mcp::catalog::names());
    }

    #[test]
    fn the_page_does_not_call_anything_undocumented() {
        let page = include_str!("../../../web/src/api.ts");
        let document = document();
        let paths = document["paths"].as_object().expect("paths");
        let mut checked = 0;
        for (at, _) in page.match_indices("'/api/") {
            let rest = &page[at + 1..];
            let end = rest.find(['\'', '?', '`', ' ']).expect("a quote closes the literal");
            let called = &rest[..end];
            checked += 1;
            assert!(paths.contains_key(called), "the page calls {called}, which the document does not describe");
        }
        assert!(checked >= 10, "only {checked} calls found — the scan is wrong");
    }
}
