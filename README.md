# agentd
RUA harness for MicroDuck: an LLM/MCP/panel decides, tools turn decisions into bounded actions, guard refuses unsafe ones.
[中文](docs/zh-CN/README.md) · [Docs](docs/README.md)
```sh
cargo test --workspace --all-features
cargo xtask demo
cargo xtask sim setup && cargo xtask try    # http://<host>:8770
just arm                                    # aarch64 musl static binary
```
`serve --mcp` gives stdio MCP; `serve --http HOST:PORT` serves MCP over HTTP; `serve --web --addr HOST:PORT` serves the panel (add `--http` to share its port with MCP). Motion tools return a job id; `wait` collects it; `stop` always wins.
## Layout
- `crates/agentd-core` IPC, guard, motion, observation, depth, speech.
- `crates/agentd-config` `agentd.toml` + `SOUL.md`.
- `crates/agentd-mcp` catalog, tools, MCP/HTTP/OpenAI loop, speech client, camera.
- `crates/agentd-panel` panel page, frames, audio, settings, SSE.
- `crates/agentd` CLI and daemon entry; `crates/agentd-wake` wake/VAD.
- `crates/agentd-test-support`, `puppet`, `rua-native`, `xtask`; `web/`, `sim/`, `vendor/microduck*`.
## Docs
[Architecture](docs/architecture.md) · [Contracts](docs/contracts.md) · [Tools](docs/tools.md) · [Panel](docs/panel.md) · [Voice](docs/voice.md) · [Wake](docs/wake.md) · [Deploy](docs/deploy.md) · [Simulator](docs/simulator.md) · [Clients](docs/clients.md) · [Interface](docs/interface.md)
[Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [web notes](web/README.md) · [sim notes](sim/README.md) · [rua_env](python/rua_env/README.md) · [Licence](NOTICE.md). Apache-2.0; robot description CC-BY-NC-SA-4.0.
