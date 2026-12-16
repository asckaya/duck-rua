use std::process::ExitCode;

use agentd_core::Voice;

use crate::{connect, settings, wait_for_first_frame};

pub(crate) async fn think(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    file: &std::path::Path,
    goal: &str,
    base: Option<String>,
    model: Option<String>,
) -> anyhow::Result<ExitCode> {
    use std::sync::Arc;

    let config = settings(file);
    let llm = agentd_mcp::think::Llm::from_config(&config, base, model)
        .map_err(|error| anyhow::anyhow!("{error}"))?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no model: put `base` and `model` under [llm] in {}, or pass --base and --model",
                file.display()
            )
        })?;
    println!("thinking with {}", llm.describe());
    let soul = agentd_config::load_soul(file).map_err(|error| anyhow::anyhow!(error))?;

    let duck = connect(socket, tof, map).await?;
    wait_for_first_frame(&duck).await?;
    let tools = Arc::new(agentd_mcp::tools::Tools::new(
        duck,
        Voice::silent(),
        agentd_mcp::vision::eyes(&config.camera.url, config.camera.width, config.camera.degrade),
        agentd_core::Tof::open(tof),
    ));

    let mut brain = agentd_mcp::think::Brain::new(llm, tools, soul.as_deref());
    brain.ask_with(goal, |event| println!("{}", agentd_mcp::think::render(&event))).await;
    Ok(ExitCode::SUCCESS)
}
