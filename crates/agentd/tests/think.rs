#![cfg(all(feature = "think", feature = "fake"))]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentd_test_support::FakeOptions;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Mock {
    base: String,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Mock {
    async fn start(answers: Vec<Value>) -> Self {
        Self::with(answers, false).await
    }

    /// A server whose model does not look at pictures: a body carrying an image part is answered
    /// 400 the way a text-only model behind a gateway is.
    async fn without_vision(answers: Vec<Value>) -> Self {
        Self::with(answers, true).await
    }

    async fn with(answers: Vec<Value>, refuse_images: bool) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let base = format!("http://{}/v1", listener.local_addr().expect("an address"));
        let requests = Arc::new(Mutex::new(Vec::new()));

        let seen = Arc::clone(&requests);
        tokio::spawn(async move {
            let mut turn = 0;
            while let Ok((mut stream, _)) = listener.accept().await {
                let Some(body) = read_request(&mut stream).await else {
                    continue;
                };
                let parsed = serde_json::from_slice::<Value>(&body).ok();
                if let Some(value) = parsed.clone() {
                    seen.lock().expect("lock").push(value);
                }
                // A refusal does not advance the turn: the retry is the same turn without pixels.
                if refuse_images && carries_image(parsed.as_ref()) {
                    let payload = json!({"error": {"message": "this model does not support image input"}}).to_string();
                    let reply = format!(
                        "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    continue;
                }
                let answer = answers
                    .get(turn)
                    .or_else(|| answers.last())
                    .cloned()
                    .unwrap_or_else(|| json!({"choices": [{"message": {"content": "…"}}]}));
                turn += 1;
                let payload = answer.to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });

        Self { base, requests }
    }

    fn asked(&self) -> Vec<Value> {
        self.requests.lock().expect("lock").clone()
    }
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await.ok()?.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(split) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..split]).to_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let start = split + 4;
            while buffer.len() < start + length {
                let read = stream.read(&mut chunk).await.ok()?;
                if read == 0 {
                    break;
                }
                buffer.extend_from_slice(&chunk[..read]);
            }
            return Some(buffer[start..(start + length).min(buffer.len())].to_vec());
        }
    }
}

fn asks_for(name: &str, args: &str) -> Value {
    json!({
        "choices": [{
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": format!("call_{name}"),
                    "type": "function",
                    "function": {"name": name, "arguments": args},
                }],
            }
        }]
    })
}

fn says(text: &str) -> Value {
    json!({"choices": [{"message": {"role": "assistant", "content": text}}]})
}

async fn think(socket: &std::path::Path, config: &std::path::Path, goal: &str) -> (bool, String, String) {
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_agentd"))
        .args([
            "--socket",
            socket.to_str().expect("utf-8"),
            "--config",
            config.to_str().expect("utf-8"),
            "--log",
            "warn",
            "think",
            goal,
        ])
        .output()
        .await
        .expect("spawn agentd");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[tokio::test]
async fn a_tool_result_reaches_the_model_and_the_answer_comes_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let mock = Mock::start(vec![asks_for("where", "{}"), says("你站在原地。")]).await;
    let config = dir.path().join("agentd.toml");
    std::fs::write(&config, format!("[llm]\nbase = \"{}\"\nmodel = \"mock\"\n", mock.base)).expect("write config");

    let (ok, stdout, stderr) = think(&socket, &config, "你在哪").await;
    assert!(ok, "think failed: {stderr}");
    assert!(stdout.contains("→ where"), "the page should show the call: {stdout}");
    assert!(stdout.contains("✓ where"), "and its result: {stdout}");
    assert!(stdout.contains("你站在原地。"), "and the answer: {stdout}");

    let asked = mock.asked();
    assert_eq!(asked.len(), 2, "one turn for the call, one for the answer");
    assert_eq!(asked[0]["model"], json!("mock"));
    assert!(
        asked[0]["tools"].as_array().is_some_and(|tools| tools.len() == 27),
        "the model must be offered the whole catalog: {:?}",
        asked[0]["tools"].as_array().map(Vec::len)
    );

    let second = &asked[1]["messages"];
    let messages = second.as_array().expect("a message list");
    assert!(
        messages.iter().any(|message| { message["role"] == json!("user") && message["content"] == json!("你在哪") }),
        "the question should still be in the transcript, exactly as spoken: {second}"
    );
    let echoed = messages
        .iter()
        .find(|message| message["role"] == json!("assistant") && message.get("tool_calls").is_some())
        .expect("the assistant's tool call echoed back");
    assert_eq!(echoed["tool_calls"][0]["id"], json!("call_where"));
    let tool = messages.iter().find(|message| message["role"] == json!("tool")).expect("a tool result");
    assert_eq!(tool["tool_call_id"], json!("call_where"));
    assert!(
        tool["content"].as_str().is_some_and(|text| text.contains("odom")),
        "the model should be given the tool's own words: {tool}"
    );
}

