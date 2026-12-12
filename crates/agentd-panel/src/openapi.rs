//! One description of the HTTP surface, as a document instead of prose.
//!
//! The panel's API has exactly one client — the page compiled into this binary — so this is not a
//! contract for strangers to build against. It earns its place for two other reasons: a model that
//! has been handed a URL can look up what to send, and a change that renames a body is a change
//! this document has to follow or the test below fails.
//!
//! Written as a table because the handlers' extractors are `Json<Value>` in most cases: deriving a
//! schema from them would describe `object` and nothing more, which is less than an honest table
//! says. The tool surface — the part a model actually drives — is documented from
//! `agentd_mcp::catalog`, so it cannot drift from what the model is told.

use axum::Json;
use axum::response::{Html, IntoResponse, Response};
use serde_json::{Value, json};

/// One endpoint, as much as the document needs to say about it.
struct Endpoint {
    method: &'static str,
    path: &'static str,
    /// The media type of a successful answer.
    answers: &'static str,
    summary: &'static str,
    /// A body this endpoint accepts, as the name of a schema in `components`.
    request: Option<(&'static str, &'static str)>,
}

const ENDPOINTS: &[Endpoint] = &[
    Endpoint {
        method: "get",
        path: "/",
        answers: "text/html",
        summary: "The panel itself: one file, with the page's script and style inlined",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/status",
        answers: "application/json",
        summary: "Which pieces are configured, the model in use, and the tool names",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/state",
        answers: "application/json",
        summary: "The observation, the observation as a sentence, and a frame if one is ready",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/skills",
        answers: "application/json",
        summary: "What the daemon says the duck can do, built in or named",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/sounds",
        answers: "application/json",
        summary: "The sound names worth a button",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/tof",
        answers: "application/json",
        summary: "The head's 8x8 depth grid, and what the forward cone makes of it",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/frame",
        answers: "image/jpeg",
        summary: "One picture from the head camera",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/frame.mjpg",
        answers: "multipart/x-mixed-replace",
        summary: "The head camera as a stream; one producer however many pages watch",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/view",
        answers: "image/jpeg",
        summary: "One picture from the outside view, if this deployment has one",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/view.mjpg",
        answers: "multipart/x-mixed-replace",
        summary: "The outside view as a stream",
        request: None,
    },
    Endpoint {
        method: "get",
        path: "/api/config",
        answers: "application/json",
        summary: "The settings, with the key replaced by whether one is stored",
        request: None,
    },
    Endpoint {
        method: "post",
        path: "/api/config",
        answers: "application/json",
        summary: "Save settings; absent fields are left alone, `key: \"\"` clears one",
        request: Some(("ConfigUpdate", "application/json")),
    },
    Endpoint {
        method: "post",
        path: "/api/test",
        answers: "application/json",
        summary: "One round trip to the model with the settings as they are stored",
        request: Some(("Probe", "application/json")),
    },
    Endpoint {
        method: "post",
        path: "/api/chat",
        answers: "text/event-stream",
        summary: "One utterance, with the model's tool calls and reply as they happen",
        request: Some(("Chat", "application/json")),
    },
    Endpoint {
        method: "post",
        path: "/api/chat/new",
        answers: "application/json",
        summary: "Forget the conversation so far",
        request: None,
    },
    Endpoint {
        method: "post",
        path: "/api/voice",
        answers: "text/event-stream",
        summary: "One recorded utterance: transcribe, answer, and say it if there is a mouth",
        request: None,
    },
    Endpoint {
        method: "post",
        path: "/api/speak",
        answers: "application/json, or audio/pcm when `stream` is set",
        summary: "Say something without involving a model",
        request: Some(("Speak", "application/json")),
    },
    Endpoint {
        method: "post",
        path: "/api/tool",
        answers: "application/json",
        summary: "Call one tool by name, with arguments as JSON — every button on the page uses this",
        request: Some(("ToolCall", "application/json")),
    },
    Endpoint {
        method: "post",
        path: "/api/teleop",
        answers: "application/json",
        summary: "A keyboard driving the duck; a zero twist only stops the motion it started",
        request: Some(("Twist", "application/json")),
    },
    Endpoint {
        method: "post",
        path: "/api/play",
        answers: "application/json",
        summary: "PCM16LE for the speaker; `rate` and `channels` are the format, and every open \
                  player gets the bytes as they arrive",
        request: Some(("Pcm", "audio/pcm")),
    },
    Endpoint {
        method: "get",
        path: "/api/play",
        answers: "text/event-stream",
        summary: "The audio to play, one `{\"kind\":\"audio\"}` frame per chunk, base64 PCM16LE",
        request: None,
    },
    Endpoint {
        method: "post",
        path: "/api/mic",
        answers: "application/json",
        summary: "Mono PCM16LE at 16000 Hz from the page; one producer at a time, 409 for the second",
        request: Some(("Pcm", "audio/pcm")),
    },
    Endpoint {
        method: "get",
        path: "/api/mic",
        answers: "text/event-stream",
        summary: "What the page sent the microphone, one `{\"kind\":\"pcm\"}` frame per chunk",
        request: None,
    },
    Endpoint {
        method: "post",
        path: "/api/heard",
        answers: "application/json",
        summary: "One event from the `listen` process, relayed verbatim to every `heard` viewer",
        request: Some(("Heard", "application/json")),
    },
    Endpoint {
        method: "get",
        path: "/api/heard",
        answers: "text/event-stream",
        summary: "What the ears heard, as the JSON the `listen` process posted",
        request: None,
    },
];

