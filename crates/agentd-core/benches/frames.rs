use std::hint::black_box;

use agentd_core::ipc::parse_state;

const STATE: &str = include_str!("frames/state.json");

fn main() {
    divan::main();
}

#[divan::bench]
fn typed() -> usize {
    let state = parse_state(black_box(STATE)).expect("the captured frame parses");
    state.joints.len()
}

#[divan::bench]
fn through_a_value() -> usize {
    let value: serde_json::Value = serde_json::from_str(black_box(STATE)).expect("the captured frame parses");
    value["params"]["joints"].as_array().map_or(0, |joints| joints.len())
}

#[divan::bench]
fn is_a_state_frame() -> bool {
    agentd_core::ipc::is_state_frame(black_box(STATE))
}
