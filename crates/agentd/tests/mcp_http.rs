//! The tools on a URL, spoken to with a real HTTP client.
//!
//! This is the transport a phone, a second robot or a hosted assistant uses, and none of them
//! can spawn a child process on the duck. What is worth asserting is not that bytes move but
//! that a client can do the whole dance — initialize, initialized, list, call — over nothing but
//! a socket, and that a refusal is still a refusal rather than a transport error.

#![cfg(all(feature = "http", feature = "fake"))]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// The daemon on the other side is the L1 fake; everything above the socket is the real server.
struct Rig {
    child: Child,
    url: String,
    client: reqwest::Client,
    session: Option<String>,
    _socket: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Rig {
    async fn start() -> Self {
        let socket = tempfile::tempdir().expect("temp dir");
        let path = socket.path().join("duck.sock");
        agentd_test_support::serve_unix(&path, agentd_test_support::FakeOptions::default())
            .await
            .expect("the fake daemon should listen");

        let mut child = Command::new(env!("CARGO_BIN_EXE_agentd"))
            .arg("--socket")
            .arg(&path)
            .arg("serve")
            // Port 0: the port is the operating system's business, and the banner is how a
            // caller finds out which one it got.
            .arg("--http")
            .arg("127.0.0.1:0")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("agentd should start");

        let stdout = child.stdout.take().expect("piped stdout");
        // A thread reads the pipe because it blocks; the test awaits the answer because the fake
        // daemon on the other side of this socket is a task on this very runtime, and a blocking
        // wait here would starve it into the child's own connect timeout.
        let (ready, wait) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let mut ready = Some(ready);
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(rest) = line.strip_prefix("tools: ")
                    && let Some(ready) = ready.take()
                {
                    let _ = ready.send(rest.trim().to_owned());
                }
            }
        });
        let url = tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .expect("agentd never printed the address it was serving on")
            .expect("agentd stopped before it served anything");

        Self {
            child,
            url,
            client: reqwest::Client::new(),
            session: None,
            _socket: socket,
        }
    }

    async fn post(&mut self, body: serde_json::Value) -> (reqwest::StatusCode, serde_json::Value) {
        let mut request = self
            .client
            .post(&self.url)
            .header("accept", "application/json, text/event-stream")
            .json(&body);
        if let Some(session) = &self.session {
            request = request.header("mcp-session-id", session.clone());
        }
        let response = request
            .send()
            .await
            .expect("the request should reach the server");
        let status = response.status();
        if let Some(session) = response.headers().get("mcp-session-id")
            && let Ok(text) = session.to_str()
        {
            self.session = Some(text.to_owned());
        }
        let text = response.text().await.expect("a body");
        (status, unwrap(&text))
    }

    async fn start_session(&mut self) {
        let (status, body) = self
            .post(serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "cargo-test", "version": "0"}
                }
            }))
            .await;
        assert_eq!(status, reqwest::StatusCode::OK, "initialize: {body}");
        assert_eq!(body["result"]["serverInfo"]["name"], "agentd");
        assert!(
            body["result"]["instructions"]
                .as_str()
                .is_some_and(|text| text.len() > 100),
            "a client that connects must be told how to use the tools: {body}"
        );
        assert!(
            self.session.is_some(),
            "initialize should hand out a session id"
        );

        let (status, _) = self
            .post(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        assert!(status.is_success(), "initialized: {status}");
    }
}

/// A streamable HTTP response is either one JSON object or a stream of `data:` lines. Take the
/// last one, which is the answer.
fn unwrap(body: &str) -> serde_json::Value {
    for line in body.lines().rev() {
        if let Some(json) = line.strip_prefix("data: ") {
            return serde_json::from_str(json).unwrap_or(serde_json::Value::Null);
        }
    }
    serde_json::from_str(body).unwrap_or(serde_json::Value::Null)
}

#[tokio::test]
async fn a_client_can_list_and_call_over_http() {
    let mut rig = Rig::start().await;
    rig.start_session().await;

    let (status, listed) = rig
        .post(serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{listed}");
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("a tool list")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        names,
        agentd_mcp::catalog::names(),
        "the catalog is the whole surface, in the order it is published"
    );

    let (_, answer) = rig
        .post(serde_json::json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "where", "arguments": {}}
        }))
        .await;
    let text = answer["result"]["content"][0]["text"]
        .as_str()
        .expect("one text block");
    assert!(text.contains("odom"), "where should name its frame: {text}");
    assert_eq!(answer["result"]["isError"], false);

    let (_, refused) = rig
        .post(serde_json::json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "act", "arguments": {"skill": "sit_toggle"}}
        }))
        .await;
    let text = refused["result"]["content"][0]["text"]
        .as_str()
        .expect("one text block");
    assert_eq!(
        refused["result"]["isError"], true,
        "a skill that does not exist is a failed call, not a transport error: {refused}"
    );
    assert!(
        text.contains("It has:"),
        "the refusal should list the real names: {text}"
    );
}

#[tokio::test]
async fn an_unknown_session_is_not_served() {
    let mut rig = Rig::start().await;
    rig.start_session().await;
    rig.session = Some("00000000-0000-0000-0000-000000000000".to_owned());

    let (status, _) = rig
        .post(serde_json::json!({"jsonrpc": "2.0", "id": 9, "method": "tools/list"}))
        .await;
    assert!(
        status.is_client_error(),
        "a made-up session id should be refused, got {status}"
    );
}
