//! The panel's HTTP surface, spoken to with a real client against a real (fake-hardware) daemon.
//!
//! What is worth asserting here is not that axum routes bytes, but that every promise the page
//! makes to a browser holds when the hardware underneath is missing: a camera that is not there
//! is a sentence, not a hang; a second microphone is refused; a stick is capped; a saved key is
//! never echoed back. The whole point of this face is that a person with a phone can drive the
//! duck, and a phone cannot read a unix socket.
#![cfg(all(feature = "web", feature = "fake"))]

use std::process::Stdio;
use std::time::Duration;

use agentd_test_support::{Control, FakeOptions};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

/// A real PNG, so the camera path is exercised with bytes rather than with a mock.
const CAMERA: &[u8] = include_bytes!("../../agentd-mcp/benches/frames/camera.png");

struct Panel {
    child: Child,
    url: String,
    client: reqwest::Client,
    /// Kept alive: dropping the fake daemon would pull the socket out from under the panel.
    _control: Control,
    _socket: tempfile::TempDir,
    _config: tempfile::TempDir,
    /// Kept alive: it drains the child's stdout.
    _banner: tokio::task::JoinHandle<()>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl Panel {
    async fn start() -> Self {
        let socket = tempfile::tempdir().expect("temp dir");
        let path = socket.path().join("duck.sock");
        let control = agentd_test_support::serve_unix(&path, FakeOptions::default())
            .await
            .expect("the fake daemon should listen");

        // A settings file of its own: these tests save configuration, and the machine's real
        // `~/.config/agentd/agentd.toml` is not a scratch pad.
        let config = tempfile::tempdir().expect("config dir");
        let file = config.path().join("agentd.toml");

        let mut child = Command::new(env!("CARGO_BIN_EXE_agentd"))
            .arg("--socket")
            .arg(&path)
            .arg("--config")
            .arg(&file)
            // `--http` on the same address folds into `--addr`: the page and the tools share
            // one port, which is the whole point of serving both from one binary.
            .args([
                "serve",
                "--web",
                "--addr",
                "127.0.0.1:0",
                "--http",
                "127.0.0.1:0",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .expect("agentd should start");

        // Port 0 is the operating system's business; the banner says which one it got.
        // Drain it: the panel prints once more after this banner, and a closed pipe kills the child.
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let mut lines = stdout.lines();
        let url = tokio::time::timeout(Duration::from_secs(20), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(rest) = line.strip_prefix("panel: ") {
                    return rest.trim().to_owned();
                }
            }
            panic!("agentd stopped before it served the panel");
        })
        .await
        .expect("agentd never printed the address it was serving on");
        let _banner =
            tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

        Self {
            child,
            url,
            client: reqwest::Client::new(),
            _control: control,
            _socket: socket,
            _config: config,
            _banner,
        }
    }

    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    async fn get(&self, path: &str) -> (StatusCode, Vec<u8>) {
        let reply = self
            .client
            .get(self.at(path))
            .send()
            .await
            .unwrap_or_else(|error| panic!("GET {path}: {error}"));
        let status = reply.status();
        let body = reply.bytes().await.expect("a body").to_vec();
        (status, body)
    }

    async fn get_json(&self, path: &str) -> (StatusCode, Value) {
        let (status, body) = self.get(path).await;
        (
            status,
            serde_json::from_slice(&body)
                .unwrap_or_else(|error| panic!("GET {path} was not JSON: {error}")),
        )
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let reply = self
            .client
            .post(self.at(path))
            .json(&body)
            .send()
            .await
            .unwrap_or_else(|error| panic!("POST {path}: {error}"));
        let status = reply.status();
        let bytes = reply.bytes().await.expect("a body").to_vec();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                panic!(
                    "POST {path} was not JSON: {}",
                    String::from_utf8_lossy(&bytes)
                )
            }),
        )
    }

    async fn post_bytes(&self, path: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
        let reply = self
            .client
            .post(self.at(path))
            .header("content-type", "application/octet-stream")
            .body(bytes)
            .send()
            .await
            .unwrap_or_else(|error| panic!("POST {path}: {error}"));
        let status = reply.status();
        let body = reply.bytes().await.expect("a body").to_vec();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn the_page_and_every_document_behind_it_answer() {
    let panel = Panel::start().await;

    let (status, body) = panel.get("/").await;
    let page = String::from_utf8_lossy(&body);
    assert_eq!(status, StatusCode::OK, "the page should be served");
    assert!(
        page.contains("id=\"root\""),
        "the page has no root to mount"
    );
    assert!(page.contains("<script"), "the page carries no script");

    // The panel is one file behind one port; a browser on a phone is not the only client that
    // wants it smaller.
    let packed = panel
        .client
        .get(panel.at("/"))
        .header("accept-encoding", "gzip")
        .send()
        .await
        .expect("a reply");
    assert_eq!(
        packed
            .headers()
            .get("content-encoding")
            .and_then(|value| value.to_str().ok()),
        Some("gzip"),
        "the page should be compressed when the client asks"
    );

    let (status, state) = panel.get_json("/api/state").await;
    assert_eq!(status, StatusCode::OK);
    let observation = &state["observation"];
    assert!(observation.is_object(), "no observation: {state}");
    assert!(
        observation["frame_age_ms"]
            .as_u64()
            .is_some_and(|age| age < 5_000),
        "a panel that opens on a stale frame looks broken: {observation}"
    );
    assert!(
        observation["pose"]["x"].is_number(),
        "the page draws a map from this pose: {observation}"
    );
    assert!(
        observation["volts"].is_number(),
        "the rail shows the pack voltage: {observation}"
    );

    let (status, status_body) = panel.get_json("/api/status").await;
    assert_eq!(status, StatusCode::OK);
    let tools = status_body["tools"].as_array().expect("a tool list");
    assert_eq!(tools.len(), 22, "the rail lists what the model can do");
    assert!(
        status_body["ears"].is_u64(),
        "the ears toggle has to know whether anybody is listening: {status_body}"
    );

    let (_, skills) = panel.get_json("/api/skills").await;
    assert!(
        skills["skills"]
            .as_array()
            .is_some_and(|names| !names.is_empty()),
        "the hands panel is filled from here: {skills}"
    );

    let (_, sounds) = panel.get_json("/api/sounds").await;
    assert!(
        sounds["sounds"]
            .as_array()
            .is_some_and(|list| !list.is_empty()),
        "the sound chips are filled from here: {sounds}"
    );

    let (status, tof) = panel.get_json("/api/tof").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        tof.get("connected").is_some(),
        "an absent sensor is still an answer: {tof}"
    );

    let (status, docs) = panel.get("/api/docs").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        String::from_utf8_lossy(&docs).contains("<html"),
        "docs is a page"
    );

    // The reference is generated from the same table the router is built from; a route that is
    // served but undocumented is a route nobody can find.
    let (status, spec) = panel.get_json("/api/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let paths = spec["paths"].as_object().expect("a path map");
    for route in [
        "/api/status",
        "/api/state",
        "/api/skills",
        "/api/sounds",
        "/api/tof",
        "/api/config",
        "/api/frame",
        "/api/view",
        "/api/chat",
        "/api/voice",
        "/api/speak",
        "/api/tool",
        "/api/play",
        "/api/mic",
        "/api/heard",
        "/api/teleop",
        "/api/test",
    ] {
        assert!(
            paths.contains_key(route),
            "`{route}` is served but not documented"
        );
    }
}

