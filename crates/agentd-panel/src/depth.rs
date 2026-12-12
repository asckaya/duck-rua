//! The depth grid as the page reads it, in the shape the page already switches on.
//!
//! One serialiser, not sixty-four `json!` values: the grid is sixty-four cells at fifteen hertz,
//! and a `Vec<Value>` would allocate once per cell to arrive at the same bytes.
//!
//! `benches/depth.rs` measures this, because it is the one piece of `/api/tof` that is ours.

use std::path::Path;

use agentd_core::{TofHealth as Health, TofReading as Reading, TofZone};

/// One zone. The three variants serialise to the three objects the page tests for.
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum Cell {
    Ranged { m: f64 },
    Empty { none: bool },
    Failed { failed: u8 },
}

#[derive(Debug, serde::Serialize)]
pub struct Nearest {
    pub row: usize,
    pub col: usize,
    pub m: f64,
}

#[derive(Debug, serde::Serialize)]
pub struct Depth {
    pub connected: bool,
    pub sensor: Option<String>,
    pub unavailable: Option<String>,
    pub hz: u8,
    pub socket: String,
    pub rows: u8,
    pub cols: u8,
    pub seq: Option<u64>,
    pub at_us: Option<u64>,
    pub valid: Option<usize>,
    pub nearest: Option<Nearest>,
    pub cells: Vec<Cell>,
}

impl Depth {
    /// The grid, a frame's metadata, and why there is no frame when there is none.
    pub fn of(reading: Option<&Reading>, health: &Health, socket: &Path) -> Self {
        let mut cells = Vec::new();
        if let Some(reading) = reading {
            cells.reserve(usize::from(reading.rows) * usize::from(reading.cols));
            for row in 0..usize::from(reading.rows) {
                for column in 0..usize::from(reading.cols) {
                    cells.push(match reading.zone(row, column) {
                        TofZone::Range(mm) => Cell::Ranged {
                            m: f64::from(mm) / 1000.0,
                        },
                        TofZone::NoTarget => Cell::Empty { none: true },
                        TofZone::Unusable(status) => Cell::Failed { failed: status },
                    });
                }
            }
        }

        Self {
            connected: health.connected,
            sensor: health.sensor.clone(),
            unavailable: health.unavailable.clone(),
            hz: health.hz,
            socket: socket.display().to_string(),
            rows: reading.map_or(0, |reading| reading.rows),
            cols: reading.map_or(0, |reading| reading.cols),
            seq: reading.map(|reading| reading.seq),
            at_us: reading.map(|reading| reading.at_us),
            valid: reading.map(Reading::valid),
            nearest: reading
                .and_then(Reading::nearest)
                .map(|(row, col, mm)| Nearest {
                    row,
                    col,
                    m: f64::from(mm) / 1000.0,
                }),
            cells,
        }
    }
}
