//! The CLI, against a real socket speaking the real protocol.
//!
//! These run the actual binary. A test that called the library instead would pass while the
//! binary refused to start, which is the failure mode of every CLI that is only ever tested
//! through its internals.

use agentd_test_support::{FakeOptions, serve_unix};
use serde_json::Value;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_agentd")
}

async fn run(
    socket: &std::path::Path,
    extra: &[&str],
) -> (std::process::ExitStatus, String, String) {
    let socket = socket.to_str().expect("utf-8 path");
    let mut args = vec!["--socket", socket];
    args.extend(extra);

    let output = tokio::process::Command::new(bin())
        .args(&args)
        .output()
        .await
        .expect("spawn agentd");
    (
        output.status,
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[tokio::test]
async fn observe_reports_what_the_robot_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = serve_unix(&socket, FakeOptions::default())
        .await
        .expect("fake robotd");

    let (status, stdout, stderr) = run(&socket, &["observe", "--json"]).await;
    assert!(status.success(), "agentd failed: {stderr}");

    let value: Value = serde_json::from_str(&stdout).expect("observation is JSON");
    assert_eq!(value["frame"], "odom", "the frame must never be implied");
    assert_eq!(value["homed"], true);
    assert_eq!(value["fallen"], false);
    assert_eq!(value["gate"]["ok"], true, "a clean duck is clear to move");
    assert_eq!(value["driving"]["pad"], false);
    assert_eq!(value["voice"]["tts"], false, "no backend is configured yet");
    assert!(
        value["skills"].as_array().is_some_and(|s| !s.is_empty()),
        "skills come from the robot, not from a constant"
    );
}

#[tokio::test]
async fn observe_says_why_a_refusal_would_happen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = serve_unix(
        &socket,
        FakeOptions {
            homed: false,
            ..FakeOptions::default()
        },
    )
    .await
    .expect("fake robotd");

    let (status, stdout, _stderr) = run(&socket, &["observe", "--json"]).await;
    assert!(status.success());

    let value: Value = serde_json::from_str(&stdout).expect("observation is JSON");
    assert_eq!(value["gate"]["ok"], false, "an unhomed duck cannot walk");
    assert_eq!(value["gate"]["why"], "not_homed");
    assert!(
        value["gate"]["hint"]
            .as_str()
            .is_some_and(|h| !h.is_empty()),
        "a refusal without a next step is a dead end for the model"
    );
}

#[tokio::test]
async fn goto_fails_loudly_and_quickly_when_the_duck_cannot_walk() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("robotd.sock");
    let _control = serve_unix(
        &socket,
        FakeOptions {
            homed: false,
            ..FakeOptions::default()
        },
    )
    .await
    .expect("fake robotd");

    let (status, stdout, _stderr) = run(&socket, &["goto", "1.0", "0.0"]).await;

    // A refused walk is a failed command: scripts must not believe the duck arrived.
    assert!(
        !status.success(),
        "goto to an unhomed duck reported success"
    );
    let report: Value = serde_json::from_str(&stdout).expect("still a report");
    assert_eq!(report["stop"], "not_homed");
    assert_eq!(report["travelled_m"], 0.0);
}

#[tokio::test]
async fn a_missing_socket_is_one_clear_sentence() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("nothing-here.sock");

    let (status, _stdout, stderr) = run(&socket, &["observe"]).await;

    assert!(!status.success());
    assert!(
        stderr.contains("connect to") && stderr.contains("nothing-here.sock"),
        "unhelpful error: {stderr}"
    );
    // One mention of the OS error, not two: the message is for a human at a terminal.
    assert_eq!(stderr.matches("No such file").count(), 1, "{stderr}");
}
