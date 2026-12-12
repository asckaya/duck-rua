//! The head's depth sensor, as a live reading.
//!
//! `tofd` is its own daemon on its own socket: it owns the sensor, and `robotd` never sees a
//! frame. So this is a second connection, not a field of [`crate::duck::Duck`] — the same shape
//! the pad uses, for the same reason.
//!
//! # These are zone distances, not directions
//!
//! The frame is 8×8 of range in the **sensor** frame. Turning a zone into "something is 40 cm
//! to the left of where I am walking" needs the head's forward kinematics, which `tofd`
//! deliberately does not carry. `robotd` publishes what is needed to do it properly —
//! `ModelResult::tof_beams` (unit direction of each zone in the sensor frame) and
//! `RobotState::frames` (the sensor's pose in the trunk frame, from the same head FK) — so a
//! consumer that wants directions can ask for both. Until one does, everything here is
//! reported as "zone row 6, column 3" and never as a direction, because a direction would be a
//! number the hardware did not measure.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use duck_ipc_proto::{Call, TofFrame, TofStreamResult};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::ipc::{Event, RpcClient};

/// The sensor's answer for one zone.
///
/// The interpretation is ST's, copied from the `tof` crate's `Frame::zone` rather than
/// re-derived: `5` and `9` are ranges, `255` is "nothing in range", and everything else is a
/// measurement that failed. A status byte outside this table is reported as unusable and shown
/// with its number, not silently folded into a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// Metres, already divided by a thousand.
    Range(u32),
    /// The sensor saw nothing out there.
    NoTarget,
    /// The sensor replied, and the measurement failed. Carries the status byte.
    Unusable(u8),
}

const STATUS_VALID: [u8; 2] = [5, 9];
const STATUS_NO_TARGET: u8 = 255;

/// One frame, as stored.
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
    /// The zone at `row`, `column`, interpreted. Out of bounds is [`Zone::NoTarget`], which is
    /// what a short frame means: no measurement there.
    pub fn zone(&self, row: usize, column: usize) -> Zone {
        let index = row * usize::from(self.cols) + column;
        let status = self.status.get(index).copied().unwrap_or(STATUS_NO_TARGET);
        if STATUS_VALID.contains(&status) {
            match self.distance_mm.get(index) {
                // Negative distances come back on a failed convergence; they are not a range
                // whatever the status says.
                Some(&mm) if mm > 0 => Zone::Range(mm as u32),
                _ => Zone::Unusable(status),
            }
        } else if status == STATUS_NO_TARGET {
            Zone::NoTarget
        } else {
            Zone::Unusable(status)
        }
    }

    /// How many zones carry a usable range — the one number that says whether the sensor is
    /// seeing the world at all.
    pub fn valid(&self) -> usize {
        (0..usize::from(self.rows))
            .flat_map(|row| (0..usize::from(self.cols)).map(move |column| (row, column)))
            .filter(|&(row, column)| matches!(self.zone(row, column), Zone::Range(_)))
            .count()
    }

    /// The nearest zone that has a range: `(row, column, millimetres)`.
    ///
    /// A tie goes to the earlier zone in row-major order, so the answer is stable between
    /// frames that measure the same thing.
    pub fn nearest(&self) -> Option<(usize, usize, u32)> {
        let mut best: Option<(usize, usize, u32)> = None;
        for row in 0..usize::from(self.rows) {
            for column in 0..usize::from(self.cols) {
                if let Zone::Range(mm) = self.zone(row, column)
                    && best.is_none_or(|(_, _, seen)| mm < seen)
                {
                    best = Some((row, column, mm));
                }
            }
        }
        best
    }
}

/// What the sensor is doing, for a reader that has to say something before the first frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Health {
    /// Serialised sensor generation, e.g. `VL53L8CX`. `None` until a subscription is answered.
    pub sensor: Option<String>,
    /// Why there is no sensor: not fitted, wrong generation, bus unreadable.
    pub unavailable: Option<String>,
    /// Ranging rate the sensor was started at.
    pub hz: u8,
    /// Whether the connection to `tofd` is up.
    pub connected: bool,
}

/// The sensor, kept as the latest frame.
///
/// Nothing blocks on a frame: a reader asks for whatever arrived last and gets `None` until
/// something does. The daemon pushes at 15 Hz, so "last" is at most a fourteenth of a second
/// old, and a consumer that needs to be told about a new frame compares `seq`.
#[derive(Debug, Clone)]
pub struct Tof {
    socket: PathBuf,
    /// A `watch`: readers clone an `Arc`, and a reader that wants the next frame awaits
    /// `changed()` instead of polling the clock.
    latest: Arc<watch::Sender<Option<Arc<Reading>>>>,
    health: Arc<Mutex<Health>>,
}

