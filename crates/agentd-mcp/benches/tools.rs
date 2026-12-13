//! What a tool call costs end to end: dispatch, argument parsing, the observation and the
//! sentence built from it. The fake daemon supplies real framing over a real socket.

use agentd_core::{Tof, Voice};
use agentd_mcp::tools::Tools;
use agentd_test_support::{Control, FakeOptions, spawn};
use serde_json::json;

fn main() {
    divan::main();
}

fn fixture() -> (tokio::runtime::Runtime, Tools, Control) {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    let (duck, control) = runtime.block_on(spawn(FakeOptions::default()));
    let tools = Tools::new(duck, Voice::silent(), None, Tof::absent("no depth sensor"));
    (runtime, tools, control)
}

#[divan::bench]
fn observe(bencher: divan::Bencher) {
    let (runtime, tools, _control) = fixture();
    bencher.bench_local(|| runtime.block_on(tools.call("observe", json!({}))).text.len());
}

#[divan::bench]
fn where_is(bencher: divan::Bencher) {
    let (runtime, tools, _control) = fixture();
    bencher.bench_local(|| runtime.block_on(tools.call("where", json!({}))).text.len());
}

#[divan::bench]
fn say(bencher: divan::Bencher) {
    let (runtime, tools, _control) = fixture();
    bencher.bench_local(|| runtime.block_on(tools.call("say", json!({"tag": "chirp"}))).text.len());
}

#[divan::bench]
fn unknown_tool(bencher: divan::Bencher) {
    let (runtime, tools, _control) = fixture();
    bencher.bench_local(|| runtime.block_on(tools.call("look", json!({}))).text.len());
}