/// The schemas the table names, written out rather than derived: these are the bodies people
/// type, and the fields with defaults are the ones a person leaves out.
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
                "stream": {
                    "type": "boolean",
                    "default": false,
                    "description": "raw PCM as it is synthesised, instead of one container at the end"
                }
            }
        },
        "Pcm": {
            "type": "string",
            "format": "binary",
            "contentMediaType": "audio/pcm",
            "description": "raw PCM16LE: signed 16-bit little-endian samples, interleaved by \
                            channel, no header and no container"
        },
        "Heard": {
            "type": "object",
            "required": ["kind"],
            "description": "one event from the `listen` process, relayed as posted; every field \
                            but `kind` belongs to the kind",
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

/// The document. `tools` is the same catalog the model is handed, so the two cannot disagree.
pub fn document() -> Value {
    let mut paths = serde_json::Map::new();
    for endpoint in ENDPOINTS {
        let mut operation = json!({
            "summary": endpoint.summary,
            "operationId": format!(
                "{:}{}",
                &endpoint.method,
                endpoint
                    .path
                    .trim_start_matches("/api/")
                    .replace(['/', '.'], "_")
            ),
            "responses": {
                "200": {
                    "description": if endpoint.answers.starts_with("text/event-stream") {
                        "a stream of `data:` frames, each one JSON".to_owned()
                    } else {
                        "the answer".to_owned()
                    },
                    "content": {
                        endpoint.answers.split(',').next().unwrap_or("application/json").trim().to_owned():
                            { "schema": { "type": "string", "format": "binary" } }
                    }
                },
                "400": { "description": "the body did not parse, or the tool refused the arguments" },
                "404": { "description": "this deployment has no camera, no view, or no such tool" },
                "503": { "description": "the piece that would answer is not configured" },
                "504": { "description": "the handler ran past its ceiling" }
            }
        });
        if let Some((schema, media)) = endpoint.request {
            operation["requestBody"] = json!({
                "required": true,
                "content": {
                    media: { "schema": { "$ref": format!("#/components/schemas/{schema}") } }
                }
            });
        }
        paths
            .entry(endpoint.path.to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("a path is an object")
            .insert(endpoint.method.to_owned(), operation);
    }

    let tools: Vec<Value> = agentd_mcp::catalog::openai_tools()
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
            "description": "The duck's panel, its camera, and the tools a model drives it with. \
                            The tool surface is also on `/mcp` as JSON-RPC; this document is the \
                            same verbs over plain HTTP.",
        },
        "paths": Value::Object(paths),
        "components": { "schemas": components() },
        "x-tools": tools,
    })
}

/// The document, as JSON.
pub(crate) async fn spec() -> Json<Value> {
    Json(document())
}

/// A page for reading the document without a build step or a CDN: fetch it, list the operations,
/// and show one at a time.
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
                assert!(
                    ["get", "post", "put", "delete"].contains(&method.as_str()),
                    "{path} has method {method}"
                );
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

    /// The page is the only client, so a path it calls that this document does not describe is a
    /// bug in the document. Reading the TypeScript is enough: every call is a string literal that
    /// starts with `/api/`.
    #[test]
    fn the_page_does_not_call_anything_undocumented() {
        let page = include_str!("../../../web/src/api.ts");
        let document = document();
        let paths = document["paths"].as_object().expect("paths");
        let mut checked = 0;
        for (at, _) in page.match_indices("'/api/") {
            let rest = &page[at + 1..];
            let end = rest
                .find(['\'', '?', '`', ' '])
                .expect("a quote closes the literal");
            let called = &rest[..end];
            checked += 1;
            assert!(
                paths.contains_key(called),
                "the page calls {called}, which the document does not describe"
            );
        }
        assert!(
            checked >= 10,
            "only {checked} calls found — the scan is wrong"
        );
    }
}