#[tokio::test]
async fn a_soul_file_next_to_the_config_reaches_the_system_prompt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let mock = Mock::start(vec![says("Ahoy.")]).await;
    let config = dir.path().join("agentd.toml");
    std::fs::write(&config, format!("[llm]\nbase = \"{}\"\nmodel = \"mock\"\n", mock.base)).expect("write config");
    std::fs::write(dir.path().join("SOUL.md"), "Speak like a tired sea captain.").expect("write soul");

    let (ok, stdout, stderr) = think(&socket, &config, "在吗").await;
    assert!(ok, "think failed: {stderr}");
    assert!(stdout.contains("Ahoy."), "{stdout}");

    let asked = mock.asked();
    let system = asked[0]["messages"][0].clone();
    assert_eq!(system["role"], json!("system"));
    let prompt = system["content"].as_str().expect("text system prompt");
    assert!(prompt.contains("SOUL.md"), "{prompt}");
    assert!(prompt.contains("Speak like a tired sea captain."), "{prompt}");
}

#[tokio::test]
async fn max_steps_from_the_config_limits_the_loop() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let mock = Mock::start(vec![asks_for("where", "{}"), asks_for("where", "{}"), says("never reached")]).await;
    let config = dir.path().join("agentd.toml");
    std::fs::write(&config, format!("[llm]\nbase = \"{}\"\nmodel = \"mock\"\nmax_steps = 2\n", mock.base))
        .expect("write config");

    let (ok, stdout, stderr) = think(&socket, &config, "你在哪").await;
    assert!(ok, "think failed: {stderr}");
    assert!(stdout.contains("too many steps"), "the configured limit should stop the loop: {stdout}");
    assert_eq!(mock.asked().len(), 2, "only two model round trips should be made");
}

#[tokio::test]
async fn a_failed_tool_is_reported_to_the_model_not_hidden() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let mock =
        Mock::start(vec![asks_for("act", r#"{"skill":"fly_away"}"#), says("它没有这个技能，我先站着不动。")]).await;
    let config = dir.path().join("agentd.toml");
    std::fs::write(&config, format!("[llm]\nbase = \"{}\"\nmodel = \"mock\"\n", mock.base)).expect("write config");

    let (ok, stdout, _) = think(&socket, &config, "飞起来").await;
    assert!(ok);
    assert!(stdout.contains("✗ act"), "a refusal is marked as one: {stdout}");
    assert!(stdout.contains("它没有这个技能，我先站着不动。"), "{stdout}");

    let asked = mock.asked();
    let tool = asked[1]["messages"]
        .as_array()
        .and_then(|messages| messages.iter().find(|message| message["role"] == json!("tool")))
        .expect("the refusal reached the model");
    assert!(tool["content"].as_str().is_some_and(|text| text.contains("no skill")), "{tool}");
}

#[tokio::test]
async fn a_model_that_is_not_there_is_one_sentence() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let config = dir.path().join("agentd.toml");
    std::fs::write(&config, "[llm]\nbase = \"http://127.0.0.1:9/v1\"\nmodel = \"gone\"\n").expect("write config");

    let (ok, stdout, stderr) = think(&socket, &config, "在吗").await;
    assert!(ok, "an unreachable model is not a crash: {stderr}");
    assert!(
        stdout.contains("! ") && stdout.contains("127.0.0.1:9"),
        "the failure should name what it could not reach: {stdout}"
    );
    assert!(stderr.is_empty(), "a clean run writes nothing to stderr: {stderr}");
}

#[tokio::test]
async fn with_no_model_configured_the_goal_is_refused_before_anything_moves() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let config = dir.path().join("agentd.toml");
    let (ok, stdout, stderr) = think(&socket, &config, "在吗").await;
    assert!(!ok, "with no model there is nothing to think with");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("no model"), "the sentence should say what is missing and where: {stderr}");
}

