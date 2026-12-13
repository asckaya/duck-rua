mod cli;
mod commands;

use std::process::ExitCode;

use agentd_core::{Duck, DuckOptions, Observation, Voice};
use anyhow::Context;
use cli::{Cli, Command};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse_args();
    let directive = cli.log.clone().or_else(|| std::env::var("RUST_LOG").ok()).unwrap_or_else(|| "warn".to_owned());
    init_logging(&directive, cli.log_format);

    match run(cli).await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("agentd: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let socket = cli.socket_path();
    let tof = cli.tof_path();
    let map = cli.map_path();
    let file = settings_file(&cli);

    match cli.command {
        Command::Observe { json } => commands::observe(&socket, &tof, &map, json).await,

        Command::Goto { x, y, yaw, timeout } => commands::goto(&socket, &tof, &map, x, y, yaw, timeout).await,

        Command::Step { forward, left, turn, timeout } => {
            commands::step(&socket, &tof, &map, forward, left, turn, timeout).await
        }

        Command::Walk { vx, vy, vyaw, seconds } => commands::walk(&socket, &tof, &map, vx, vy, vyaw, seconds).await,

        Command::Where { frame } => commands::where_is(&socket, &tof, &map, frame.as_deref()).await,

        Command::Act { skill } => commands::act(&socket, &tof, &map, &skill).await,

        Command::Stop => commands::stop(&socket, &tof, &map).await,

        Command::Serve { mcp, web, addr, http, view } => {
            commands::serve(
                &socket,
                &tof,
                &map,
                &file,
                view,
                &cli.tools,
                cli.brief_tools,
                commands::Faces { mcp, web, addr, http },
            )
            .await
        }

        Command::Wake { wav, model, keywords, threshold, score, trace } => {
            let _ = (&wav, &model, &keywords, &threshold, &score);
            let _ = trace;
            #[cfg(not(feature = "wake"))]
            {
                anyhow::bail!(
                    "this binary was built without the `wake` feature; \
                     `cargo build -p agentd --features wake` has the ears"
                )
            }
            #[cfg(feature = "wake")]
            {
                commands::wake(&file, &wav, model, keywords, threshold, score, trace)
            }
        }

        Command::Listen { model, keywords, vad, device, once, recording, panel, trace } => {
            let _ = (&model, &keywords, &vad, &device, &once, &recording, &panel);
            let _ = trace;
            #[cfg(not(feature = "wake"))]
            {
                anyhow::bail!(
                    "this binary was built without the `wake` feature; \
                     `cargo build -p agentd --features wake` has the ears"
                )
            }
            #[cfg(feature = "wake")]
            {
                commands::listen(
                    &socket,
                    &tof,
                    &map,
                    &file,
                    commands::Listening { model, keywords, vad, device, once, recording, panel, trace },
                )
                .await
            }
        }

        Command::Think { goal, base, model } => {
            let _ = (&goal, &base, &model);
            #[cfg(not(feature = "think"))]
            {
                anyhow::bail!(
                    "this binary was built without the `think` feature; \
                     `cargo build -p agentd --features think` has the built-in loop"
                )
            }
            #[cfg(feature = "think")]
            {
                commands::think(&socket, &tof, &map, &file, &goal, base, model).await
            }
        }
    }
}

pub(crate) async fn connect(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
) -> anyhow::Result<Duck> {
    let options = DuckOptions {
        client: "agentd-cli".to_owned(),
        tof: Some(agentd_core::Tof::open(tof)),
        map: Some(agentd_core::Map::open(map)),
        ..DuckOptions::default()
    };
    Duck::connect_unix(socket, options)
        .await
        .map_err(|error| anyhow::anyhow!("connect to {}: {error}", socket.display()))
}

pub(crate) const PAYLOAD_PATIENCE: std::time::Duration = std::time::Duration::from_millis(2500);

pub(crate) async fn wait_for_first_frame(duck: &Duck) -> anyhow::Result<Observation> {
    let mut rx = duck.state_rx();
    let arrived = tokio::time::timeout(std::time::Duration::from_secs(2), rx.wait_for(|state| state.is_some()))
        .await
        .context("no robot.state frame within 2 s (is robotd running, and is a policy loaded?)")?;
    arrived.context("the state channel closed")?;
    drop(rx);

    let mut policies = duck.policies_rx();
    if policies.borrow().is_none() {
        let _ = tokio::time::timeout(PAYLOAD_PATIENCE, policies.wait_for(|p| p.is_some())).await;
    }
    drop(policies);

    Observation::gather(duck, Voice::silent().capability())
        .context("gathered no observation from a frame that just arrived")
}

fn init_logging(directive: &str, format: crate::cli::LogFormat) {
    use std::io::IsTerminal;
    use tracing_subscriber::fmt;
    use tracing_subscriber::prelude::*;

    let filter = directive
        .parse::<tracing_subscriber::filter::Targets>()
        .unwrap_or_else(|_| "info".parse().expect("`info` is a level"));
    let teletype = std::io::stderr().is_terminal();
    let _ = match format {
        crate::cli::LogFormat::Text => tracing_subscriber::registry()
            .with(
                fmt::layer()
                    .with_target(true)
                    .with_ansi(teletype)
                    .with_timer(fmt::time::SystemTime)
                    .with_writer(std::io::stderr)
                    .with_filter(filter),
            )
            .try_init(),
        crate::cli::LogFormat::Json => tracing_subscriber::registry()
            .with(
                fmt::layer().json().with_timer(fmt::time::SystemTime).with_writer(std::io::stderr).with_filter(filter),
            )
            .try_init(),
    };
}

#[cfg(feature = "wake")]
pub(crate) fn expand(path: &str) -> std::path::PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return std::path::Path::new(&home).join(rest);
    }
    std::path::PathBuf::from(path)
}

#[cfg(any(feature = "web", feature = "think", feature = "wake", feature = "mcp", feature = "http"))]
fn settings_file(cli: &Cli) -> std::path::PathBuf {
    agentd_config::resolve(cli.config.as_deref())
}

#[cfg(not(any(feature = "web", feature = "think", feature = "wake", feature = "mcp", feature = "http")))]
fn settings_file(_cli: &Cli) -> std::path::PathBuf {
    std::path::PathBuf::new()
}

#[cfg(any(feature = "web", feature = "think", feature = "wake", feature = "mcp", feature = "http"))]
pub(crate) fn settings(file: &std::path::Path) -> agentd_config::Config {
    agentd_config::Config::load(file).unwrap_or_else(|error| {
        eprintln!("agentd: {error} (using defaults)");
        agentd_config::Config::default()
    })
}
