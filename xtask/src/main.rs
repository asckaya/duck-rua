//! The commands that are not about the duck.
//!
//! `just` is the short list a person types; this is where the logic lives, in the same language
//! and under the same toolchain as the thing it is building. Nothing here needs bash.

use anyhow::Result;
use clap::Parser;

mod demo;
mod deploy;
mod docs;
mod process;
mod service;
mod sim;
mod sync_proto;
mod try_duck;
mod wake_test;

#[derive(Parser)]
#[command(
    name = "xtask",
    about = "Repository chores, in the repository's own language"
)]
enum Task {
    /// Documentation hygiene: links, anchors, reachability from the indexes.
    Docs,
    /// One duck, simulated: MuJoCo on one side, the real `robotd` on the other.
    Sim(sim::Sim),
    /// A tour of the agent layer, against the fake daemon: no duck, no simulator.
    Demo {
        /// Leave the fake daemon up and print the commands to poke it.
        #[arg(long)]
        keep: bool,
    },
    /// Re-copy `vendor/duck-ipc-proto` from the upstream checkout at its pinned commit.
    SyncProto,
    /// The whole thing, once: simulated duck, panel, and the ears if you ask for them.
    Try(try_duck::Try),
    /// Does the wake word hear the wake word — and nothing else?
    WakeTest(wake_test::WakeTest),
    /// The duck's systemd user unit: install, restart, status, logs, stop, uninstall.
    Service(service::Service),
    /// Build for the duck, check what is already there, and copy the binary and the settings on.
    Deploy(deploy::Deploy),
}

fn main() {
    // One line per problem: `anyhow`'s chain is for a stack trace, and this is a command a person
    // typed.
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = repository_root()?;
    match Task::parse() {
        Task::Docs => docs::check(&root),
        Task::Sim(sim) => sim::run(&root, sim),
        Task::Demo { keep } => demo::run(&root, keep),
        Task::SyncProto => sync_proto::run(&root),
        Task::Try(options) => try_duck::run(&root, options),
        Task::WakeTest(options) => wake_test::run(&root, options),
        Task::Service(options) => service::run(&root, options),
        Task::Deploy(options) => deploy::run(&root, options),
    }
}

/// `cargo xtask` runs with the workspace root as the working directory, but a binary called by
/// hand may not; the `Cargo.toml` above this crate is what both agree on.
fn repository_root() -> Result<std::path::PathBuf> {
    let mut directory = std::env::current_dir()?;
    loop {
        if directory.join("Cargo.toml").exists() && directory.join("xtask").is_dir() {
            return Ok(directory);
        }
        anyhow::ensure!(directory.pop(), "not inside the agentd workspace");
    }
}
