//! The commands that are not about the duck.
//!
//! `just` is the short list a person types; this is where the logic lives, in the same language
//! and under the same toolchain as the thing it is building. Nothing here needs bash.

use anyhow::Result;
use clap::Parser;

mod docs;

#[derive(Parser)]
#[command(
    name = "xtask",
    about = "Repository chores, in the repository's own language"
)]
enum Task {
    /// Documentation hygiene: links, anchors, reachability from the indexes.
    Docs,
}

fn main() -> Result<()> {
    let root = repository_root()?;
    match Task::parse() {
        Task::Docs => docs::check(&root),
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
