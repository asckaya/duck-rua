# Architecture

> **English** · [中文](zh-CN/architecture.md)

agentd is a robot-use agent harness: it turns a model decision into an action that ends, explains
itself, and can refuse. Aimed at one MicroDuck; the layering generalises.

## Layers

```
agent      MCP client · HTTP client · panel · agentd think
orchestration  catalog · dispatcher · skill loop (20 Hz) · guard
service    Duck (IPC/telemetry/guard) · Eyes · Voice
backend    robotd · mediad · tofd · mapd · MuJoCo · LLM/ASR/TTS
```

Crate boundaries enforce the split: `agentd-core` (no HTTP, MCP or schema) and `agentd-config` →
`agentd-mcp` (tools, transports, agent loop) → `agentd-panel` → `agentd` (bin). `agentd-wake` is a
separate branch.

## Vocabulary

| word | meaning |
|---|---|
| catalog | `CATALOG` in `crates/agentd-mcp/src/catalog.rs`, the 22 tools |
| tool spec | one `ToolDef`: name, description, JSON Schema |
| skill loop | `crates/agentd-core/src/motion/`, one call to its end at 20 Hz |
| primitive | one command: `robot.move`, `robot.head`, `robot.do` |
| guard | refusal before execution: `crates/agentd-core/src/guard.rs` |
| deadman | `robotd`'s 500 ms watchdog on a repeated velocity |
| job | a motion that outlives its tool call; `wait` collects it |
| stop | why an action ended |

## Rates

| layer | rate | carrier |
|---|---|---|
| model | 0.2–1 Hz | `tools/call` |
| skill loop | 20 Hz | `robot.move` re-sent |
| telemetry | 25 Hz | `robot.subscribe` |
| control | 50 Hz | inside `robotd` |

Moving tools return a job id at once. Detail: [`contracts.md`](contracts.md).

## Build units

One binary, four faces: `serve --mcp`, `serve --http`, `serve --web`, `think`; plus one-shot bench
commands. Features trim it: `-p agentd` 3.0 MB, `web,think,mcp` 9.8 MB, `https` adds C and 3 MB.

## Verification

| level | made of | proves |
|---|---|---|
| L1 | fake robotd in `agentd-test-support` | wiring, rates, guard order, convergence |
| L2 | `robotd --sim` + MuJoCo, `mediad`, `tofd` | physics, policies, falls |
| L3 | a real duck | servos, battery, network |

## Consistency

- The newest `robot.state` lives in a `watch`; `frame_age_ms > 500` or a closed IPC turns `gate`
  into `no_telemetry`.
- The connection reconnects on its own (500 ms doubling to 5 s) and keeps the same watch channels.
- `odom` resets at boot and drifts; the map frame is separate and never mixed in.
- `stop` bypasses the model and the skill loop.
- No authentication: the panel is reachable by whoever reaches the port.
