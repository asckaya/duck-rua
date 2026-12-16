use crate::ipc::{Event, RpcClient};
use duck_ipc_proto::{Call, TofFrame, TofStreamResult};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Range(u32),
    NoTarget,
    Unusable(u8),
}
const STATUS_VALID: [u8; 2] = [5, 9];
const STATUS_NO_TARGET: u8 = 255;
#[derive(Debug, Clone, Default)]
pub struct Reading {
    pub seq: u64,
    pub at_us: u64,
    pub t_ns: u64,
    pub rows: u8,
    pub cols: u8,
    pub distance_mm: Vec<i16>,
    pub status: Vec<u8>,
}
impl Reading {
    pub fn zone(&self, row: usize, column: usize) -> Zone {
        self.zone_at(row * usize::from(self.cols) + column)
    }
    pub fn zone_at(&self, index: usize) -> Zone {
        let status = self.status.get(index).copied().unwrap_or(STATUS_NO_TARGET);
        if STATUS_VALID.contains(&status) {
            match self.distance_mm.get(index) {
                Some(&mm) if mm > 0 => Zone::Range(mm as u32),
                _ => Zone::Unusable(status),
            }
        } else if status == STATUS_NO_TARGET {
            Zone::NoTarget
        } else {
            Zone::Unusable(status)
        }
    }
    pub fn valid(&self) -> usize {
        let cells = usize::from(self.rows) * usize::from(self.cols);
        (0..cells).filter(|&index| matches!(self.zone_at(index), Zone::Range(_))).count()
    }
    pub fn nearest(&self) -> Option<(usize, usize, u32)> {
        let (mut best, mut best_mm) = (None, u32::MAX);
        for row in 0..usize::from(self.rows) {
            for col in 0..usize::from(self.cols) {
                if let Zone::Range(mm) = self.zone(row, col)
                    && mm < best_mm
                {
                    best = Some((row, col, mm));
                    best_mm = mm;
                }
            }
        }
        best
    }
    pub fn stats(&self) -> (usize, Option<(usize, usize, u32)>) {
        let cols = usize::from(self.cols);
        let cells = usize::from(self.rows) * cols;
        let (mut valid, mut best, mut best_mm) = (0usize, None, u32::MAX);
        for index in 0..cells {
            if let Zone::Range(mm) = self.zone_at(index) {
                valid += 1;
                if mm < best_mm {
                    best = Some((index / cols.max(1), index % cols.max(1), mm));
                    best_mm = mm;
                }
            }
        }
        (valid, best)
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Health {
    pub sensor: Option<String>,
    pub unavailable: Option<String>,
    pub hz: u8,
    pub connected: bool,
}
#[derive(Debug, Clone)]
pub struct Tof {
    socket: PathBuf,
    latest: Arc<watch::Sender<Option<Arc<Reading>>>>,
    health: Arc<Mutex<Health>>,
}
impl Tof {
    pub fn open(socket: impl AsRef<Path>) -> Self {
        let socket = socket.as_ref().to_path_buf();
        let unavailable = (!socket.exists()).then(|| format!("no socket at {}", socket.display()));
        let me = Self {
            socket,
            latest: Arc::new(watch::channel(None).0),
            health: Arc::new(Mutex::new(Health { unavailable, ..Health::default() })),
        };
        tokio::spawn(me.clone().supervise(CancellationToken::new()));
        me
    }
    pub fn absent(why: impl Into<String>) -> Self {
        Self {
            socket: PathBuf::new(),
            latest: Arc::new(watch::channel(None).0),
            health: Arc::new(Mutex::new(Health { unavailable: Some(why.into()), ..Health::default() })),
        }
    }
    pub fn socket(&self) -> &Path {
        &self.socket
    }
    pub fn latest(&self) -> Option<Arc<Reading>> {
        self.latest.borrow().clone()
    }
    pub fn health(&self) -> Health {
        self.health.lock().expect("tof health").clone()
    }
    pub async fn wait_for_frame(&self, within: Duration) -> Option<Arc<Reading>> {
        let mut frames = self.latest.subscribe();
        if let Some(reading) = frames.borrow_and_update().clone() {
            return Some(reading);
        }
        if within.is_zero() {
            return None;
        }
        match tokio::time::timeout(within, frames.changed()).await {
            Ok(Ok(())) => frames.borrow_and_update().clone(),
            Ok(Err(_)) | Err(_) => None,
        }
    }
    pub async fn summary(&self, within: Duration, front: Option<f64>) -> String {
        let health = self.health();
        if let Some(why) = health.unavailable.as_deref() {
            return format!("tof    none: {why}\n");
        }
        let Some(reading) = self.wait_for_frame(within).await else {
            return if health.connected {
                "tof    subscribed, no frame yet\n".to_owned()
            } else {
                "tof    no reading (tofd not answering; it is a separate daemon)\n".to_owned()
            };
        };
        let zones = usize::from(reading.rows) * usize::from(reading.cols);
        let ahead = match front {
            Some(m) => format!("thing ahead {m:.2} m (forward cone, floor excluded); "),
            None => "nothing within 1.2 m ahead; ".to_owned(),
        };
        let (valid, nearest) = reading.stats();
        match nearest {
            Some((row, col, mm)) => format!(
                "tof    {ahead}{}x{} raw, {valid} of {zones} zones ranged, nearest {:.3} m at row {row} col {col}\n",
                reading.rows,
                reading.cols,
                f64::from(mm) / 1000.0
            ),
            None => {
                format!("tof    {ahead}{}x{} raw, nothing in range across {zones} zones\n", reading.rows, reading.cols)
            }
        }
    }
    async fn supervise(self, stop: CancellationToken) {
        loop {
            if stop.is_cancelled() {
                return;
            }
            if let Err(error) = self.connect_and_read(&stop).await {
                tracing::debug!(%error, socket = %self.socket.display(), "tof: not reading");
            }
            self.health.lock().expect("tof health").connected = false;
            tokio::select! { () = tokio::time::sleep(Duration::from_secs(1)) => {}, () = stop.cancelled() => return }
        }
    }
    async fn connect_and_read(&self, stop: &CancellationToken) -> Result<(), crate::ipc::IpcError> {
        let stream = tokio::net::UnixStream::connect(&self.socket).await?;
        let client = RpcClient::spawn(stream);
        let answer: TofStreamResult = client.call_as(Call::TofStream).await?;
        {
            let mut health = self.health.lock().expect("tof health");
            health.connected = true;
            health.sensor = answer.sensor.clone();
            health.unavailable = answer.unavailable.clone();
            health.hz = answer.hz;
        }
        let mut events = client.events();
        loop {
            let event = tokio::select! { () = stop.cancelled() => return Ok(()), event = events.recv() => event };
            match event {
                Ok(Event::Other { method, params }) if method == duck_ipc_proto::method::TOF_FRAME => {
                    let Some(params) = params else {
                        continue;
                    };
                    let Ok(frame) = serde_json::from_value::<TofFrame>(params) else {
                        continue;
                    };
                    let reading = Reading {
                        seq: frame.seq,
                        at_us: frame.at_us,
                        t_ns: frame.t_ns,
                        rows: frame.rows,
                        cols: frame.cols,
                        distance_mm: frame.distance_mm,
                        status: frame.status,
                    };
                    self.latest.send_replace(Some(Arc::new(reading)));
                }
                Ok(Event::Closed) | Err(_) => return Ok(()),
                Ok(_) => {}
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn frame(status: &[u8], mm: &[i16]) -> Reading {
        Reading { seq: 1, at_us: 0, t_ns: 0, rows: 2, cols: 2, distance_mm: mm.to_vec(), status: status.to_vec() }
    }
    #[test]
    fn a_valid_status_and_a_positive_number_is_a_range() {
        assert_eq!(frame(&[5, 9, 255, 0], &[1200, 340, 0, 0]).zone(0, 1), Zone::Range(340));
    }
    #[test]
    fn a_failed_convergence_is_not_a_range_even_when_the_status_says_valid() {
        assert_eq!(frame(&[5], &[-3]).zone(0, 0), Zone::Unusable(5));
    }
    #[test]
    fn nothing_in_range_is_reported_as_such_rather_than_zero_metres() {
        assert_eq!(frame(&[255], &[0]).zone(0, 0), Zone::NoTarget);
    }
    #[test]
    fn one_valid_status_is_five_and_nine() {
        let reading = frame(&[5, 9, 255, 7], &[100, 200, 0, 300]);
        assert_eq!(reading.valid(), 2);
        assert_eq!(reading.nearest(), Some((0, 0, 100)));
    }
    #[test]
    fn a_short_frame_reads_as_no_target_past_its_end() {
        let reading = frame(&[5], &[100]);
        assert_eq!(reading.zone(1, 1), Zone::NoTarget);
        assert_eq!(reading.nearest(), Some((0, 0, 100)));
    }
}
