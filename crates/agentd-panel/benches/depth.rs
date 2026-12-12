//! What one depth frame costs to serialise.
//!
//! The grid is sixty-four cells at fifteen hertz, and `/api/tof` builds it from scratch each
//! time: an enum per cell, one `serde_json` pass. The number here is the whole answer — the
//! measurement that made this a typed payload instead of sixty-four `json!` values.

use std::hint::black_box;
use std::path::Path;

use agentd_core::{TofHealth, TofReading};
use agentd_panel::depth::Depth;

/// The frame the sensor actually sends: statuses 5 and 9 are ranges, 255 is "no target", and a
/// few zones fail. Row 7 sees the floor at about 0.45 m, row 0 is out of range.
fn frame() -> TofReading {
    let mut distance_mm = Vec::with_capacity(64);
    let mut status = Vec::with_capacity(64);
    for row in 0..8usize {
        for column in 0..8usize {
            let near_floor = row >= 6;
            match (row + column) % 11 {
                0 => {
                    distance_mm.push(0);
                    status.push(255);
                }
                7 => {
                    distance_mm.push(-1);
                    status.push(0);
                }
                _ => {
                    distance_mm.push(if near_floor { 451 } else { 2800 });
                    status.push(if near_floor { 5 } else { 9 });
                }
            }
        }
    }
    TofReading {
        seq: 81896,
        at_us: 5_862_075_182,
        t_ns: 5_862_075_182_000,
        rows: 8,
        cols: 8,
        distance_mm,
        status,
    }
}

fn health() -> TofHealth {
    TofHealth {
        sensor: Some("VL53L8CX".to_owned()),
        unavailable: None,
        hz: 15,
        connected: true,
    }
}

fn main() {
    divan::main();
}

#[divan::bench]
fn to_json() -> usize {
    let reading = frame();
    let health = health();
    let depth = Depth::of(Some(&reading), &health, Path::new("/run/tofd/tof.sock"));
    serde_json::to_vec(black_box(&depth))
        .expect("a frame serialises")
        .len()
}

#[divan::bench]
fn with_no_sensor() -> usize {
    let health = TofHealth {
        sensor: None,
        unavailable: Some("no depth sensor on this board".to_owned()),
        hz: 0,
        connected: false,
    };
    let depth = Depth::of(None, &health, Path::new("/run/tofd/tof.sock"));
    serde_json::to_vec(black_box(&depth))
        .expect("an absence serialises")
        .len()
}
