mod cli;
mod commands;
mod logging;
use agentd_core::{Duck, DuckOptions, Observation, Voice};
use anyhow::Context;
use cli::{Cli, Command};
use std::process::ExitCode;
#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse_args();
    let directive = cli.log.clone().or_else(|| std::env::var("RUST_LOG").ok()).unwrap_or_else(|| "info".to_owned());
    if let Err(error) = logging::init(&directive, cli.log_format, cli.log_file.as_deref()) {
        eprintln!("agentd: {error}");
        return ExitCode::FAILURE;
    }
    tracing::debug!(filter = %directive, format = ?cli.log_format, "logging ready");
    match run(cli).await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("agentd: {error:#}");
            ExitCode::FAILURE
        }
    }
}
async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let (socket, tof, map, file) = (cli.socket_path(), cli.tof_path(), cli.map_path(), settings_file(&cli));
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
            #[cfg(not(feature = "wake"))]
            {
                let _ = (&wav, &model, &keywords, &threshold, &score, &trace);
                anyhow::bail!("this binary was built without the `wake` feature; build with `--features wake`")
            }
            #[cfg(feature = "wake")]
            {
                commands::wake(&file, &wav, model, keywords, threshold, score, trace)
            }
        }
        Command::Listen { model, keywords, vad, device, once, recording, panel, trace } => {
            #[cfg(not(feature = "wake"))]
            {
                let _ = (&model, &keywords, &vad, &device, &once, &recording, &panel, &trace);
                anyhow::bail!("this binary was built without the `wake` feature; build with `--features wake`")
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
            #[cfg(not(feature = "think"))]
            {
                let _ = (&goal, &base, &model);
                anyhow::bail!("this binary was built without the `think` feature; build with `--features think`")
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
    Duck::connect_unix(socket, options).await.map_err(|e| anyhow::anyhow!("connect to {}: {e}", socket.display()))
}
pub(crate) const PAYLOAD_PATIENCE: std::time::Duration = std::time::Duration::from_millis(2500);
pub(crate) async fn wait_for_first_frame(duck: &Duck) -> anyhow::Result<Observation> {
    let mut rx = duck.state_rx();
    let arrived = tokio::time::timeout(std::time::Duration::from_secs(2), rx.wait_for(|s| s.is_some()))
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
pub(crate) fn settings(file: &std::path::Path) -> anyhow::Result<agentd_config::Config> {
    agentd_config::Config::load(file).map_err(anyhow::Error::msg)
}
