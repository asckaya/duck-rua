use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use duck_ipc_proto::{Call, MapGridParams, MapGridResult, MapPose, MapStatusResult};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::ipc::RpcClient;

const POLL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default)]
pub struct Health {
    pub connected: bool,
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Map {
    socket: PathBuf,
    poll: Duration,
    status: Arc<watch::Sender<Option<Arc<MapStatusResult>>>>,
    grid: Arc<watch::Sender<Option<Arc<MapGridResult>>>>,
    health: Arc<Mutex<Health>>,
    stop: CancellationToken,
}

impl Map {
    pub fn open(socket: impl AsRef<Path>) -> Self {
        Self::open_every(socket, POLL)
    }

    pub fn open_every(socket: impl AsRef<Path>, poll: Duration) -> Self {
        let socket = socket.as_ref().to_path_buf();
        let unavailable = (!socket.exists()).then(|| format!("no socket at {}", socket.display()));
        let stop = CancellationToken::new();
        let map = Self {
            socket,
            poll,
            status: Arc::new(watch::channel(None).0),
            grid: Arc::new(watch::channel(None).0),
            health: Arc::new(Mutex::new(Health { unavailable, ..Health::default() })),
            stop: stop.clone(),
        };
        tokio::spawn(map.clone().supervise(stop));
        map
    }

    /// Stop the poll task. Clones share the token, so one call ends them all.
    pub fn stop(&self) {
        self.stop.cancel();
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

    pub fn health(&self) -> Health {
        self.health.lock().expect("map health").clone()
    }

    pub async fn wait_for_status(&self, within: Duration) -> Option<Arc<MapStatusResult>> {
        let mut status = self.status.subscribe();
        if let Some(current) = status.borrow_and_update().clone() {
            return Some(current);
        }
        if within.is_zero() {
            return None;
        }
        match tokio::time::timeout(within, status.changed()).await {
            Ok(Ok(())) => status.borrow_and_update().clone(),
            Ok(Err(_)) | Err(_) => None,
        }
    }

    pub async fn position(&self, within: Duration) -> Result<MapPose, String> {
        if let Some(why) = self.health().unavailable {
            return Err(format!("mapd is not answering: {why}"));
        }
        let Some(status) = self.wait_for_status(within).await else {
            return Err("mapd is not answering: there is no map frame right now, only `odom`".to_owned());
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

    pub async fn summary(&self, within: Duration) -> String {
        let health = self.health();
        if let Some(why) = health.unavailable.as_deref() {
            return format!("map    none: {why}\n");
        }
        let Some(status) = self.wait_for_status(within).await else {
            return String::new();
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
                if status.state.collecting { ", collecting a stop" } else { "" }
            ),
            (None, lost) => format!(
                "map    lost ({}){}; {} stops known\n",
                lost.as_deref().unwrap_or("no pose"),
                if status.state.collecting { ", collecting a stop" } else { "" },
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
            match tokio::time::timeout(self.poll, client.call_as::<MapStatusResult>(Call::MapStatus)).await {
                Ok(Ok(status)) => {
                    self.health.lock().expect("map health").unavailable = None;
                    self.status.send_replace(Some(Arc::new(status)));
                }
                Ok(Err(error)) => return Err(error),
                Err(_) => {
                    let mut health = self.health.lock().expect("map health");
                    health.unavailable = Some("mapd stopped answering".to_owned());
                }
            }
            match tokio::time::timeout(
                self.poll,
                client.call_as::<MapGridResult>(Call::MapGrid(MapGridParams { res_m: None })),
            )
            .await
            {
                Ok(Ok(grid)) => {
                    self.grid.send_replace(Some(Arc::new(grid)));
                }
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
