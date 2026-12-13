use std::hint::black_box;

use agentd_core::{Observation, Voice};
use agentd_test_support::{Control, FakeOptions, spawn};

fn main() {
    divan::main();
}

fn fixture() -> (tokio::runtime::Runtime, agentd_core::Duck, Control) {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    let (duck, control) = runtime.block_on(spawn(FakeOptions::default()));
    let settled = runtime.block_on(async {
        let mut rx = duck.state_rx();
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.wait_for(|s| s.is_some())).await.is_ok()
    });
    assert!(settled, "the fake daemon served a frame");
    (runtime, duck, control)
}

#[divan::bench]
fn gather(bencher: divan::Bencher) {
    let (runtime, duck, _control) = fixture();
    bencher.bench_local(|| {
        runtime.block_on(async { black_box(Observation::gather(&duck, Voice::silent().capability())) })
    });
}

#[divan::bench]
fn gather_and_serialise(bencher: divan::Bencher) {
    let (runtime, duck, _control) = fixture();
    bencher.bench_local(|| {
        let observation = runtime.block_on(async { Observation::gather(&duck, Voice::silent().capability()) });
        let body = serde_json::to_vec(&observation).expect("an observation serialises");
        black_box(body.len())
    });
}

#[divan::bench]
fn serialise(bencher: divan::Bencher) {
    let (runtime, duck, _control) = fixture();
    let observation =
        runtime.block_on(async { Observation::gather(&duck, Voice::silent().capability()) }).expect("an observation");
    bencher.bench_local(|| {
        let body = serde_json::to_vec(black_box(&observation)).expect("an observation serialises");
        black_box(body.len())
    });
}
