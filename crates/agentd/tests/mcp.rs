#![cfg(all(feature = "mcp", feature = "fake"))]

use std::process::Stdio;
use std::time::Duration;

use agentd_test_support::{Control, FakeOptions};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const TOOLS: [&str; 27] = [
    "observe",
    "where",
    "see",
    "scan",
    "head",
    "step",
    "goto",
    "place",
    "drive",
    "act",
    "wait",
    "cancel",
    "stop",
    "say",
    "speak",
    "settle",
    "play",
    "face",
    "volume",
    "posture",
    "mode",
    "autonomy",
    "skills",
    "policy_list",
    "policy_load",
    "skill_add",
    "skill_remove",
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
            .args(["--socket", &socket.display().to_string(), "--log", "warn", "serve", "--mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn agentd");

        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));

        let mut client = Client { child, stdin, stdout, next_id: 1 };
        client.initialize().await;
        client
    }

    async fn send(&mut self, message: Value) {
        let mut line = serde_json::to_string(&message).expect("encode");
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await.expect("write");
        self.stdin.flush().await.expect("flush");
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut line = String::new();
        loop {
            line.clear();
            let read = tokio::time::timeout_at(deadline, self.stdout.read_line(&mut line))
                .await
                .unwrap_or_else(|_| panic!("no answer to `{method}` within 10 s; got so far: {line:?}"))
                .expect("read");
            assert!(read > 0, "the server closed stdout while waiting for `{method}`");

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
        assert!(answer.get("result").is_some(), "initialize failed: {answer}");
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

async fn fake_daemon(dir: &std::path::Path) -> (std::path::PathBuf, Control) {
    let socket = dir.join("robotd.sock");
    let control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");
    (socket, control)
}

#[tokio::test]
async fn a_client_can_list_every_tool() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    let answer = client.request("tools/list", json!({})).await;
    let tools = answer["result"]["tools"].as_array().unwrap_or_else(|| panic!("no tools in {answer}"));

    let mut names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    names.sort_unstable();
    let mut expected = TOOLS.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected, "the tool list is part of the contract");

    for tool in tools {
        let name = tool["name"].as_str().unwrap_or("?");
        assert!(tool["description"].as_str().is_some_and(|d| d.len() > 20), "`{name}` has no usable description");
        assert!(tool["inputSchema"]["type"] == json!("object"), "`{name}` has no object schema");
    }
}

#[tokio::test]
async fn observe_is_the_first_call_and_it_answers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    let answer = client.request("tools/call", json!({"name": "observe", "arguments": {}})).await;
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();

    assert_ne!(result["isError"], json!(true), "{text}");
    assert!(text.contains("homed="), "{text}");
    assert!(text.contains("odom"), "{text}");
    assert!(text.contains("standup"), "{text}");
    assert!(text.contains("roller_spin"), "{text}");
}

#[tokio::test]
async fn a_tool_that_cannot_run_says_why_instead_of_failing_the_call() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, _control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    let answer = client.request("tools/call", json!({"name": "act", "arguments": {"skill": "sit_toggle"}})).await;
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

    let answer = client
        .request("tools/call", json!({"name": "goto", "arguments": {"x": 0.25, "y": 0.0, "timeout_s": 10.0}}))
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

    let answer =
        client.request("tools/call", json!({"name": "wait", "arguments": {"job": job, "timeout_s": 20.0}})).await;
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

    let invented = client.request("tools/call", json!({"name": "fly", "arguments": {}})).await;
    assert!(
        invented.get("error").is_some() || invented["result"]["isError"] == json!(true),
        "an unknown tool must be a refusal: {invented}"
    );

    let wrong = client.request("tools/call", json!({"name": "goto", "arguments": {"x": "left"}})).await;
    assert!(
        wrong.get("error").is_some() || wrong["result"]["isError"] == json!(true),
        "`x: \"left\"` must not reach the motion law: {wrong}"
    );

    let unknown = client.request("nonsense/method", json!({})).await;
    assert_eq!(unknown["error"]["code"], json!(-32601), "an unknown method is -32601: {unknown}");

    let alive = client.request("tools/call", json!({"name": "where", "arguments": {}})).await;
    let text = alive["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains('x'), "the server should still be serving: {alive}");
}

