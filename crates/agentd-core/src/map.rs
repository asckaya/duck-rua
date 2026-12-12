//! `mapd`: the frame that survives reboots. Its own daemon on its own socket, like `tofd`.
//! Polled every two seconds — `map.status` is one call, and a model cannot use 4 Hz.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use duck_ipc_proto::{Call, MapGridParams, MapGridResult, MapPose, MapStatusResult};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::ipc::RpcClient;

/// How often the pose is re-read. Faster than a model can act, slower than the map changes.
const POLL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default)]
pub struct Health {
    pub connected: bool,
    /// Why there is nothing to show: no socket, or a daemon that stopped answering.
    pub unavailable: Option<String>,
}

/// The newest `map.status`, and the connection that keeps it fresh.
#[derive(Debug, Clone)]
pub struct Map {
    socket: PathBuf,
    poll: Duration,
    status: Arc<watch::Sender<Option<Arc<MapStatusResult>>>>,
    /// The occupancy grid, refreshed on the same beat as the pose. It is what a person looks at
    /// in the panel and what `observe` summarises; a model never reads the cells.
    grid: Arc<watch::Sender<Option<Arc<MapGridResult>>>>,
    health: Arc<Mutex<Health>>,
}

impl Map {
    pub fn open(socket: impl AsRef<Path>) -> Self {
        Self::open_every(socket, POLL)
    }

    /// The same client on a different beat. `POLL` is what a model can use; a test that waited
    /// two seconds to see a changed map would spend more time asleep than asserting.
    pub fn open_every(socket: impl AsRef<Path>, poll: Duration) -> Self {
        let map = Self {
            socket: socket.as_ref().to_path_buf(),
            poll,
            status: Arc::new(watch::channel(None).0),
            grid: Arc::new(watch::channel(None).0),
            health: Arc::new(Mutex::new(Health::default())),
        };
        tokio::spawn(map.clone().supervise(CancellationToken::new()));
        map
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub fn status(&self) -> Option<Arc<MapStatusResult>> {
        self.status.borrow().clone()
    }

    pub fn grid(&self) -> Option<Arc<MapGridResult>> {
        self.grid.borrow().clone()
    }

    /// The newest grid, waiting up to `within` for the first one.
    pub async fn wait_for_grid(&self, within: Duration) -> Option<Arc<MapGridResult>> {
        let mut grid = self.grid.subscribe();
        if let Some(current) = grid.borrow_and_update().clone() {
            return Some(current);
        }
        match tokio::time::timeout(within, grid.changed()).await {
            Ok(Ok(())) => grid.borrow_and_update().clone(),
            Ok(Err(_)) | Err(_) => None,
        }
    }

    pub fn health(&self) -> Health {
        self.health.lock().expect("map health").clone()
    }

    /// The newest status, waiting up to `within` for the first one.
    pub async fn wait_for_status(&self, within: Duration) -> Option<Arc<MapStatusResult>> {
        let mut status = self.status.subscribe();
        if let Some(current) = status.borrow_and_update().clone() {
            return Some(current);
        }
        match tokio::time::timeout(within, status.changed()).await {
            Ok(Ok(())) => status.borrow_and_update().clone(),
            Ok(Err(_)) | Err(_) => None,
        }
    }

    /// Where the duck is in its map, or why it cannot say.
    pub async fn position(&self, within: Duration) -> Result<MapPose, String> {
        let Some(status) = self.wait_for_status(within).await else {
            return Err(
                "mapd is not answering: there is no map frame right now, only `odom`".to_owned(),
            );
        };
        if let Some(why) = status.unavailable.as_deref() {
            return Err(format!("mapd is not mapping: {why}"));
        }
        status.state.pose.ok_or_else(|| {
            format!(
                "the duck does not know where it is in its map ({}); `where` in odom still works",
                status.state.lost.as_deref().unwrap_or("no pose")
            )
        })
    }

    /// One line for `observe`, or nothing at all on a robot with no `mapd`.
    pub async fn summary(&self, within: Duration) -> String {
        let Some(status) = self.wait_for_status(within).await else {
            return match self.health() {
                Health {
                    unavailable: Some(why),
                    ..
                } => format!("map    none: {why}\n"),
                _ => String::new(),
            };
        };
        if let Some(why) = status.unavailable.as_deref() {
            return format!("map    not mapping: {why}\n");
        }
        match (&status.state.pose, &status.state.lost) {
            (Some(pose), _) => format!(
                "map    x {:+.2} y {:+.2} yaw {:+.2} rad, {} stops, {} loops{}\n",
                pose.x,
                pose.y,
                pose.yaw,
                status.state.keyframes,
                status.loops,
                if status.state.collecting {
                    ", collecting a stop"
                } else {
                    ""
                }
            ),
            (None, lost) => format!(
                "map    lost ({}){}; {} stops known\n",
                lost.as_deref().unwrap_or("no pose"),
                if status.state.collecting {
                    ", collecting a stop"
                } else {
                    ""
                },
                status.state.keyframes
            ),
        }
    }

    async fn supervise(self, stop: CancellationToken) {
        loop {
            if stop.is_cancelled() {
                return;
            }
            match self.poll(&stop).await {
                Ok(()) => {}
                Err(error) => {
                    tracing::debug!(%error, socket = %self.socket.display(), "map: not reading");
                }
            }
            {
                let mut health = self.health.lock().expect("map health");
                health.connected = false;
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
                () = stop.cancelled() => return,
            }
        }
    }

    async fn poll(&self, stop: &CancellationToken) -> Result<(), crate::ipc::IpcError> {
        let stream = tokio::net::UnixStream::connect(&self.socket).await?;
        let client = RpcClient::spawn(stream);
        {
            let mut health = self.health.lock().expect("map health");
            health.connected = true;
            health.unavailable = None;
        }
        loop {
            match tokio::time::timeout(
                self.poll,
                client.call_as::<MapStatusResult>(Call::MapStatus),
            )
            .await
            {
                Ok(Ok(status)) => {
                    self.status.send_replace(Some(Arc::new(status)));
                }
                Ok(Err(error)) => return Err(error),
                Err(_) => {
                    let mut health = self.health.lock().expect("map health");
                    health.unavailable = Some("mapd stopped answering".to_owned());
                }
            }
            // The grid is the same question at the same rate: a panel drawing it needs no faster,
            // and a map that has not moved does not need a second call.
            match tokio::time::timeout(
                self.poll,
                client.call_as::<MapGridResult>(Call::MapGrid(MapGridParams { res_m: None })),
            )
            .await
            {
                Ok(Ok(grid)) => {
                    self.grid.send_replace(Some(Arc::new(grid)));
                }
                // A mapd that answers `map.status` but not `map.grid` is a daemon mid-upgrade:
                // the pose still works, so this is not a reason to drop the connection.
                Ok(Err(error)) => {
                    tracing::debug!(%error, "map: no grid");
                }
                Err(_) => {}
            }
            tokio::select! {
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(self.poll) => {}
            }
        }
    }
}
