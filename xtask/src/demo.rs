//! A tour of the agent layer with no duck and no simulator.
//!
//! What this exercises: the real IPC client, the real guard chain, the real 20 Hz skill loop, and
//! the real answers a model would get. What it cannot exercise: walking. The daemon underneath is a
//! unicycle, so "reached" here proves the plumbing and nothing about physics.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::process;

pub fn run(root: &Path, keep: bool) -> Result<()> {
    let socket = std::env::temp_dir().join(format!("agentd-demo-{}.sock", std::process::id()));
    println!("== building");
    build(root, &["build", "-q", "-p", "agentd", "--features", "fake"])?;
    build(
        root,
        &[
            "build",
            "-q",
            "-p",
            "agentd-test-support",
            "--example",
            "fake_duck",
        ],
    )?;

    let fake = target(root).join("debug/examples/fake_duck");
    anyhow::ensure!(
        fake.is_file(),
        "no {} — the example did not build",
        fake.display()
    );
    let mut child = Command::new(&fake)
        .arg(&socket)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", fake.display()))?;
    // The fake writes its socket when it is ready, not when it is spawned.
    if !process::wait_for_socket(&socket) {
        let _ = child.kill();
        bail!("the fake daemon never came up");
    }

    let agentd = target(root).join("debug/agentd");

    if keep {
        println!();
        println!(
            "the fake daemon is up on {}; in another shell:",
            socket.display()
        );
        for line in [
            "observe",
            "goto 0.3 0.2",
            "act standup",
            "walk --vx 0.1 --seconds 1",
        ] {
            println!(
                "  {} --socket {} {line}",
                agentd.display(),
                socket.display()
            );
        }
        println!();
        println!("ctrl-c here to stop the daemon.");
        let _ = child.wait();
        let _ = std::fs::remove_file(&socket);
        return Ok(());
    }

    for (command, args) in [
        (
            "observe: what the robot is, in one read (it never moves anything)",
            ["observe"].as_slice(),
        ),
        (
            "where: the pose, and which frame it is in",
            ["where"].as_slice(),
        ),
        (
            "act: a skill the daemon publishes",
            ["act", "standup"].as_slice(),
        ),
        (
            "walk: a fixed velocity for one second, then a stop",
            ["walk", "--vx", "0.1", "--seconds", "1"].as_slice(),
        ),
        (
            "goto: closed loop to a point, at 20 Hz, with the guard chain in front of it",
            ["goto", "0.3", "0.2"].as_slice(),
        ),
        (
            "stop: does not go through the model, does not wait for anything",
            ["stop"].as_slice(),
        ),
    ] {
        println!();
        println!("== {command}");
        let status = Command::new(&agentd)
            .arg("--socket")
            .arg(&socket)
            .args(args)
            .status()?;
        anyhow::ensure!(status.success(), "agentd {args:?} failed");
    }

    println!();
    println!("== act: a skill it does not have — refused, with the list it does have");
    let status = Command::new(&agentd)
        .args([
            "--socket",
            &socket.display().to_string(),
            "act",
            "sit_toggle",
        ])
        .status()?;
    if !status.success() {
        println!("(refused, as it should be)");
    }

    println!();
    println!(
        "done. for real physics: cargo xtask sim up && target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock observe"
    );
    let _ = child.kill();
    let _ = std::fs::remove_file(&socket);
    Ok(())
}

fn target(root: &Path) -> PathBuf {
    std::env::var("CARGO_TARGET_DIR").map_or_else(|_| root.join("target"), PathBuf::from)
}

fn build(root: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("cargo")
        .args(args)
        .current_dir(root)
        .status()
        .with_context(|| format!("cargo {}", args.join(" ")))?;
    anyhow::ensure!(status.success(), "cargo {} failed", args.join(" "));
    Ok(())
}
