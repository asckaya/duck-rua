# agentd

The RUA harness for MicroDuck. The model decides; the harness turns a decision into an action that
ends, explains itself, and can refuse.

> **English** · [中文](docs/zh-CN/README.md)

```
agent (LLM / MCP client / panel)          0.2–1 Hz
  │ 22 tools
orchestration (catalog · dispatcher · guard)  20 Hz
  │ duck IPC
service (Duck · Eyes · Voice)
  │ Unix socket · HTTP · TCP
backend (robotd · mediad · tofd · mapd · MuJoCo · LLM / ASR / TTS)
```

`robot.move` is a notification with a 500 ms deadman. Motion tools return a job id; `wait` collects
the result. `stop` bypasses everything.

## Three ways in

Clone with `--recurse-submodules` (or `git submodule update --init`) first.

| Goal | Command | Needs |
|---|---|---|
| Watch it work | `cargo xtask demo` | Rust |
| Make a duck walk, talk, see | `cargo xtask try` | `uv sync` in `sim/` |
| Let Claude / a phone / an agent drive | `serve --mcp` / `serve --http` | the same, or a real duck |
| Train a policy against the tools | `uv sync` in `python/rua_env` | Rust + `uv` |

```sh
cargo test --workspace --all-features
cargo xtask demo
cargo xtask sim setup && cargo xtask try    # http://<host>:8770
just arm                                    # static aarch64 musl binary
```

E2E: `cargo xtask sim up`, then `cargo xtask sim e2e`.

## Where it stands

| | |
|---|---|
| 22 tools | verified on L1, in simulation, on a real duck |
| guard chain | `fallen yielded taken disabled not_homed low_battery blocked timeout` |
| MCP stdio / HTTP | one catalog, end-to-end tests |
| panel | pictures, telemetry, skills, voice, transcript |
| `think` | built-in agent loop |
| ASR / TTS | OpenAI-compatible endpoints |
| binary | 10.7 MB musl aarch64 (`web,think,mcp`) |

## Docs

| File | What |
|---|---|
| [`docs/architecture.md`](docs/architecture.md) | layers, vocabulary |
| [`docs/contracts.md`](docs/contracts.md) | rates, gait windows, guard order |
| [`docs/tools.md`](docs/tools.md) | jobs, stop reasons |
| [`docs/panel.md`](docs/panel.md) | panel and streams |
| [`docs/voice.md`](docs/voice.md) | ASR/TTS |
| [`docs/wake.md`](docs/wake.md) | wake words |
| [`docs/deploy.md`](docs/deploy.md) | deploy, cross-compile |
| [`docs/simulator.md`](docs/simulator.md) | L1/L2/L3, ports |
| [`docs/clients.md`](docs/clients.md) | MCP transports |
| [`docs/interface.md`](docs/interface.md) | training contract |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | repository rules |

Chinese: [`docs/zh-CN/`](docs/zh-CN/README.md).

## Layout

```
crates/agentd-core          IPC, guard, skill loop, observation
crates/agentd-config        agentd.toml
crates/agentd-mcp           tools, catalog, MCP / HTTP, agent loop
crates/agentd-panel         page, pictures, SSE
crates/agentd               one binary
crates/agentd-wake          wake words, VAD
crates/agentd-test-support  fake robotd
crates/puppet               fake duck farm
web/                        panel sources
sim/                        MuJoCo body sources
vendor/microduck            protocol, daemons (submodule)
vendor/microduck_rl         MJCF, meshes (submodule)
xtask/                      cargo xtask <name>
docs/                       the table above
```

## Licence

Apache-2.0 (`LICENSE`). Robot description is CC-BY-NC-SA-4.0 in `vendor/microduck_rl`. Details:
[`NOTICE.md`](NOTICE.md).
