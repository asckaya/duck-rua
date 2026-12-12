# agentd

The RUA harness for MicroDuck — a robot-use agent. The model decides. The harness turns a decision
into an action that ends, explains itself, and can refuse.

> **English** · [中文](docs/zh-CN/README.md)

```
agent (LLM / MCP client / panel)   0.2–1 Hz
        │  22 tools
orchestration (catalog · dispatcher · skill loop · guard)   20 Hz
        │  duck IPC
service (Duck · Eyes · Voice)
        │  Unix socket · HTTP · TCP
backend (robotd · mediad · tofd · MuJoCo · LLM / ASR / TTS)
```

`robot.move` is a notification with a 500 ms deadman: a velocity has to be repeated to keep going,
and stops on its own if you stop sending it. The skill layer resends at 20 Hz. The moving tools
answer with a job id immediately; `wait` collects the result (20 s by default).

## Three ways in

The protocol crate comes out of a submodule, so clone with `--recurse-submodules` (or run
`git submodule update --init` once) before the first build.

| What you want | Command | Needs |
|---|---|---|
| Watch how it works | `cargo xtask demo` | Rust |
| Make a duck walk, talk and see | `cargo xtask try` | `uv sync` (in `sim/`) |
| Let Claude / a phone / another agent drive it | `serve --mcp` / `serve --http` | the same, or a real duck |

`cargo xtask demo` starts a fake `robotd` (real protocol, real framing, real 500 ms deadman) and
walks all 22 tools, including one call that gets refused. `cargo xtask try` starts the MuJoCo duck,
`mediad` (head camera + third-person view) and the web panel; with no model configured it uses
`scripts/fake-llm.py` and `scripts/fake-speech.py`.

The whole surface has an end-to-end check against the live MuJoCo stack:
`cargo xtask sim up` once, then `cargo xtask sim e2e` (23 checks: stand, rest, wake, seat, map
frame, head, a twist prefix, a named place, volume, face, reboot).

```sh
cargo xtask try            # http://<this machine>:8770
cargo xtask try --down
```

## Where it stands

| | |
|---|---|
| 22 tools: `observe where see scan head step goto place drive act wait cancel stop say speak settle play face volume posture mode autonomy` | verified on L1, in simulation, and on a real duck |
| Guard chain: `fallen yielded taken disabled not_homed low_battery blocked timeout` | the order *is* the code |
| MCP stdio / streamable HTTP, both from one `catalog.rs` | end-to-end tests |
| Web panel: two pictures, telemetry, skill buttons, voice, transcript | `serve --web` |
| `think`: a built-in agent loop | `agentd think "…"` |
| ASR / TTS: OpenAI-compatible endpoints, deployable separately | run against real models |
| Static musl aarch64 binary, 10.7 MB (`web,think,mcp`); `wake` targets gnu at 10.8 MB (it needs libc) | running on a real duck |
| Verified at three levels: MuJoCo / real duck / L1 | see [`docs/simulator.md`](docs/simulator.md) |

## Quick start

```sh
cargo test --workspace --all-features
cargo xtask demo
cargo xtask sim setup && cargo xtask try
```

For the board:

```sh
just arm        # a static aarch64-unknown-linux-musl binary
just matrix     # six feature combinations
```

## Docs

| File | What is in it |
|---|---|
| [`docs/architecture.md`](docs/architecture.md) | The five layers, the vocabulary, the rates, the build and deploy units |
| [`docs/contracts.md`](docs/contracts.md) | Rates, gait windows, guard order, the tool surface, the build |
| [`docs/tools.md`](docs/tools.md) | The 22 tools and the guard order |
| [`docs/panel.md`](docs/panel.md) | The panel, the two pictures, `multipart` video |
| [`docs/voice.md`](docs/voice.md) | ASR/TTS endpoints and what was measured |
| [`docs/wake.md`](docs/wake.md) | Wake words (the example is 小鸭), the model, how to test them |
| [`docs/deploy.md`](docs/deploy.md) | Deploying to a real duck, cross-compiling, who is driving |
| [`docs/simulator.md`](docs/simulator.md) | L1/L2/L3, ports, platform differences |
| [`docs/clients.md`](docs/clients.md) | The two MCP transports |
| [`sim/README.md`](sim/README.md) | The vendored simulator sources and where the licences end |
| [`web/README.md`](web/README.md) | Panel sources and what the design is trying to do |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | The rules for changing this repository |

Every page also exists in Chinese under [`docs/zh-CN/`](docs/zh-CN/). The two trees are kept
side by side: a change to one is a change to both.

## Layout

```
crates/agentd-core          IPC, guard, skill loop, observation
crates/agentd-config        agentd.toml: where the settings live, and what is in them
crates/agentd-mcp           tool semantics, catalog, the MCP / HTTP face, the agent loop
crates/agentd-panel         the panel: page, two pictures, SSE
crates/agentd               one binary: observe / where / step / goto / act / stop / serve / think / wake / listen
crates/agentd-wake          wake words and segmentation: sherpa-onnx keywords, silero-vad
crates/agentd-test-support  the L1 fake robotd, sharing one `Duck` with production
crates/agentd-panel/assets  front-end build output (one html file, emptied on build)
crates/agentd-panel/pages   hand-written pages (OpenAPI's docs.html); the build leaves them alone
web/                        panel sources (React + TS + Vite)
sim/                        the MuJoCo body sources + pyproject.toml / uv.lock
vendor/microduck            submodule: the protocol crate, the daemons, and what the sim builds
vendor/microduck_rl         submodule: MJCF, meshes, scenes (CC-BY-NC-SA), and the training tree
xtask/                      every repository command: sim, demo, try, wake-test, service, deploy,
                            docs — `cargo xtask <name>`
scripts/                    the two Python fakes, fake-llm.py and fake-speech.py
deploy/                     systemd units, MCP client configuration
docs/                       the table above
```

There is no such thing as "the one config file" at the root: each check reads one filename, so six
tools are six files, and merging any two of them only makes one of them fail silently.

| File | Who reads it |
|---|---|
| `Cargo.toml` / `Cargo.lock` | cargo (the workspace root) |
| `rust-toolchain.toml` | rustup: the version plus two cross targets |
| `rustfmt.toml` | `cargo fmt`'s wrapping and indentation |
| `.cargo/config.toml` | the cross-compile rpath (for `wake`'s `.so`) |
| `deny.toml` | `cargo-deny`: licences and security advisories |
| `_typos.toml` | `typos`: the spell-check allowlist (the `_` prefix is one of its three legal names, which is why it sorts first in `ls`) |
| `.taplo.toml` | `taplo`: formatting for every TOML in the tree |
| `.editorconfig` | the editor: the only cross-language whitespace rule |
| `justfile` | `just`: the sequence of commands CI runs |

## Licence

Apache-2.0 (`LICENSE`). The vendored simulator sources are Apache-2.0 as well; the robot
description is CC-BY-NC-SA-4.0 and lives in its own repository, pinned as the submodule
`vendor/microduck_rl`. Item by item: [`NOTICE.md`](NOTICE.md).
