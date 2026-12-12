//! A fake `robotd` on a real socket, for deployment tests on a machine with no duck.
//!
//! Built only with `--features fake`. It is the same fake the integration tests use
//! (`agentd-test-support`), so a bug in it shows up in tests before it can hide a bug in `agentd`:
//! the deployment tier is checking systemd, users and paths, not protocol.
//!
//! ```text
//! fake-robotd /tmp/robotd.sock      # then: agentd --socket /tmp/robotd.sock observe
//! ```

use agentd_test_support::{FakeOptions, serve_unix};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A bare `--` arrives when the binary is started through `cargo run -- ...`, and taking it as
    // a path produces a socket called "--" in whatever directory you are standing in.
    let path = std::env::args()
        .skip(1)
        .find(|arg| !arg.starts_with("--"))
        .unwrap_or_else(|| "/tmp/robotd.sock".to_owned());

    let _control = serve_unix(&path, FakeOptions::default()).await?;
    eprintln!("fake robotd listening on {path}");

    tokio::signal::ctrl_c().await?;
    let _ = std::fs::remove_file(&path);
    Ok(())
}
