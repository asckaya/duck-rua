//! A daemon restart, seen from a client that stays open.
//!
//! The panel, the MCP server and the voice loop all hold one [`Duck`] for their whole life.
//! `robotd` restarting is routine — a deploy, a crash, `cargo xtask sim down && up` — and a client that
//! treats it as the end of the world is a client somebody has to restart by hand.

#![cfg(unix)]

use std::time::{Duration, Instant};

use agentd_core::duck::{Duck, DuckOptions};
use duck_ipc_proto::RobotState;
use tokio::task::JoinHandle;

/// Wait for a frame that satisfies `ready`, or give up.
async fn wait_for(duck: &Duck, within: Duration, ready: impl Fn(&RobotState) -> bool) -> bool {
    let began = Instant::now();
    while began.elapsed() < within {
        if let Some(state) = duck.state()
            && ready(&state)
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

/// Listen on `path`, serve the first client that arrives, and hand back the serving task.
///
/// The task is what a daemon restart kills: aborting it drops the socket, exactly as `robotd`
/// exiting does.
async fn serve_one(path: &std::path::Path) -> JoinHandle<()> {
    let listener = tokio::net::UnixListener::bind(path).expect("bind the socket");
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("a client arrived");
        agentd_test_support::serve_connection(stream, Default::default()).await;
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_comes_back_is_a_duck_again() {
    let dir = std::env::temp_dir().join(format!("agentd-reconnect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    let path = dir.join("duck.sock");

    let first = serve_one(&path).await;
    let duck = Duck::connect_unix(
        &path,
        DuckOptions {
            client: "agentd-reconnect".to_owned(),
            poll_interval: Duration::from_millis(40),
            ..DuckOptions::default()
        },
    )
    .await
    .expect("the first handshake");
    assert!(
        wait_for(&duck, Duration::from_secs(2), |_| true).await,
        "the first connection never delivered a frame"
    );
    assert!(!duck.is_closed(), "the first connection ended on its own");

    // The daemon goes away.
    first.abort();
    let began = Instant::now();
    while !duck.is_closed() && began.elapsed() < Duration::from_secs(2) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        duck.is_closed(),
        "the client did not notice the daemon leaving"
    );

    // A `robotd` that comes up where the last one was.
    let _ = std::fs::remove_file(&path);
    let second = serve_one(&path).await;

    let began = Instant::now();
    while duck.is_closed() && began.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!duck.is_closed(), "the client never reconnected");

    // Frames arrive on the same `watch` the panel has been reading all along.
    let before = duck.state().map(|state| state.t).unwrap_or(0.0);
    assert!(
        wait_for(&duck, Duration::from_secs(3), |state| state.t > before).await,
        "no frame arrived after the reconnect"
    );

    second.abort();
    let _ = std::fs::remove_dir_all(&dir);
}