/// The policy tools end to end: MCP in, `robot.*` calls out, and the daemon's own sentences back.
#[tokio::test]
async fn a_skill_can_be_added_listed_and_removed_through_the_protocol() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    let listed = client.request("tools/call", json!({"name": "skills", "arguments": {}})).await;
    let text = listed["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_ne!(listed["result"]["isError"], json!(true), "{text}");
    assert!(text.contains("standup"), "the config's skills: {text}");

    // A new name with no length is refused here, before anything crosses the wire.
    let no_length = client
        .request(
            "tools/call",
            json!({"name": "skill_add", "arguments": {"name": "jump", "path": "/home/microduck/shengren/jump_obs.onnx"}}),
        )
        .await;
    let text = no_length["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_eq!(no_length["result"]["isError"], json!(true), "{text}");
    assert!(text.contains("`duration` is required"), "{text}");
    assert!(control.writes().is_empty(), "a refused call must not reach the daemon");

    let added = client
        .request(
            "tools/call",
            json!({"name": "skill_add", "arguments": {
                "name": "jump",
                "path": "/home/microduck/shengren/jump_obs.onnx",
                "duration": 1.0,
                "unwind_s": 0.5,
            }}),
        )
        .await;
    let text = added["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_ne!(added["result"]["isError"], json!(true), "{text}");
    assert!(text.contains("`jump`"), "{text}");

    let writes = control.writes();
    assert_eq!(writes.len(), 1, "one call, one wire message: {writes:?}");
    assert_eq!(writes[0].name, "jump");
    assert_eq!(writes[0].duration, Some(1.0));
    assert_eq!(writes[0].unwind_s, Some(0.5));
    assert_eq!(writes[0].path.as_deref(), Some("/home/microduck/shengren/jump_obs.onnx"));
    assert!(!writes[0].overridden, "a client cannot make an entry an override");

    let remove = client.request("tools/call", json!({"name": "skill_remove", "arguments": {"name": "jump"}})).await;
    let text = remove["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_ne!(remove["result"]["isError"], json!(true), "{text}");
    assert_eq!(control.removals(), vec!["jump".to_owned()]);
}

/// A slot swap carries the absolute path and the slot name, and a relative one never leaves here.
#[tokio::test]
async fn a_policy_slot_can_be_swapped_through_the_protocol() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (socket, control) = fake_daemon(dir.path()).await;
    let mut client = Client::connected(&socket).await;

    let listed = client.request("tools/call", json!({"name": "policy_list", "arguments": {}})).await;
    let text = listed["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("mode walk"), "{text}");

    let relative = client
        .request("tools/call", json!({"name": "policy_load", "arguments": {"slot": "walk", "path": "walk.onnx"}}))
        .await;
    let text = relative["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_eq!(relative["result"]["isError"], json!(true), "{text}");
    assert!(text.contains("must be absolute"), "{text}");
    assert!(control.loads().is_empty(), "a relative path must not reach the daemon");

    let swapped = client
        .request(
            "tools/call",
            json!({"name": "policy_load", "arguments": {"slot": "walk", "path": "/opt/robot/policies/current/alpha_walking.onnx"}}),
        )
        .await;
    let text = swapped["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_ne!(swapped["result"]["isError"], json!(true), "{text}");

    let loads = control.loads();
    assert_eq!(loads.len(), 1, "{loads:?}");
    assert_eq!(loads[0].0, "walk");
    assert_eq!(loads[0].1.as_deref(), Some("/opt/robot/policies/current/alpha_walking.onnx"));
}

/// A built-in has no entry to remove, and the tool says so instead of asking the daemon.
#[tokio::test]
async fn a_built_in_skill_is_refused_before_it_reaches_the_daemon() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let control = agentd_test_support::serve_unix(
        &socket,
        FakeOptions { built_in: vec!["sit_toggle".to_owned()], ..FakeOptions::default() },
    )
    .await
    .expect("fake robotd");
    let mut client = Client::connected(&socket).await;

    let answer =
        client.request("tools/call", json!({"name": "skill_remove", "arguments": {"name": "sit_toggle"}})).await;
    let text = answer["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert_eq!(answer["result"]["isError"], json!(true), "{text}");
    assert!(text.contains("built in"), "{text}");
    assert!(control.removals().is_empty());
}
