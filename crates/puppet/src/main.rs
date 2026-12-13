use std::path::PathBuf;

use clap::Parser;
use serde_json::json;

#[derive(Debug, Parser)]
#[command(name = "puppet", version, about)]
struct Args {
    #[arg(long, value_name = "DIR")]
    dir: PathBuf,
    #[arg(long, default_value_t = 1, value_name = "N")]
    instances: usize,
    #[arg(long, default_value_t = 1.0, value_name = "FACTOR")]
    speed: f64,
    #[arg(long)]
    sitting: bool,
    #[arg(long)]
    fallen: bool,
    #[arg(long, value_name = "MPS")]
    gait_floor: Option<f64>,
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    x: f64,
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    y: f64,
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    yaw: f64,
    #[arg(long)]
    json: bool,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let args = Args::parse();
    std::fs::create_dir_all(&args.dir)?;

    let mut held = Vec::new();
    let mut manifest = Vec::new();
    for index in 0..args.instances {
        let dir = args.dir.join(index.to_string());
        std::fs::create_dir_all(&dir)?;
        let duck = dir.join("duck.sock");
        let (map, map_control) = agentd_test_support::spawn_mapd(&dir, Default::default())
            .await
            .map_err(|error| std::io::Error::other(format!("mapd at {}: {error}", dir.display())))?;
        let control = agentd_test_support::serve_unix(
            &duck,
            agentd_test_support::FakeOptions {
                sitting: args.sitting,
                fallen: args.fallen,
                gait_floor: args.gait_floor,
                speed: args.speed,
                x: args.x,
                y: args.y,
                yaw: args.yaw,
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
    std::fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest).expect("a manifest of paths"))?;
    if args.json {
        println!("{}", serde_json::to_string(&manifest).expect("a manifest of paths"));
    } else {
        println!("{} instance(s), {}x time, manifest {}", args.instances, args.speed, manifest_path.display());
        for entry in &manifest {
            println!("{:>2}  duck {}  map {}", entry["index"], entry["duck"], entry["map"]);
        }
    }

    tokio::signal::ctrl_c().await?;
    Ok(())
}