impl Tof {
    /// Connect to `socket` and keep reading. Returns at once; the connection is a background
    /// task, and a sensor that is not there is a [`Health`] with `connected: false`, not an
    /// error — the head can be missing and the duck can still walk.
    pub fn open(socket: impl AsRef<Path>) -> Self {
        let me = Self {
            socket: socket.as_ref().to_path_buf(),
            latest: Arc::new(watch::channel(None).0),
            health: Arc::new(Mutex::new(Health::default())),
        };
        tokio::spawn(me.clone().supervise(CancellationToken::new()));
        me
    }

    /// A sensor that is not there, for a build with no `tofd`.
    pub fn absent(why: impl Into<String>) -> Self {
        Self {
            socket: PathBuf::new(),
            latest: Arc::new(watch::channel(None).0),
            health: Arc::new(Mutex::new(Health {
                unavailable: Some(why.into()),
                ..Health::default()
            })),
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

    /// Wait until a frame has been stored, or `within` elapses. A frame already in hand is
    /// returned at once, so a long-lived reader pays nothing.
    pub async fn wait_for_frame(&self, within: Duration) -> Option<Arc<Reading>> {
        let mut frames = self.latest.subscribe();
        if let Some(reading) = frames.borrow_and_update().clone() {
            return Some(reading);
        }
        match tokio::time::timeout(within, frames.changed()).await {
            Ok(Ok(())) => frames.borrow_and_update().clone(),
            // A closed channel and a timeout are the same answer here: no frame arrived.
            Ok(Err(_)) | Err(_) => None,
        }
    }

    /// The sensor as one line `observe` can append.
    ///
    /// Waits up to `within` for a frame — a one-shot process has to, since the subscription was
    /// just made, while a long-lived one passes `Duration::ZERO` and reads what is already there.
    ///
    /// The raw grid is rowwed and columned, never "to my left": the zone is in the sensor's own
    /// frame. The one thing here that *is* stated in the trunk frame is `front`, which the caller
    /// computed with [`crate::depth::front_m`] from the published beam directions, the live
    /// sensor pose and projected gravity — geometry, not a guess.
    pub async fn summary(&self, within: Duration, front: Option<f64>) -> String {
        let health = self.health();
        let Some(reading) = self.wait_for_frame(within).await else {
            return match (&health.unavailable, health.connected) {
                (Some(why), _) => format!("tof    none: {why}\n"),
                (None, false) => {
                    "tof    no reading (tofd not answering; it is a separate daemon)\n".to_owned()
                }
                (None, true) => "tof    subscribed, no frame yet\n".to_owned(),
            };
        };
        let zones = usize::from(reading.rows) * usize::from(reading.cols);
        // The forward answer first, because that is the one a caller acts on; the raw grid
        // follows, because that is the one it can check.
        let ahead = match front {
            Some(metres) => format!("thing ahead {metres:.2} m (forward cone, floor excluded); "),
            None => "nothing within 1.2 m ahead; ".to_owned(),
        };
        match reading.nearest() {
            Some((row, column, mm)) => format!(
                "tof    {ahead}{}x{} raw, {} of {zones} zones ranged, \
                 nearest {:.3} m at row {row} col {column}\n",
                reading.rows,
                reading.cols,
                reading.valid(),
                f64::from(mm) / 1000.0
            ),
            None => format!(
                "tof    {ahead}{}x{} raw, nothing in range across {zones} zones\n",
                reading.rows, reading.cols
            ),
        }
    }

    /// Keep a subscription open for as long as the process lives, reconnecting when the daemon
    /// restarts. A backoff of one second: `tofd` is a systemd unit, so a restart is a restart,
    /// not a storm.
    async fn supervise(self, stop: CancellationToken) {
        loop {
            if stop.is_cancelled() {
                return;
            }
            match self.connect_and_read(&stop).await {
                Ok(()) => {}
                Err(error) => {
                    tracing::debug!(%error, socket = %self.socket.display(), "tof: not reading");
                }
            }
            {
                let mut health = self.health.lock().expect("tof health");
                health.connected = false;
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
                () = stop.cancelled() => return,
            }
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
            let event = tokio::select! {
                () = stop.cancelled() => return Ok(()),
                event = events.recv() => event,
            };
            match event {
                Ok(Event::Other { method, params })
                    if method == duck_ipc_proto::method::TOF_FRAME =>
                {
                    let Some(params) = params else { continue };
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
        Reading {
            seq: 1,
            at_us: 0,
            t_ns: 0,
            rows: 2,
            cols: 2,
            distance_mm: mm.to_vec(),
            status: status.to_vec(),
        }
    }

    #[test]
    fn a_valid_status_and_a_positive_number_is_a_range() {
        assert_eq!(
            frame(&[5, 9, 255, 0], &[1200, 340, 0, 0]).zone(0, 1),
            Zone::Range(340)
        );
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
