//! The verbs that ask once and exit: one exchange with `robotd`, one answer on stdout.
//!
//! None of these holds a loop open, which is what makes `agentd stop` and `agentd observe`
//! usable from a script or a shell prompt during bring-up.

use std::process::ExitCode;

use anyhow::Context;
use duck_ipc_proto::MoveParams;

use crate::{PAYLOAD_PATIENCE, connect, wait_for_first_frame};

/// What the robot is right now: pose, pack, posture, driver, skills, and the gate.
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
        // A one-shot read subscribes only now, so it waits — but the frame rate is 15 Hz
        // and `tofd` is local, so the wait is one or two frames, not a timeout.
        if let Some(tof) = duck.tof() {
            print!(
                "{}",
                tof.summary(std::time::Duration::from_millis(400), observation.front_m)
                    .await
            );
        }
        if let Some(map) = duck.map() {
            print!(
                "{}",
                map.summary(std::time::Duration::from_millis(400)).await
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Walk to a point in the odometry frame and report how close it got.
pub(crate) async fn goto(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    x: f64,
    y: f64,
    yaw: Option<f64>,
    timeout: f64,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    // Before the first tick: a fresh process is a fresh connection, so `robot.policies` has not
    // answered yet and the gate would refuse for a reason the operator cannot see.
    wait_for_first_frame(&duck).await?;
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let law = agentd_core::motion::Law::for_mode(duck.mode_name().as_deref().unwrap_or("walk"));
    let report = agentd_core::motion::goto(&duck, x, y, yaw, timeout, law, &lease).await;
    println!("{}", serde_json::to_string_pretty(&report)?);
    // A failed walk is a failed command: a script that ignores the exit code should
    // still not believe the duck arrived.
    Ok(if report.reached() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Move relative to where the duck stands now: metres forward, metres left, radians to turn.
pub(crate) async fn step(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    forward: f64,
    left: f64,
    turn: f64,
    timeout: f64,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    wait_for_first_frame(&duck).await?;
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let law = agentd_core::motion::Law::for_mode(duck.mode_name().as_deref().unwrap_or("walk"));
    let report = agentd_core::motion::step(&duck, forward, left, turn, timeout, law, &lease).await;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(if report.reached() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Hold a twist for a fixed time, and report how far the body actually went.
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
    // Same ceiling the tool applies: the console is not a way to ask for 2 m/s.
    let (cmd, capped) = agentd_core::motion::cap(MoveParams { vx, vy, vyaw });
    if capped {
        eprintln!(
            "agentd: capped to vx {:.2} vy {:.2} vyaw {:.2}",
            cmd.vx, cmd.vy, cmd.vyaw
        );
    }
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let report = agentd_core::motion::move_for(
        &duck,
        cmd,
        std::time::Duration::from_secs_f64(seconds.clamp(0.1, 30.0)),
        &lease,
    )
    .await;
    println!("{}", serde_json::to_string_pretty(&report)?);
    // Used to be unconditional success, which made a short walk that ended against a
    // wall look like a short walk that ended where it was told.
    Ok(if report.reached() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Just the pose, and which frame it is in.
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
            Some(map) => match map.position(std::time::Duration::from_millis(800)).await {
                Ok(pose) => {
                    println!(
                        "frame map  x={:+.3} y={:+.3} yaw={:+.2} rad",
                        pose.x, pose.y, pose.yaw
                    );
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

/// Run a one-shot skill, by the name the daemon publishes.
pub(crate) async fn act(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    skill: &str,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    wait_for_first_frame(&duck).await?;

    let skills = duck.skills_settled(PAYLOAD_PATIENCE).await;
    if !skills.iter().any(|known| known == skill) {
        // Refused here rather than sent and rejected: the daemon's error for an unknown
        // skill is one line, and the useful part of the answer is the list.
        println!("no skill `{skill}`. this duck has: {}", skills.join(", "));
        return Ok(ExitCode::from(2));
    }

    let result = duck.do_skill(skill, None).await.context("robot.do")?;
    if !result.accepted {
        println!(
            "`{skill}` was refused: {}",
            result
                .reason
                .unwrap_or_else(|| "it did not say why".to_owned())
        );
        return Ok(ExitCode::from(2));
    }
    println!("ran `{skill}`");
    Ok(ExitCode::SUCCESS)
}

/// Stop now, without going through the agent loop.
pub(crate) async fn stop(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
) -> anyhow::Result<ExitCode> {
    let duck = connect(socket, tof, map).await?;
    duck.stop().context("robot.stop")?;
    Ok(ExitCode::SUCCESS)
}
