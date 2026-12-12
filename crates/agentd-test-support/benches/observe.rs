//! What one observation costs, end to end.
//!
//! This is the read every tool call starts with and the panel makes once per second per tab, so
//! it is the one number that describes the whole read path: seven cached watch reads, the depth
//! band over the head sensor, the guard's verdict, and the `Arc` shares that replaced the
//! per-call clones. The fake daemon speaks the real protocol over a real socket, so the cost of
//! the frame pump is in the measurement rather than assumed away.

use std::hint::black_box;

use agentd_core::{Observation, Voice};
use agentd_test_support::{Control, FakeOptions, spawn};

fn main() {
    divan::main();
}

/// A duck with a frame already in hand, and the runtime that pumps it.
fn fixture() -> (tokio::runtime::Runtime, agentd_core::Duck, Control) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let (duck, control) = runtime.block_on(spawn(FakeOptions::default()));
    // The first frame is what makes an observation possible; waiting for it here keeps the
    // measurement about gathering, not about the connect handshake.
    let settled = runtime.block_on(async {
        let mut rx = duck.state_rx();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            rx.wait_for(|s| s.is_some()),
        )
        .await
        .is_ok()
    });
    assert!(settled, "the fake daemon served a frame");
    (runtime, duck, control)
}

#[divan::bench]
fn gather(bencher: divan::Bencher) {
    let (runtime, duck, _control) = fixture();
    bencher.bench_local(|| {
        runtime
            .block_on(async { black_box(Observation::gather(&duck, Voice::silent().capability())) })
    });
}

#[divan::bench]
fn gather_and_serialise(bencher: divan::Bencher) {
    let (runtime, duck, _control) = fixture();
    bencher.bench_local(|| {
        let observation =
            runtime.block_on(async { Observation::gather(&duck, Voice::silent().capability()) });
        let body = serde_json::to_vec(&observation).expect("an observation serialises");
        black_box(body.len())
    });
}

#[divan::bench]
fn serialise(bencher: divan::Bencher) {
    let (runtime, duck, _control) = fixture();
    let observation = runtime
        .block_on(async { Observation::gather(&duck, Voice::silent().capability()) })
        .expect("an observation");
    bencher.bench_local(|| {
        let body = serde_json::to_vec(black_box(&observation)).expect("an observation serialises");
        black_box(body.len())
    });
}
