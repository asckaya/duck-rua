//! `agentd` — one binary, four faces, one set of skills underneath.
//!
//! ```text
//! agentd observe            what the robot is, in one read
//! agentd goto 1.2 0.3       walk there, closed loop, and report how it went
//! agentd stop               stop now
//! agentd serve --mcp        expose the same skills to a language model over MCP
//! agentd think --goal "…"   let the model drive, receding horizon
//! ```
//!
//! The faces exist because the same skills need to be reachable from a shell during bring-up,
//! from a model during normal operation, and from another process (a phone, the voice client,
//! a second duck) during integration. Putting the skills in a library and the faces in one
//! binary is what keeps them from drifting apart into three half-implementations.

mod cli;
mod commands;

use std::process::ExitCode;

use agentd_core::{Duck, DuckOptions, Observation, Voice};
use anyhow::Context;
use cli::{Cli, Command};

#[tokio::main]
async fn main() -> ExitCode {
    // Parsing before logging so `--help` and `--version` never emit a subscriber banner.
    let cli = Cli::parse_args();
    // A flag beats the environment, and the environment beats the default: the systemd unit sets
    // `RUST_LOG` and a person typing `--log debug` for one run should not edit it.
    let directive = cli
        .log
        .clone()
        .or_else(|| std::env::var("RUST_LOG").ok())
        .unwrap_or_else(|| "warn".to_owned());
    init_logging(&directive, cli.log_format);

    match run(cli).await {
        Ok(code) => code,
        Err(error) => {
            // `{:#}` prints the whole context chain on one line: a human reading a terminal
            // wants "connect to /run/robotd.sock: no such file", not four indented frames.
            eprintln!("agentd: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let socket = cli.socket_path();
    let tof = cli.tof_path();
    let map = cli.map_path();
    // Resolved once, so every face of the binary reads the same file.
    let file = settings_file(&cli);

    match cli.command {
        Command::Observe { json } => commands::observe(&socket, &tof, &map, json).await,

        Command::Goto { x, y, yaw, timeout } => {
            commands::goto(&socket, &tof, &map, x, y, yaw, timeout).await
        }

        Command::Step {
            forward,
            left,
            turn,
            timeout,
        } => commands::step(&socket, &tof, &map, forward, left, turn, timeout).await,

        Command::Walk {
            vx,
            vy,
            vyaw,
            seconds,
        } => commands::walk(&socket, &tof, &map, vx, vy, vyaw, seconds).await,

        Command::Where { frame } => commands::where_is(&socket, &tof, &map, frame.as_deref()).await,

        Command::Act { skill } => commands::act(&socket, &tof, &map, &skill).await,

        Command::Stop => commands::stop(&socket, &tof, &map).await,

        Command::Serve {
            mcp,
            web,
            addr,
            http,
            view,
        } => {
            commands::serve(
                &socket,
                &tof,
                &map,
                &file,
                view,
                commands::Faces {
                    mcp,
                    web,
                    addr,
                    http,
                },
            )
            .await
        }

        Command::Wake {
            wav,
            model,
            keywords,
            threshold,
            score,
            trace,
        } => {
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

        Command::Listen {
            model,
            keywords,
            vad,
            device,
            once,
            recording,
            panel,
            trace,
        } => {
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
                    commands::Listening {
                        model,
                        keywords,
                        vad,
                        device,
                        once,
                        recording,
                        panel,
                        trace,
                    },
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
    // Flattened into one message on purpose: `anyhow`'s alternate form walks the source chain,
    // and `io::Error` reprints its own text there, which turns one missing socket into the same
    // sentence twice.
    // One stable name for the command line, so that running `agentd step` twice in a row is one
    // driver arriving late rather than two drivers fighting: `robotd` is last-writer-wins, and a
    // process that exited half a second ago still owns the slot until the deadman clears it.
    let options = DuckOptions {
        client: "agentd-cli".to_owned(),
        // The command line opens the depth sensor on the same terms the server does, so a
        // one-shot `observe` can report what is in front and refuse to walk into it.
        tof: Some(agentd_core::Tof::open(tof)),
        map: Some(agentd_core::Map::open(map)),
        ..DuckOptions::default()
    };
    Duck::connect_unix(socket, options)
        .await
        .map_err(|error| anyhow::anyhow!("connect to {}: {error}", socket.display()))
}

/// The first `robot.state` frame.
///
/// Everything reports facts read from a frame, so there is no honest observation before one
/// arrives. Waiting with a bound beats inventing zeros: a caller that gets an error knows the
/// robot is unreachable, a caller that gets `x: 0.0` does not.
/// How long a command waits for the facts that arrive on the slow poll — policy state and the
/// skill table — before answering without them.
pub(crate) const PAYLOAD_PATIENCE: std::time::Duration = std::time::Duration::from_millis(2500);

pub(crate) async fn wait_for_first_frame(duck: &Duck) -> anyhow::Result<Observation> {
    let mut rx = duck.state_rx();
    let arrived = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        rx.wait_for(|state| state.is_some()),
    )
    .await
    .context("no robot.state frame within 2 s (is robotd running, and is a policy loaded?)")?;
    arrived.context("the state channel closed")?;
    drop(rx);

    // `robot.policies` is a separate round trip and races the first frame: on a real duck it
    // sometimes lost, which turned `homed: false` into `homed: unknown` and told the model to
    // wait out a rise nobody had commanded. A short bounded wait makes the answer real.
    let mut policies = duck.policies_rx();
    if policies.borrow().is_none() {
        let _ = tokio::time::timeout(PAYLOAD_PATIENCE, policies.wait_for(|p| p.is_some())).await;
    }
    drop(policies);

    // Voice is silent until a backend is configured, and saying so is more useful than
    // pretending the duck can talk.
    Observation::gather(duck, Voice::silent().capability())
        .context("gathered no observation from a frame that just arrived")
}

fn init_logging(directive: &str, format: crate::cli::LogFormat) {
    use std::io::IsTerminal;
    use tracing_subscriber::fmt;
    use tracing_subscriber::prelude::*;

    // `level` and `target=level,...` is exactly what `Targets` parses, and unlike the
    // `env-filter` feature it needs no regex engine: that feature is 230 KiB of DFA tables in
    // `.text`, plus the cost of building them, to compare a crate name against a prefix.
    let filter = directive
        .parse::<tracing_subscriber::filter::Targets>()
        .unwrap_or_else(|_| "info".parse().expect("`info` is a level"));
    // stderr, always: stdout belongs to the machine-readable answer. Colour only when a person
    // is reading it — a journal or a pipe gets plain text, and the JSON layer never colours.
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
                fmt::layer()
                    .json()
                    .with_timer(fmt::time::SystemTime)
                    .with_writer(std::io::stderr)
                    .with_filter(filter),
            )
            .try_init(),
    };
}

/// `~` is how a person writes a path in a settings file; the kernel is not a person.
#[cfg(feature = "wake")]
pub(crate) fn expand(path: &str) -> std::path::PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return std::path::Path::new(&home).join(rest);
    }
    std::path::PathBuf::from(path)
}

/// The file this run reads: what `--config` said, else the account's own.
///
/// Only the faces that read settings carry the crate that knows where they live. The walking
/// binary answers questions about the robot and never opens a file, so it gets an empty path
/// that nothing looks at.
#[cfg(any(
    feature = "web",
    feature = "think",
    feature = "wake",
    feature = "mcp",
    feature = "http"
))]
fn settings_file(cli: &Cli) -> std::path::PathBuf {
    agentd_config::resolve(cli.config.as_deref())
}

#[cfg(not(any(
    feature = "web",
    feature = "think",
    feature = "wake",
    feature = "mcp",
    feature = "http"
)))]
fn settings_file(_cli: &Cli) -> std::path::PathBuf {
    std::path::PathBuf::new()
}

/// The settings on disk, or the defaults with a note.
///
/// Unreadable settings are not fatal: a robot whose file got mangled should still be able to
/// walk, and the page is where such a thing gets fixed.
#[cfg(any(
    feature = "web",
    feature = "think",
    feature = "wake",
    feature = "mcp",
    feature = "http"
))]
pub(crate) fn settings(file: &std::path::Path) -> agentd_config::Config {
    agentd_config::Config::load(file).unwrap_or_else(|error| {
        eprintln!("agentd: {error} (using defaults)");
        agentd_config::Config::default()
    })
}
