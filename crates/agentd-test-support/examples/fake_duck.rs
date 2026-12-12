//! A fake duck on a real socket, for playing with `agentd` without a robot or a VM.
//!
//! ```text
//! cargo run -p agentd-test-support --example fake_duck -- /tmp/duck.sock
//! cargo run -p agentd -- --socket /tmp/duck.sock observe
//! cargo run -p agentd -- --socket /tmp/duck.sock goto 1.0 0.0
//! ```
//!
//! It is the same fake the tests use, so anything that works here works in `crates/*/tests/`,
//! and the reverse. A unicycle tolerates any controller, so `goto` converging here proves the
//! plumbing — not that the duck walks straight.

use agentd_test_support::{FakeOptions, serve_unix};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/duck.sock".to_owned());

    let _control = serve_unix(&path, FakeOptions::default()).await?;
    println!("fake duck listening on {path}  (ctrl-c to stop)");

    tokio::signal::ctrl_c().await?;
    let _ = std::fs::remove_file(&path);
    Ok(())
}
