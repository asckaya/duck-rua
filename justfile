
default: fmt-check fmt-toml-check lint matrix test typos web-check docs-check deny

build:
    cargo build --all-features

arm:
    RUSTFLAGS="-C linker=rust-lld" cargo build --release --target aarch64-unknown-linux-musl -p agentd
    @ls -l target/aarch64-unknown-linux-musl/release/agentd | awk '{print $$5" bytes"}'

test:
    #!/bin/sh
    if command -v cargo-nextest >/dev/null 2>&1; then
        cargo nextest run --workspace --all-features
    else
        cargo test --workspace --all-features
    fi

matrix:
    #!/bin/sh
    set -eu
    for features in "" "web" "think" "mcp" "web,think,mcp" "web,think,mcp,wake"; do
        if [ -z "$features" ]; then
            echo "== no features"
            cargo check -p agentd --all-targets
        else
            echo "== $features"
            cargo check -p agentd --all-targets --features "$features"
        fi
    done

bench:
    cargo bench -p agentd-core --bench frames
    cargo bench -p agentd-mcp --features camera --bench pictures
    cargo bench -p agentd-panel --bench depth
    cargo bench -p agentd-mcp --bench tools

typos:
    typos

fmt-toml:
    taplo fmt
fmt-toml-check:
    taplo fmt --check

deny:
    cargo deny check

deps:
    cargo machete --skip vendor

lint:
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo clippy --manifest-path crates/rua-native/Cargo.toml -- -D warnings

fmt:
    cargo fmt -p agentd -p agentd-config -p agentd-core -p agentd-mcp -p agentd-test-support -p agentd-panel -p agentd-wake -p agentd-puppet -p xtask
    cargo fmt --manifest-path crates/rua-native/Cargo.toml

fmt-check:
    cargo fmt -p agentd -p agentd-config -p agentd-core -p agentd-mcp -p agentd-test-support -p agentd-panel -p agentd-wake -p agentd-puppet -p xtask -- --check
    cargo fmt --manifest-path crates/rua-native/Cargo.toml -- --check

fake:
    cargo run -p agentd --features fake --bin fake-robotd -- /tmp/duck.sock

demo:
    cargo xtask demo

sim mode="up":
    cargo xtask sim {{mode}}

try down="":
    cargo xtask try {{ if down == "down" { "--down" } else { "" } }}

wake-test *args:
    cargo xtask wake-test {{args}}

service action="status" unit="panel":
    cargo xtask service {{action}} {{unit}}

deploy *args:
    cargo xtask deploy {{args}}

web:
    cd web && bun install && bun run build

web-check:
    cd web && bun install --frozen-lockfile && bun run build
    git diff --exit-code -- crates/agentd-panel/assets/index.html

sim-check:
    cd sim && uv sync --frozen && uv run python -c "import mujoco, onnxruntime, microduck_sim"

docs-check:
    cargo xtask docs

ci: fmt-check fmt-toml-check lint matrix test typos deny sim-check web-check docs-check