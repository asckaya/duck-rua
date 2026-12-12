//! The MCP face, over a real pipe, against a real (fake-hardware) daemon.
//!
//! This is the test that answers "does Claude Desktop see a duck?" without a duck: the binary
//! is spawned as a client would spawn it, and the two frames that matter are exchanged by hand.
//! Everything below `serve --mcp` is the production path — the same `Duck`, the same skills, the
//! same guard chain — talking to the level-1 daemon on a unix socket.
#![cfg(all(feature = "mcp", feature = "fake"))]

use std::process::Stdio;
use std::time::Duration;

use agentd_test_support::{Control, FakeOptions};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// The tools a model is allowed to reach for. Order is the order they are declared in.
const TOOLS: [&str; 22] = [
    "observe", "where", "see", "scan", "head", "step", "goto", "place", "drive", "act", "wait",
    "cancel", "stop", "say", "speak", "settle", "play", "face", "volume", "posture", "mode",
    "autonomy",
];

struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Client {
    async fn connected(socket: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_agentd"))
            .args([
                "--socket",
                &socket.display().to_string(),
                "--log",
                "warn",
                "serve",
                "--mcp",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn agentd");

        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));

        let mut client = Client {
            child,
            stdin,
            stdout,
            next_id: 1,
        };
        client.initialize().await;
        client
    }

    async fn send(&mut self, message: Value) {
        let mut line = serde_json::to_string(&message).expect("encode");
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await.expect("write");
        self.stdin.flush().await.expect("flush");
    }

    /// One request, one response. The server may interleave notifications, so anything without
    /// the id we are waiting for is skipped — but only after being printed on failure.
    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut line = String::new();
        loop {
            line.clear();
            let read = tokio::time::timeout_at(deadline, self.stdout.read_line(&mut line))
                .await
                .unwrap_or_else(|_| {
                    panic!("no answer to `{method}` within 10 s; got so far: {line:?}")
                })
                .expect("read");
            assert!(
                read > 0,
                "the server closed stdout while waiting for `{method}`"
            );

            let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
                panic!("not JSON: {line:?}");
            };
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
        }
    }

    async fn initialize(&mut self) {
        let answer = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "agentd-test", "version": "0.0.0"}
                }),
            )
            .await;
        assert!(
            answer.get("result").is_some(),
            "initialize failed: {answer}"
        );
        // The handshake is only complete once the client says so.
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

async fn fake_daemon(dir: &std::path::Path) -> (std::path::PathBuf, Control) {
    let socket = dir.join("robotd.sock");
    let control = agentd_test_support::serve_unix(&socket, FakeOptions::default())
        .await
        .expect("fake robotd");
    (socket, control)
}

#[tokio::test]
async fn a_client_can_list_every_tool() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    let answer = client.request("tools/list", json!({})).await;
    let tools = answer["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools in {answer}"));

    // Order is the server's business (rmcp sorts by name); the set is the contract.
    let mut names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    names.sort_unstable();
    let mut expected = TOOLS.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected, "the tool list is part of the contract");

    // A tool without a description is a tool a model will misuse; a tool without a schema is
    // one a client may refuse to send arguments for.
    for tool in tools {
        let name = tool["name"].as_str().unwrap_or("?");
        assert!(
            tool["description"].as_str().is_some_and(|d| d.len() > 20),
            "`{name}` has no usable description"
        );
        assert!(
            tool["inputSchema"]["type"] == json!("object"),
            "`{name}` has no object schema"
        );
    }
}

#[tokio::test]
async fn observe_is_the_first_call_and_it_answers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    let answer = client
        .request("tools/call", json!({"name": "observe", "arguments": {}}))
        .await;
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();

    assert_ne!(result["isError"], json!(true), "{text}");
    assert!(text.contains("homed="), "{text}");
    assert!(text.contains("odom"), "{text}");
    // And the skill list the model sees is the daemon's, not a constant in this repository.
    assert!(text.contains("standup"), "{text}");
    // `roller_spin` is a name only the daemon knows this duck has.
    assert!(text.contains("roller_spin"), "{text}");
}

#[tokio::test]
async fn a_tool_that_cannot_run_says_why_instead_of_failing_the_call() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    // A name that looks plausible; this duck does not have it.
    let answer = client
        .request(
            "tools/call",
            json!({"name": "act", "arguments": {"skill": "sit_toggle"}}),
        )
        .await;
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();

    assert_eq!(result["isError"], json!(true), "{text}");
    assert!(text.contains("no skill `sit_toggle`"), "{text}");
    assert!(text.contains("standup"), "{text}");
}

#[tokio::test]
async fn goto_walks_and_reports_arrival_through_the_protocol() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    // A motion answers with a job; the walk itself is collected with `wait`. Two calls, because
    // a model that starts a metre-long walk should be able to say what it is doing meanwhile.
    let answer = client
        .request(
            "tools/call",
            json!({"name": "goto", "arguments": {"x": 0.25, "y": 0.0, "timeout_s": 10.0}}),
        )
        .await;
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert_ne!(result["isError"], json!(true), "{text}");
    let job = text
        .trim_start_matches("job ")
        .split(':')
        .next()
        .and_then(|id| id.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("a receipt with a job id: {text}"));

    let answer = client
        .request(
            "tools/call",
            json!({"name": "wait", "arguments": {"job": job, "timeout_s": 20.0}}),
        )
        .await;
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert_ne!(result["isError"], json!(true), "{text}");
    assert!(text.starts_with("reached"), "{text}");
}

#[tokio::test]
async fn nonsense_is_an_error_and_the_server_keeps_serving() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    // A model that invents a tool name should be told, not disconnected: an agent loop that
    // loses its transport because of one bad guess cannot recover, one that reads a JSON-RPC
    // error can.
    let invented = client
        .request("tools/call", json!({"name": "fly", "arguments": {}}))
        .await;
    assert!(
        invented.get("error").is_some() || invented["result"]["isError"] == json!(true),
        "an unknown tool must be a refusal: {invented}"
    );

    // Same for arguments of the wrong type: the schema is the contract, and rmcp validates it
    // before any of this repository's code runs.
    let wrong = client
        .request(
            "tools/call",
            json!({"name": "goto", "arguments": {"x": "left"}}),
        )
        .await;
    assert!(
        wrong.get("error").is_some() || wrong["result"]["isError"] == json!(true),
        "`x: \"left\"` must not reach the motion law: {wrong}"
    );

    let unknown = client.request("nonsense/method", json!({})).await;
    assert_eq!(
        unknown["error"]["code"],
        json!(-32601),
        "an unknown method is -32601: {unknown}"
    );

    // And after all of that, the tool surface still answers.
    let alive = client
        .request("tools/call", json!({"name": "where", "arguments": {}}))
        .await;
    let text = alive["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        text.contains('x'),
        "the server should still be serving: {alive}"
    );
}
