//! `serve`: the same tools, handed to somebody else — stdio, HTTP, or the panel.
//!
//! Which transports exist is a build-time fact, so every negotiation below has a `cfg` branch
//! that says plainly what this binary was built without.

use std::process::ExitCode;

#[cfg(any(feature = "web", feature = "mcp", feature = "http"))]
use agentd_core::Voice;
#[cfg(any(feature = "web", feature = "http"))]
use anyhow::Context;

#[cfg(any(feature = "web", feature = "mcp", feature = "http"))]
use crate::connect;
#[cfg(feature = "mcp")]
use crate::wait_for_first_frame;

/// Which faces of the binary this run opens, and where.
pub(crate) struct Faces {
    pub mcp: bool,
    pub web: bool,
    pub addr: String,
    pub http: Option<String>,
}

pub(crate) async fn serve(
    socket: &std::path::Path,
    tof: &std::path::Path,
    #[cfg_attr(
        not(any(feature = "mcp", feature = "web", feature = "http")),
        allow(unused_variables)
    )]
    map: &std::path::Path,
    file: &std::path::Path,
    view: Option<String>,
    faces: Faces,
) -> anyhow::Result<ExitCode> {
    // Two builds of one binary: the walking one is pure Rust and cross-compiles with
    // nothing but `rustup target add`, the serving one carries `reqwest` and `image` and
    // needs a C compiler for its TLS provider. Saying which build this is beats a
    // confusing failure deep in the transport.
    let Faces {
        mcp,
        web,
        addr,
        http,
    } = faces;
    let _ = (socket, tof, file, &view, mcp, web, &addr, &http);

    #[cfg(feature = "web")]
    if web {
        // Together they share one listener: a person with a browser and a model with a
        // URL then have one address to remember and one port to open.
        if let Some(asked) = http.as_deref()
            && asked != addr
        {
            eprintln!(
                "agentd: `--http {asked}` folded into `--addr {addr}`; the panel and the \
                 tools share one port"
            );
        }
        return serve_web(socket, tof, map, file, view, &addr, http.is_some()).await;
    }

    #[cfg(not(feature = "web"))]
    if web {
        anyhow::bail!(
            "this binary was built without the `web` feature; \
             `cargo build -p agentd --features web` has the panel"
        )
    }

    #[cfg(feature = "http")]
    if let Some(http_addr) = http.clone() {
        return serve_http(socket, tof, map, file, &http_addr).await;
    }

    #[cfg(not(feature = "http"))]
    if http.is_some() {
        anyhow::bail!(
            "this binary was built without the `http` feature; \
             `cargo build -p agentd --features http` serves the tools over HTTP"
        )
    }

    #[cfg(not(feature = "mcp"))]
    {
        if mcp {
            anyhow::bail!(
                "this binary was built without the `mcp` feature; \
                 `cargo build -p agentd --features mcp` (or `--features mcp,fake`) has it"
            )
        }
        anyhow::bail!("nothing to serve: build with `--features mcp` or `--features web`")
    }

    #[cfg(feature = "mcp")]
    {
        if !mcp {
            anyhow::bail!("pick a transport: `serve --mcp` is the one that exists");
        }

        let duck = connect(socket, tof, map).await?;
        // Publish nothing before there is a robot behind it. A model that connects to
        // a server whose `observe` fails learns to distrust the tools, which is a
        // harder habit to undo than a slow start.
        let observation = wait_for_first_frame(&duck).await?;
        tracing::info!(
            frame = %observation.frame,
            policy = %observation.policy,
            skills = observation.skills.len(),
            "serving tools on stdio"
        );

        // The ears and the mouth come from the same file the panel writes, so a
        // client that asks `observe` whether this duck can hear is told the truth
        // instead of "no" — which is a lie once someone configured an endpoint.
        let config = crate::settings(file);
        let tools = std::sync::Arc::new(agentd_mcp::tools::Tools::new(
            duck,
            voice_from(&config),
            agentd_mcp::vision::eyes(
                &config.camera.url,
                config.camera.width,
                config.camera.degrade,
            ),
            agentd_core::Tof::open(tof),
        ));
        agentd_mcp::server::AgentdServer::new(tools)
            .serve_stdio()
            .await
            // rmcp hands back a boxed error, which `anyhow` cannot wrap by itself.
            .map_err(|error| anyhow::anyhow!("the MCP server stopped: {error}"))?;
        Ok(ExitCode::SUCCESS)
    }
}

