# The commands worth remembering. `just` reads this file; every recipe is also in the README, so
# this is convenience and not documentation. Recipes are deliberately one line each: a recipe with
# logic belongs in `xtask/`, where it is Rust, tested, and the same binary CI runs.

# What CI would run, in the order that fails fastest.
default: fmt-check fmt-toml-check lint matrix test typos web-check docs-check deny

build:
    cargo build --all-features

# The walking binary: no C in the dependency graph, so a rustup target is the whole toolchain.
arm:
    RUSTFLAGS="-C linker=rust-lld" cargo build --release --target aarch64-unknown-linux-musl -p agentd
    @ls -l target/aarch64-unknown-linux-musl/release/agentd | awk '{print $$5" bytes"}'

# `nextest` when it is installed (a process per test, so one leak cannot hide another), `cargo
# test` otherwise. Both run the same suite; the recipe is one line either way.
test:
    #!/bin/sh
    if command -v cargo-nextest >/dev/null 2>&1; then
        cargo nextest run --workspace --all-features
    else
        cargo test --workspace --all-features
    fi

# Every feature combination that ships has to compile on its own: `web` without `think`, `wake`
# without `web`, and the bare walking binary with nothing at all.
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

# The three paths that run while a person is watching: a state frame off the socket, a camera
# frame through the scaler, a depth frame through the serialiser. Numbers, not vibes.
bench:
    cargo bench -p agentd-core --bench frames
    cargo bench -p agentd-mcp --features camera --bench pictures
    cargo bench -p agentd-panel --bench depth

# Spelling, in a repository where half the prose is Chinese and the other half is English.
typos:
    typos

# TOML: one style, decided in `.taplo.toml`.
fmt-toml:
    taplo fmt
fmt-toml-check:
    taplo fmt --check

# Licences, advisories, and the rule that a version is written once.
deny:
    cargo deny check

# A dependency nobody names is a dependency nobody updates. Needs `cargo install cargo-machete`.
# `--skip vendor`: the submodule has its own dependencies and its own maintenance; a finding there
# is a change to make upstream, not one to paper over here.
deps:
    cargo machete --skip vendor

lint:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

# A fake robotd: the real protocol, the real deadman, no physics.
fake:
    cargo run -p agentd --features fake --bin fake-robotd -- /tmp/duck.sock

demo:
    cargo xtask demo

# MuJoCo body + robotd --sim. `just sim setup` first.
sim mode="up":
    cargo xtask sim {{mode}}

# The whole thing: simulation, both pictures, the panel, and fake models if no key is configured.
try down="":
    cargo xtask try {{ if down == "down" { "--down" } else { "" } }}

# Does the wake word hear the wake word — and nothing else? `just wake-test --socket /tmp/x.sock`.
wake-test *args:
    cargo xtask wake-test {{args}}

# The duck's systemd user unit: `just service restart listen`.
service action="status" unit="panel":
    cargo xtask service {{action}} {{unit}}

# Build for the duck and copy the binary, the settings and (with wake) the models on.
deploy *args:
    cargo xtask deploy {{args}}

# The panel is React; the built html is committed so `cargo` never needs node.
web:
    cd web && bun install && bun run build

# CI: the committed html must be what `web/` builds right now.
web-check:
    cd web && bun install --frozen-lockfile && bun run build
    git diff --exit-code -- crates/agentd-panel/assets/index.html

# Python: one pyproject, no requirements file.
sim-check:
    cd sim && uv sync --frozen && uv run python -c "import mujoco, onnxruntime, microduck_sim"

# Every .md must be reachable from README.md or docs/README.md, and no relative link may dangle.
docs-check:
    cargo xtask docs

# Everything, including the two checks that need node and uv.
ci: fmt-check fmt-toml-check lint matrix test typos deny sim-check web-check docs-check