/// An 8×8 red PNG, so `see` has something to capture without a robot behind it.
const RED_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 8, 0, 0, 0, 8, 8, 2, 0, 0, 0, 75, 109, 41,
    220, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 56, 33, 34, 130, 21, 49, 12, 45, 9, 0, 159, 33, 60, 1, 110, 20,
    103, 103, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

async fn a_camera() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let url = format!("http://{}/frame", listener.local_addr().expect("an address"));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = read_request(&mut stream).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                RED_PNG.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(RED_PNG).await;
            let _ = stream.shutdown().await;
        }
    });
    url
}

fn carries_image(body: Option<&Value>) -> bool {
    body.and_then(|body| body["messages"].as_array()).is_some_and(|messages| !image_parts(messages).is_empty())
}

fn image_parts(messages: &[Value]) -> Vec<&Value> {
    messages
        .iter()
        .filter_map(|message| message["content"].as_array())
        .flat_map(|parts| parts.iter())
        .filter(|part| part["type"] == json!("image_url"))
        .collect()
}

#[tokio::test]
async fn a_picture_a_tool_returns_reaches_the_model_as_an_image() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let camera = a_camera().await;
    let mock = Mock::start(vec![asks_for("see", "{}"), says("红色的。")]).await;
    let config = dir.path().join("agentd.toml");
    std::fs::write(
        &config,
        format!("[llm]\nbase = \"{}\"\nmodel = \"mock\"\n\n[camera]\nurl = \"{camera}\"\nwidth = 64\n", mock.base),
    )
    .expect("write config");

    let (ok, stdout, stderr) = think(&socket, &config, "你看到了什么").await;
    assert!(ok, "think failed: {stderr}");
    assert!(stdout.contains("✓ see"), "the camera answered: {stdout}");

    let asked = mock.asked();
    let before = asked[0]["messages"].as_array().expect("a message list");
    assert!(image_parts(before).is_empty(), "nothing had been seen yet: {before:?}");

    let after = asked[1]["messages"].as_array().expect("a message list");
    let parts = image_parts(after);
    assert_eq!(parts.len(), 1, "the frame the camera gave should be one image part: {after:?}");
    let url = parts[0]["image_url"]["url"].as_str().expect("a data url");
    assert!(
        url.starts_with("data:image/jpeg;base64,"),
        "the frame is re-encoded as jpeg: {}",
        &url[..40.min(url.len())]
    );
    assert!(url.len() > 256, "a whole frame, not an empty string: {} bytes", url.len());
}

/// A model that cannot see is told so, and the turn still ends with an answer: the pictures are
/// dropped and the retry goes without them.
#[tokio::test]
async fn a_model_that_refuses_pictures_is_retried_without_them() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = agentd_test_support::serve_unix(&socket, FakeOptions::default()).await.expect("fake robotd");

    let camera = a_camera().await;
    let mock = Mock::without_vision(vec![asks_for("see", "{}"), says("看得到。")]).await;
    let config = dir.path().join("agentd.toml");
    std::fs::write(
        &config,
        format!("[llm]\nbase = \"{}\"\nmodel = \"mock\"\n\n[camera]\nurl = \"{camera}\"\nwidth = 64\n", mock.base),
    )
    .expect("write config");

    let (ok, stdout, stderr) = think(&socket, &config, "你看到了什么").await;
    assert!(ok, "the turn must survive a refusal about pictures: {stderr}");
    assert!(stdout.contains("cannot see pictures"), "the person is told why: {stdout}");
    assert!(stdout.contains("✓ see"), "the frame is still taken and shown: {stdout}");

    let asked = mock.asked();
    assert_eq!(asked.len(), 3, "the ask, the refusal, the retry: {asked:?}");
    assert!(!image_parts(asked[1]["messages"].as_array().expect("messages")).is_empty());
    assert!(
        image_parts(asked[2]["messages"].as_array().expect("messages")).is_empty(),
        "the retry carries no pictures: {:?}",
        asked[2]["messages"]
    );
}