/// The panel: one page, the camera, a chat box, and the duck's own skill buttons.
///
/// It starts even when there is no model configured — a person still wants to see the picture
/// and press STOP. The page says which parts are missing rather than the process refusing to
/// come up and leaving `/api/status` to explain it from the grave.
#[cfg(feature = "web")]
async fn serve_web(
    socket: &std::path::Path,
    tof: &std::path::Path,
    #[cfg_attr(
        not(any(feature = "mcp", feature = "web", feature = "http")),
        allow(unused_variables)
    )]
    map: &std::path::Path,
    file: &std::path::Path,
    view: Option<String>,
    addr: &str,
    mount_mcp: bool,
) -> anyhow::Result<ExitCode> {
    use std::net::SocketAddr;
    use std::sync::Arc;

    let addr: SocketAddr = addr
        .parse()
        .with_context(|| format!("--addr `{addr}` is not host:port"))?;

    // No waiting for a first frame here: the listener is more useful than the preview. Every
    // tool warms itself, so the panel comes up on an address the moment the socket is open, and
    // a duck that is still booting shows up in the page as `no frames yet` instead of as a
    // connection that never got made. `systemd` restarting this every two seconds because the
    // robot was slow is worse than a page that says so.
    let duck = connect(socket, tof, map).await?;

    // A missing file is a robot nobody has configured yet, which is a working state — the page
    // is where that gets fixed.
    let mut config = crate::settings(file);
    if let Some(host) = view {
        // The simulator's view port moves with the simulator's settings, so a run can name it
        // without editing anybody's file.
        config.view.host = host;
    }

    // The camera and the model come from the saved settings, not from the environment: the panel
    // is where a person changes them, and a page that says one thing while the server does
    // another is worse than no page.
    let tools = Arc::new(agentd_mcp::tools::Tools::new(
        duck,
        Voice::silent(),
        agentd_panel::camera_from(&config.camera),
        agentd_core::Tof::open(tof),
    ));

    agentd_panel::serve(tools, config, file.to_path_buf(), addr, mount_mcp)
        .await
        .context("the panel stopped")?;
    Ok(ExitCode::SUCCESS)
}

/// The tools on a URL, with no page in front of them.
#[cfg(feature = "http")]
async fn serve_http(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    file: &std::path::Path,
    addr: &str,
) -> anyhow::Result<ExitCode> {
    use std::net::SocketAddr;
    use std::sync::Arc;

    let addr: SocketAddr = addr
        .parse()
        .with_context(|| format!("--http `{addr}` is not host:port"))?;

    // `wait_for_first_frame` is not here on purpose: an address that answers is worth more than
    // one that is correct a few seconds earlier.
    let duck = connect(socket, tof, map).await?;

    let config = crate::settings(file);
    let tools = Arc::new(agentd_mcp::tools::Tools::new(
        duck,
        voice_from(&config),
        agentd_mcp::vision::eyes(
            &config.camera.url,
            config.camera.width,
            config.camera.degrade,
        ),
        agentd_core::Tof::open(tof),
    ));
    agentd_mcp::server::serve_http(tools, &config.panel.hosts, addr)
        .await
        .context("the tools stopped")?;
    Ok(ExitCode::SUCCESS)
}

/// The configured ears and mouth, or silence if nobody has configured any.
///
/// Failure to read the file is not fatal here: a robot whose settings are unreadable should
/// still be able to walk, and the page is where such a thing gets fixed.
#[cfg(any(feature = "mcp", feature = "http"))]
fn voice_from(config: &agentd_config::Config) -> Voice {
    agentd_mcp::speech::from_config(config)
}