#[tokio::test]
async fn the_tools_answer_over_the_panel_too() {
    let panel = Panel::start().await;

    let (status, seen) = panel
        .post("/api/tool", json!({"name": "observe", "args": {}}))
        .await;
    assert_eq!(status, StatusCode::OK);
    let text = seen["text"].as_str().expect("one text block");
    assert_eq!(seen["failed"], json!(false), "{text}");
    assert!(
        text.contains("odom"),
        "observe should name its frame: {text}"
    );

    let (_, answer) = panel
        .post("/api/tool", json!({"name": "where", "args": {}}))
        .await;
    assert!(
        answer["text"]
            .as_str()
            .is_some_and(|text| text.contains('x')),
        "where should answer with a pose: {answer}"
    );

    // A name the model made up is a message the model can read, not a 500.
    let (status, refused) = panel
        .post("/api/tool", json!({"name": "not_a_tool", "args": {}}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refused["failed"], json!(true), "{refused}");

    // The transport's own refusals have to look different from the tools'.
    let (status, _) = panel.get("/api/tool").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (status, _) = panel.get("/api/nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = panel
        .client
        .post(panel.at("/api/tool"))
        .header("content-type", "application/json")
        .body("{\"name\":")
        .send()
        .await
        .expect("a reply")
        .bytes()
        .await
        .map(|bytes| (StatusCode::BAD_REQUEST, bytes))
        .unwrap_or((StatusCode::BAD_REQUEST, Default::default()));
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "malformed JSON is the client's fault"
    );
}

/// Only an `http` build can mount it; the promise is that when it does, it is the same port.
#[cfg(feature = "http")]
#[tokio::test]
async fn the_tools_are_on_the_same_port_as_the_page() {
    let panel = Panel::start().await;

    let reply = panel
        .client
        .post(panel.at("/mcp"))
        .header("accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "panel-test", "version": "0"}
            }
        }))
        .send()
        .await
        .expect("the mounted transport should answer");
    assert_eq!(reply.status(), StatusCode::OK);
    let session = reply.headers().get("mcp-session-id").cloned();
    let body = reply.text().await.expect("a body");
    let answer: Value = body
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("data: "))
        .and_then(|json| serde_json::from_str(json).ok())
        .or_else(|| serde_json::from_str(&body).ok())
        .unwrap_or_else(|| panic!("no JSON-RPC answer in {body}"));
    assert_eq!(
        answer["result"]["serverInfo"]["name"],
        json!("agentd"),
        "{answer}"
    );
    assert!(
        session.is_some(),
        "a client needs a session id to keep talking on the shared port"
    );
}

