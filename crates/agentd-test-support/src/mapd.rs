//! A fake `mapd`, on a real Unix socket.
//!
//! `Map` is a client of another daemon, so a fake inside the same process would test the fake.
//! This one answers `map.status` and `map.grid` over the same line-delimited JSON the real daemon
//! speaks, which is what makes the map tools testable without a simulator.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use duck_ipc_proto::{Call, MapGridResult, MapPose, MapStatusResult, Request, Response};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

/// What the fake map knows: a pose or a reason it is lost, plus an optional grid.
#[derive(Clone, Debug)]
pub struct MapOptions {
    pub pose: Option<MapPose>,
    pub lost: Option<String>,
    pub keyframes: u32,
    pub loops: u32,
    pub collecting: bool,
    pub grid: Option<MapGridResult>,
}

impl Default for MapOptions {
    fn default() -> Self {
        Self {
            pose: Some(MapPose {
                x: 0.0,
                y: 0.0,
                yaw: 0.0,
            }),
            lost: None,
            keyframes: 1,
            loops: 0,
            collecting: false,
            grid: None,
        }
    }
}

/// Change what the fake says while a test runs.
#[derive(Clone, Debug)]
pub struct MapControl {
    options: Arc<Mutex<MapOptions>>,
}

impl MapControl {
    pub fn place(&self, x: f64, y: f64, yaw: f64) {
        let mut options = self.options.lock().unwrap();
        options.pose = Some(MapPose { x, y, yaw });
        options.lost = None;
    }

    pub fn lose(&self, why: &str) {
        let mut options = self.options.lock().unwrap();
        options.pose = None;
        options.lost = Some(why.to_owned());
    }

    pub fn set_grid(&self, grid: MapGridResult) {
        self.options.lock().unwrap().grid = Some(grid);
    }
}

/// Bind a fake `mapd` at `<dir>/map.sock` and open a real [`Map`] onto it.
pub async fn spawn_mapd(
    dir: &Path,
    options: MapOptions,
) -> std::io::Result<(agentd_core::Map, MapControl)> {
    let path: PathBuf = dir.join("map.sock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let options = Arc::new(Mutex::new(options));
    let control = MapControl {
        options: Arc::clone(&options),
    };

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream, Arc::clone(&options)));
        }
    });

    let map = agentd_core::Map::open_every(&path, std::time::Duration::from_millis(50));
    // The poll interval is two seconds; a test that waits that long for the first answer is a
    // sleep dressed as a check.
    let _ = map
        .wait_for_status(std::time::Duration::from_millis(500))
        .await;
    Ok((map, control))
}

async fn serve(stream: UnixStream, options: Arc<Mutex<MapOptions>>) {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            continue;
        };
        let id = request.id.clone();
        let Ok(call) = request.as_call() else {
            let reply = Response::err(id, duck_ipc_proto::Error::new(-32601, "method not found"));
            let _ = write
                .write_all(format!("{}\n", json!(reply)).as_bytes())
                .await;
            continue;
        };
        let answer = {
            let options = options.lock().unwrap();
            match call {
                Call::MapStatus => Ok(json!(MapStatusResult {
                    state: duck_ipc_proto::MapState {
                        t_ns: 0,
                        pose: options.pose,
                        lost: options.lost.clone(),
                        collecting: options.collecting,
                        keyframes: options.keyframes,
                    },
                    unavailable: None,
                    loops: options.loops,
                    relocalizations: 0,
                    island_keyframes: 0,
                    path: String::new(),
                    saved_at: None,
                })),
                Call::MapGrid(_) => match &options.grid {
                    Some(grid) => Ok(json!(grid)),
                    None => Ok(json!(MapGridResult::default())),
                },
                _ => Err(duck_ipc_proto::Error::new(-32601, "method not found")),
            }
        };
        let reply = match answer {
            Ok(result) => Response::ok(id, &result),
            Err(error) => Response::err(id, error),
        };
        if write
            .write_all(format!("{}\n", json!(reply)).as_bytes())
            .await
            .is_err()
        {
            break;
        }
    }
}
