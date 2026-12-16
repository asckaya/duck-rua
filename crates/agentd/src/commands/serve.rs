#[cfg(any(feature = "web", feature = "mcp", feature = "http"))]
use crate::connect;
#[cfg(feature = "mcp")]
use crate::wait_for_first_frame;
#[cfg(any(feature = "web", feature = "mcp", feature = "http"))]
use agentd_core::Voice;
#[cfg(any(feature = "web", feature = "http"))]
use anyhow::Context;
use std::process::ExitCode;
pub(crate) struct Faces {
    pub mcp: bool,
    pub web: bool,
    pub addr: String,
    pub http: Option<String>,
}
#[allow(clippy::too_many_arguments)]
pub(crate) async fn serve(
    socket: &std::path::Path,
    tof: &std::path::Path,
    #[cfg_attr(not(any(feature = "mcp", feature = "web", feature = "http")), allow(unused_variables))]
    map: &std::path::Path,
    file: &std::path::Path,
    view: Option<String>,
    tools: &str,
    #[cfg_attr(not(feature = "mcp"), allow(unused_variables))] brief: bool,
    faces: Faces,
) -> anyhow::Result<ExitCode> {
    let Faces { mcp, web, addr, http } = faces;
    #[cfg(any(feature = "mcp", feature = "http", feature = "web"))]
    let enabled = agentd_mcp::catalog::select(tools).map_err(anyhow::Error::msg)?;
    #[cfg(not(any(feature = "mcp", feature = "http", feature = "web")))]
    let _ = tools;
    let _ = (socket, tof, file, &view, mcp, web, &addr, &http);
    #[cfg(feature = "web")]
    if web {
        if let Some(asked) = http.as_deref()
            && asked != addr
        {
            eprintln!("agentd: `--http {asked}` folded into `--addr {addr}`; the panel and the tools share one port");
        }
        return serve_web(socket, tof, map, file, view, &addr, http.is_some(), enabled, brief).await;
    }
    #[cfg(not(feature = "web"))]
    if web {
        anyhow::bail!(
            "this binary was built without the `web` feature; `cargo build -p agentd --features web` has the panel"
        )
    }
    #[cfg(feature = "http")]
    if let Some(http_addr) = http.clone() {
        return serve_http(socket, tof, map, file, &http_addr, &enabled, brief).await;
    }
    #[cfg(not(feature = "http"))]
    if http.is_some() {
        anyhow::bail!(
            "this binary was built without the `http` feature; `cargo build -p agentd --features http` serves the tools over HTTP"
        )
    }
    #[cfg(not(feature = "mcp"))]
    {
        if mcp {
            anyhow::bail!(
                "this binary was built without the `mcp` feature; `cargo build -p agentd --features mcp` (or `--features mcp,fake`) has it"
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
        let observation = wait_for_first_frame(&duck).await?;
        tracing::info!(frame = %observation.frame, policy = %observation.policy, skills = observation.skills.len(), "serving tools on stdio");
        let config = crate::settings(file)?;
        let tools = build_tools(
            duck,
            voice_from(&config),
            agentd_mcp::vision::eyes(&config.camera.url, config.camera.width, config.camera.degrade),
            tof,
        );
        agentd_mcp::server::AgentdServer::new(tools)
            .with_tools(enabled)
            .with_brief(brief)
            .serve_stdio()
            .await
            .map_err(|error| anyhow::anyhow!("the MCP server stopped: {error}"))?;
        Ok(ExitCode::SUCCESS)
    }
}
#[cfg(any(feature = "mcp", feature = "web", feature = "http"))]
fn build_tools(
    duck: agentd_core::Duck,
    voice: Voice,
    camera: Option<std::sync::Arc<dyn agentd_mcp::vision::Eyeball>>,
    tof: &std::path::Path,
) -> std::sync::Arc<agentd_mcp::tools::Tools> {
    std::sync::Arc::new(agentd_mcp::tools::Tools::new(duck, voice, camera, agentd_core::Tof::open(tof)))
}
#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
async fn serve_web(
    socket: &std::path::Path,
    tof: &std::path::Path,
    #[cfg_attr(not(any(feature = "mcp", feature = "web", feature = "http")), allow(unused_variables))]
    map: &std::path::Path,
    file: &std::path::Path,
    view: Option<String>,
    addr: &str,
    mount_mcp: bool,
    enabled: Vec<&'static str>,
    brief: bool,
) -> anyhow::Result<ExitCode> {
    use std::net::SocketAddr;
    let addr: SocketAddr = addr.parse().with_context(|| format!("--addr `{addr}` is not host:port"))?;
    let duck = connect(socket, tof, map).await?;
    let mut config = crate::settings(file)?;
    if let Some(host) = view {
        config.view.host = host;
    }
    let tools = build_tools(duck, Voice::silent(), agentd_panel::camera_from(&config.camera), tof);
    tracing::info!(%addr, mount_mcp, "serving the panel");
    agentd_panel::serve(tools, config, file.to_path_buf(), addr, mount_mcp, enabled, brief)
        .await
        .context("the panel stopped")?;
    Ok(ExitCode::SUCCESS)
}
#[cfg(feature = "http")]
async fn serve_http(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    file: &std::path::Path,
    addr: &str,
    enabled: &[&'static str],
    brief: bool,
) -> anyhow::Result<ExitCode> {
    use std::net::SocketAddr;
    let addr: SocketAddr = addr.parse().with_context(|| format!("--http `{addr}` is not host:port"))?;
    let duck = connect(socket, tof, map).await?;
    let config = crate::settings(file)?;
    let tools = build_tools(
        duck,
        voice_from(&config),
        agentd_mcp::vision::eyes(&config.camera.url, config.camera.width, config.camera.degrade),
        tof,
    );
    tracing::info!(%addr, "serving MCP over HTTP");
    agentd_mcp::server::serve_http_with(tools, &config.panel.hosts, addr, enabled.to_vec(), brief)
        .await
        .context("the tools stopped")?;
    Ok(ExitCode::SUCCESS)
}
#[cfg(any(feature = "mcp", feature = "http"))]
fn voice_from(config: &agentd_config::Config) -> Voice {
    agentd_mcp::speech::from_config(config)
}
