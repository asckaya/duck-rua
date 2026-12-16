use crate::{PAYLOAD_PATIENCE, connect, wait_for_first_frame};
use agentd_core::{Duck, Resource, motion};
use anyhow::Context;
use duck_ipc_proto::MoveParams;
use std::process::ExitCode;
use std::time::Duration;
async fn ready(socket: &std::path::Path, tof: &std::path::Path, map: &std::path::Path) -> anyhow::Result<Duck> {
    let duck = connect(socket, tof, map).await?;
    wait_for_first_frame(&duck).await?;
    Ok(duck)
}
fn exit(report: &motion::Report) -> ExitCode {
    if report.reached() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
fn print(report: &motion::Report) -> anyhow::Result<ExitCode> {
    println!("{}", serde_json::to_string_pretty(report)?);
    Ok(exit(report))
}
fn law(duck: &Duck) -> motion::Law {
    motion::Law::for_mode(duck.mode_name().as_deref().unwrap_or("walk"))
}
pub(crate) async fn observe(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    json: bool,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    let observation = wait_for_first_frame(&duck).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&observation)?);
    } else {
        print!("{}", observation.summary());
        if let Some(tof) = duck.tof() {
            print!("{}", tof.summary(Duration::from_millis(400), observation.front_m).await);
        }
        if let Some(map) = duck.map() {
            print!("{}", map.summary(Duration::from_millis(400)).await);
        }
    }
    Ok(ExitCode::SUCCESS)
}
pub(crate) async fn goto(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    x: f64,
    y: f64,
    yaw: Option<f64>,
    timeout: f64,
) -> anyhow::Result<ExitCode> {
    let duck = ready(socket, tof, map).await?;
    let lease = Resource::new().claim().await;
    print(&motion::goto(&duck, x, y, yaw, timeout, law(&duck), &lease).await)
}
pub(crate) async fn step(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    forward: f64,
    left: f64,
    turn: f64,
    timeout: f64,
) -> anyhow::Result<ExitCode> {
    let duck = ready(socket, tof, map).await?;
    let lease = Resource::new().claim().await;
    print(&motion::step(&duck, forward, left, turn, timeout, law(&duck), &lease).await)
}
pub(crate) async fn walk(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    vx: f64,
    vy: f64,
    vyaw: f64,
    seconds: f64,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    let (cmd, capped) = motion::cap(MoveParams { vx, vy, vyaw });
    if capped {
        eprintln!("agentd: capped to vx {:.2} vy {:.2} vyaw {:.2}", cmd.vx, cmd.vy, cmd.vyaw);
    }
    let lease = Resource::new().claim().await;
    print(&motion::move_for(&duck, cmd, Duration::from_secs_f64(seconds.clamp(0.1, 30.0)), &lease).await)
}
pub(crate) async fn where_is(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    frame: Option<&str>,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    match frame {
        Some("map") => match duck.map() {
            None => {
                println!("this robot has no mapd: only `odom`");
                Ok(ExitCode::from(2))
            }
            Some(map) => match map.position(Duration::from_millis(800)).await {
                Ok(p) => {
                    println!("frame map  x={:+.3} y={:+.3} yaw={:+.2} rad", p.x, p.y, p.yaw);
                    Ok(ExitCode::SUCCESS)
                }
                Err(why) => {
                    println!("{why}");
                    Ok(ExitCode::from(2))
                }
            },
        },
        Some(other) if other != "odom" => {
            println!("no frame `{other}`. The two are: odom, map");
            Ok(ExitCode::from(2))
        }
        _ => {
            let observation = wait_for_first_frame(&duck).await?;
            println!("{}", observation.where_line());
            Ok(ExitCode::SUCCESS)
        }
    }
}
pub(crate) async fn act(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    skill: &str,
) -> anyhow::Result<ExitCode> {
    let duck = ready(socket, tof, map).await?;
    let skills = duck.skills_settled(PAYLOAD_PATIENCE).await;
    if !skills.iter().any(|known| known == skill) {
        println!("no skill `{skill}`. this duck has: {}", skills.join(", "));
        return Ok(ExitCode::from(2));
    }
    let result = duck.do_skill(skill, None).await.context("robot.do")?;
    if !result.accepted {
        println!("`{skill}` was refused: {}", result.reason.unwrap_or_else(|| "it did not say why".to_owned()));
        return Ok(ExitCode::from(2));
    }
    println!("ran `{skill}`");
    Ok(ExitCode::SUCCESS)
}
pub(crate) async fn stop(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    duck.stop().context("robot.stop")?;
    Ok(ExitCode::SUCCESS)
}
