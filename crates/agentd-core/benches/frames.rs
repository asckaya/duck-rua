//! The parse every frame of the robot's state costs.
//!
//! The daemon pushes `robot.state` at 25 Hz, so this runs twenty-five times a second for as long
//! as the panel is open. `parse_state` goes straight into the typed frame; the `Value` path is
//! what anything unknown pays, and it is here as the yardstick — the point of the fast path is
//! that the number on the left stays well under the number on the right.
//!
//! `frames/state.json` is a real frame captured from the simulator: 4.6 kB, every field the
//! daemon fills.

use std::hint::black_box;

use agentd_core::ipc::parse_state;

/// A captured `robot.state` frame, so the numbers describe the real shape rather than a fixture
/// somebody typed.
const STATE: &str = include_str!("frames/state.json");

fn main() {
    divan::main();
}

#[divan::bench]
fn typed() -> usize {
    let state = parse_state(black_box(STATE)).expect("the captured frame parses");
    // Touch the result so the parse cannot be optimised away.
    state.joints.len()
}

#[divan::bench]
fn through_a_value() -> usize {
    let value: serde_json::Value =
        serde_json::from_str(black_box(STATE)).expect("the captured frame parses");
    value["params"]["joints"]
        .as_array()
        .map_or(0, |joints| joints.len())
}

#[divan::bench]
fn is_a_state_frame() -> bool {
    agentd_core::ipc::is_state_frame(black_box(STATE))
}
