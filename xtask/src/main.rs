use anyhow::Result;
use clap::Parser;

mod demo;
mod deploy;
mod docs;
mod process;
mod service;
mod sim;
mod try_duck;
mod wake_test;

#[derive(Parser)]
#[command(name = "xtask", about = "Repository chores, in the repository's own language")]
enum Task {
    Docs,
    Sim(sim::Sim),
    Demo {
        #[arg(long)]
        keep: bool,
    },
    Try(try_duck::Try),
    WakeTest(wake_test::WakeTest),
    Service(service::Service),
    Deploy(deploy::Deploy),
}

fn main() {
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
        Task::Try(options) => try_duck::run(&root, options),
        Task::WakeTest(options) => wake_test::run(&root, options),
        Task::Service(options) => service::run(&root, options),
        Task::Deploy(options) => deploy::run(&root, options),
    }
}

fn repository_root() -> Result<std::path::PathBuf> {
    let mut directory = std::env::current_dir()?;
    loop {
        if directory.join("Cargo.toml").exists() && directory.join("xtask").is_dir() {
            return Ok(directory);
        }
        anyhow::ensure!(directory.pop(), "not inside the agentd workspace");
    }
}
