//! `agentd-fake`: the level-1 fake duck as a process, for loops that need many episodes.
//!
//! The same `serve_unix` the tests use, plus a fake `mapd` beside each duck, so an RL harness can
//! start sixteen of them and get sixteen independent worlds on one laptop. There is no physics
//! here on purpose: a unicycle integrates exactly, so the tool surface — guards, jobs, refusals,
//! the map frame — is what a policy is trained against, and MuJoCo stays for evaluation.
//!
//! `--speed` compresses simulated seconds into wall-clock seconds. A plant with no physics has
//! nothing to get wrong when time is compressed; a real duck is another matter, and the flag is
//! not a claim about it.

use std::path::PathBuf;

use clap::Parser;
use serde_json::json;

#[derive(Debug, Parser)]
#[command(name = "agentd-fake", version, about)]
struct Args {
    /// Where the instance directories and the manifest are written.
    #[arg(long, value_name = "DIR")]
    dir: PathBuf,
    /// How many independent ducks to serve, each on its own socket under `<dir>/<index>/`.
    #[arg(long, default_value_t = 1, value_name = "N")]
    instances: usize,
    /// Simulated seconds per wall-clock second. `1.0` is real time; `20.0` is a training episode.
    #[arg(long, default_value_t = 1.0, value_name = "FACTOR")]
    speed: f64,
    /// Start seated, the way a duck that has not stood up does.
    #[arg(long)]
    sitting: bool,
    /// Start fallen, for a policy that has to get up.
    #[arg(long)]
    fallen: bool,
    /// The smallest twist the fake's gait will walk, in m/s; models the real dead band.
    #[arg(long, value_name = "MPS")]
    gait_floor: Option<f64>,
    /// Print only the manifest, one JSON array on stdout.
    #[arg(long)]
    json: bool,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let args = Args::parse();
    std::fs::create_dir_all(&args.dir)?;

    // Held until the process exits: dropping a `Control` does not stop anything today, but the
    // handles are what would carry a reset or a scripted fault, so they live beside the sockets.
    let mut held = Vec::new();
    let mut manifest = Vec::new();
    for index in 0..args.instances {
        let dir = args.dir.join(index.to_string());
        std::fs::create_dir_all(&dir)?;
        let duck = dir.join("duck.sock");
        let (map, map_control) = agentd_test_support::spawn_mapd(&dir, Default::default())
            .await
            .map_err(|error| {
                std::io::Error::other(format!("mapd at {}: {error}", dir.display()))
            })?;
        let control = agentd_test_support::serve_unix(
            &duck,
            agentd_test_support::FakeOptions {
                sitting: args.sitting,
                fallen: args.fallen,
                gait_floor: args.gait_floor,
                speed: args.speed,
                ..Default::default()
            },
        )
        .await?;
        held.push((control, map, map_control));
        manifest.push(json!({
            "index": index,
            "duck": duck.display().to_string(),
            "map": dir.join("map.sock").display().to_string(),
            "dir": dir.display().to_string(),
        }));
    }

    let manifest_path = args.dir.join("manifest.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).expect("a manifest of paths"),
    )?;
    if args.json {
        println!(
            "{}",
            serde_json::to_string(&manifest).expect("a manifest of paths")
        );
    } else {
        println!(
            "{} instance(s), {}x time, manifest {}",
            args.instances,
            args.speed,
            manifest_path.display()
        );
        for entry in &manifest {
            println!(
                "{:>2}  duck {}  map {}",
                entry["index"], entry["duck"], entry["map"]
            );
        }
    }

    tokio::signal::ctrl_c().await?;
    Ok(())
}
