# Docs

> **English** · [中文](zh-CN/pages.md)

| Question | Page |
|---|---|
| What is this? | [`../README.md`](../README.md) |
| Layers, vocabulary | [`architecture.md`](architecture.md) |
| Rates, gait windows, guard order | [`contracts.md`](contracts.md) |
| Tool behaviour, jobs, stop reasons | [`tools.md`](tools.md) |
| Panel routes and streams | [`panel.md`](panel.md) |
| ASR / TTS endpoints | [`voice.md`](voice.md) |
| Wake words | [`wake.md`](wake.md) |
| Deploy and cross-compile | [`deploy.md`](deploy.md) |
| Simulator, ports, dead zones | [`simulator.md`](simulator.md) |
| MCP clients | [`clients.md`](clients.md) |
| Training contract | [`interface.md`](interface.md) |

The source is the specification: `crates/agentd-mcp/src/catalog.rs` (names, descriptions, schemas),
`crates/agentd-panel/src/routes.rs` (routes), `crates/agentd-core/src/guard.rs` (guard order).

Chinese mirrors: [`zh-CN/pages.md`](zh-CN/pages.md), plus [`zh-CN/sim.md`](zh-CN/sim.md) and
[`zh-CN/web.md`](zh-CN/web.md) for the two source trees. `cargo xtask docs` checks links.