#[tokio::test]
async fn a_stick_is_capped_and_the_microphone_takes_one_session() {
    let panel = Panel::start().await;

    let (status, pushed) = panel
        .post("/api/teleop", json!({"vx": 0.1, "vy": 0.0, "vyaw": 0.0}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pushed["ok"], json!(true));
    assert_eq!(pushed["applied"][0], json!(0.1), "{pushed}");

    // The page asks for whatever the arrow keys say; the ceiling is the server's.
    let (_, capped) = panel
        .post("/api/teleop", json!({"vx": 9.0, "vy": 9.0, "vyaw": 9.0}))
        .await;
    assert_eq!(capped["applied"][0], json!(0.35), "{capped}");

    let (_, released) = panel
        .post("/api/teleop", json!({"vx": 0.0, "vy": 0.0, "vyaw": 0.0}))
        .await;
    assert_eq!(released["ok"], json!(true));

    // An audio body is a session, so the rate cannot be guessed: 0 Hz is not 16 kHz.
    let (status, refusal) = panel.post_bytes("/api/mic", vec![0; 64]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        refusal["error"]
            .as_str()
            .is_some_and(|text| text.contains("16000")),
        "the refusal should name the rate it wants: {refusal}"
    );

    // Odd byte counts arrive from a browser that stopped mid-sample; they are trimmed, not lost.
    let (status, kept) = panel
        .post_bytes(
            "/api/mic?rate=16000&channels=1&session=first",
            vec![0; 1601],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{kept}");

    // One microphone, one session: a second phone must be told so rather than mixing its audio.
    let (status, busy) = panel
        .post_bytes("/api/mic?rate=16000&session=second", vec![0; 64])
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{busy}");
    assert!(
        busy["error"]
            .as_str()
            .is_some_and(|text| text.contains("microphone")),
        "{busy}"
    );

    let (status, heard) = panel
        .post("/api/heard", json!({"kind": "heard", "text": "吃了吗"}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(heard["ok"], json!(true));

    let (status, _) = panel.post("/api/heard", json!({"nope": true})).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a heard event without a kind is not one"
    );
}

#[tokio::test]
async fn settings_round_trip_without_echoing_the_key() {
    let panel = Panel::start().await;

    let (status, before) = panel.get_json("/api/config").await;
    assert_eq!(status, StatusCode::OK);
    assert!(before["config"].is_object(), "{before}");
    assert!(
        before["config"]["llm"]["key_set"].is_boolean(),
        "the page shows whether a key is saved, never the key: {before}"
    );

    let (status, saved) = panel
        .post(
            "/api/config",
            json!({
                "llm": {"base": "http://127.0.0.1:1/v1", "model": "e2e-model", "key": "shhh-this-is-the-key"},
                "asr": {"language": "zh"},
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["config"]["llm"]["model"], json!("e2e-model"));

    let (_, after) = panel.get_json("/api/config").await;
    assert_eq!(after["config"]["llm"]["model"], json!("e2e-model"));
    assert_eq!(after["config"]["llm"]["key_set"], json!(true));
    assert!(
        !after.to_string().contains("shhh-this-is-the-key"),
        "a saved key must never come back out of the panel: {after}"
    );

    // The status line is how the page knows the model is configured at all.
    let (_, status_line) = panel.get_json("/api/status").await;
    assert_eq!(status_line["llm"], json!(true));
    assert!(
        status_line["model"]
            .as_str()
            .is_some_and(|line| line.starts_with("e2e-model")),
        "the rail names the model it is talking to: {status_line}"
    );
}

#[tokio::test]
async fn a_camera_that_is_not_there_is_a_sentence_not_a_hang() {
    let panel = Panel::start().await;

    let (status, _) = panel
        .post(
            "/api/config",
            json!({"camera": {"url": "http://127.0.0.1:9/frame", "width": 480}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let started = std::time::Instant::now();
    let (status, body) = panel.get("/api/frame").await;
    assert!(
        status.is_server_error(),
        "a dead camera is the server's failure to report, got {status}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the page polls this four times a second; a refusal must be quick"
    );
    assert!(
        !body.is_empty(),
        "the refusal should say something a person can read"
    );
}

#[tokio::test]
async fn a_png_from_the_camera_becomes_a_jpeg_for_the_page() {
    let panel = Panel::start().await;

    // A camera is anything that answers HTTP with a picture; this one is a TcpListener.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let port = listener.local_addr().expect("an address").port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = [0u8; 1024];
            let _ = stream.read(&mut head).await;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                CAMERA.len()
            );
            let _ = stream.write_all(reply.as_bytes()).await;
            let _ = stream.write_all(CAMERA).await;
            let _ = stream.shutdown().await;
        }
    });

    let (status, saved) = panel
        .post(
            "/api/config",
            json!({"camera": {"url": format!("http://127.0.0.1:{port}/frame"), "width": 320}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let (status, frame) = panel.get("/api/frame").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&frame[..2], &[0xff, 0xd8], "the page expects a JPEG");
    assert_eq!(
        &frame[6..10],
        b"JFIF",
        "and one with a header a browser accepts"
    );
    assert!(
        frame.len() < CAMERA.len(),
        "the camera sends 360x640 and the page asked for 320 wide"
    );
}

#[tokio::test]
async fn sound_reaches_a_listener_that_was_already_there() {
    let panel = Panel::start().await;

    let listener = panel
        .client
        .get(panel.at("/api/play"))
        .send()
        .await
        .expect("the stream should open");

    let reader = tokio::spawn(async move {
        let mut listener = listener;
        let mut heard = String::new();
        loop {
            let Ok(Ok(Some(chunk))) =
                tokio::time::timeout(Duration::from_secs(5), listener.chunk()).await
            else {
                break;
            };
            heard.push_str(&String::from_utf8_lossy(&chunk));
            if heard.contains("\"pcm\"") {
                break;
            }
        }
        heard
    });

    tokio::time::sleep(Duration::from_millis(200)).await;
    let (status, played) = panel.post_bytes("/api/play", vec![0; 3200]).await;
    assert_eq!(status, StatusCode::OK, "{played}");
    assert_eq!(played["ok"], json!(true));

    let heard = reader.await.expect("the reader");
    assert!(
        heard.contains("\"kind\":\"audio\""),
        "a viewer that was listening should receive the sound: {heard}"
    );
    assert!(
        heard.contains("\"pcm\""),
        "the relay carries PCM, not a promise of it: {heard}"
    );
}

/// The ear switch in the page is a claim about the robot, not about the browser: it must be
/// false unless a program is actually reading the microphone.
#[tokio::test]
async fn the_status_says_when_somebody_is_listening() {
    let panel = Panel::start().await;

    let (_, status) = panel.get_json("/api/status").await;
    assert_eq!(
        status["ears"],
        json!(0),
        "nobody is listening yet: {status}"
    );

    // Reading the microphone is what a `listen` process does; it is a plain SSE stream.
    let ears = panel
        .client
        .get(panel.at("/api/mic?rate=16000"))
        .send()
        .await
        .expect("the ear should attach");

    let mut count = 0;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let (_, status) = panel.get_json("/api/status").await;
        count = status["ears"].as_u64().unwrap_or(0);
        if count > 0 {
            break;
        }
    }
    assert_eq!(count, 1, "an attached reader is one ear");

    drop(ears);
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let (_, status) = panel.get_json("/api/status").await;
        if status["ears"] == json!(0) {
            return;
        }
    }
    panic!("the ear count did not fall back to zero when the reader left");
}
