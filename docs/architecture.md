# The architecture of agentd

> **English** · [中文](zh-CN/architecture.md)

agentd is a robot's **RUA harness** (robot-use agent harness): it turns the model's judgement into
physical action that ends, explains itself, and can refuse. It is aimed at one MicroDuck, but the
layering and the vocabulary are those of a general RUA — a different robot replaces the service and
backend layers and nothing else.

## 1. Layers

```
┌─ agent layer ────────────────────────────────────────────────┐
│  MCP client · HTTP client · web panel · agentd think (built-in loop) │
└──────────────────────────┬───────────────────────────────────┘
                           │  22 tool calls (JSON, around 1 Hz)
┌─ orchestration layer ────┴───────────────────────────────────┐
│  catalog (tool spec) · dispatcher · skill loop (20 Hz) · guard │
└──────────────────────────┬───────────────────────────────────┘
                           │  duck IPC (JSON-RPC, 25 Hz telemetry)
┌─ service layer ──────────┴───────────────────────────────────┐
│  Duck (IPC/telemetry/guard) · Eyes (camera) · Voice (ASR/TTS) │
└──────────────────────────┬───────────────────────────────────┘
                           │  Unix socket · HTTP · TCP
┌─ backend layer ──────────┴───────────────────────────────────┐
│  robotd · mediad · tofd (a real duck) / robotd --sim + MuJoCo (sim) │
│  LLM / ASR / TTS: OpenAI-compatible endpoints                 │
└──────────────────────────────────────────────────────────────┘
```

The code boundaries are crate boundaries, and the compiler keeps them: `agentd-core` (the
hardware-independent half of service + orchestration) and `agentd-config` (settings) → `agentd-mcp`
(the tool layer and the agent layer) → `agentd-panel` (the panel, a client of mcp) → `agentd` (the
bin); `agentd-wake` is a separate branch (sherpa-onnx and silero, used only by `listen`).
`agentd-core` knows nothing of HTTP, MCP or JSON Schema.

## 2. Vocabulary

| word | what it means in this repository |
|---|---|
| harness | the whole of agentd: the thing that strings tool dispatch, execution and feedback together |
| toolkit / catalog | `CATALOG` in `crates/agentd-mcp/src/catalog.rs`, the single source of truth for the 22 tools |
| tool spec | one `ToolDef`: name, description, JSON Schema |
| agent runtime | an external MCP client, or the built-in `agentd think` |
| skill loop | `crates/agentd-core/src/motion/`, which runs one tool call to its end at 20 Hz |
| primitive | a single-step command such as `robot.move` / `robot.head` / `robot.do` |
| guard | the refusal before execution: `crates/agentd-core/src/guard.rs` |
| deadman | `robotd`'s 500 ms watchdog: a velocity has to keep being re-sent |
| snapshot | the telemetry, pose and frame age read by one `observe` |
| outcome | a tool's return: `text` + `failed` + images; `stop` is why the action ended |

## 3. The rate contract

| layer | rate | carrier |
|---|---|---|
| the agent (model) | 0.2–1 Hz | `tools/call` |
| the skill loop | 20 Hz (50 ms) | `robot.move` re-sent, ten times the margin on a 500 ms deadman |
| telemetry | 25 Hz | `robot.subscribe` |
| control | 50 Hz | inside `robotd` |

A moving tool returns a job id at once; `wait` defaults to 20 s and accepts 1–120 s. `stop` consults
neither the skill loop nor the model.

## 4. The tool layer

22 tools, four families:

- **Perception**: `observe` (one read of everything: pose, voltage, policy, who is driving, why a
  command would be refused, depth, gamepad, map), `where` (odom or map), `see` (returns an image
  and when it was taken, recognition is the model's), `scan` (turn around, up to four pictures),
  `head` (the four head joints, straight)
- **Motion**: `step` (body frame, metres and radians), `goto` (odom or map), `place` (named places),
  `drive` (a fixed twist, or a chunked prefix), `wait` / `cancel` (collect a job's result, stop it)
- **Body**: `act` (a one-shot skill, its name read at runtime, optionally aimed), `posture` (a
  standing pose offset), `mode` (walk / roller, and `roller` needs a `roller_*` in the skill table),
  `autonomy` (hand the body to `autod`)
- **Sound and face**: `say` (the built-in effects), `speak` (synthesise a sentence through the duck's
  own speaker), `settle` (wake / rest / limp / reboot), `play` (soccer / theremin / chorale / laser),
  `face` (mouth, lamp colour and brightness), `volume`, `stop`

Every tool's return carries a `stop` reason (`reached` / `timeout` / `fallen` / `taken` / …) and a
`hint` that says what the next sentence should be. `the tool call succeeded`, `the action was
executed` and `the task was achieved` are three different things, and the return keeps them apart:
`failed` says it did not arrive or did not complete, `stop` says how the action ended, `executed`
says whether the duck actually drove (`reached` may be `none` — it was inside the tolerance all
along).

## 5. The browser and the terminal are the same set of tools

`serve --web`, `serve --mcp`, `serve --http` and `think` share `CATALOG` and one dispatcher, so a
panel button and a model call take the same code path.

The panel and `/mcp` may share a port (`--web --http <addr>`), one address per duck.

## 6. Build units

One bin, four faces: `serve --mcp` (stdio), `serve --http` (streamable HTTP), `serve --web` (the
panel, which may mount `/mcp`), and `think --goal`; plus the bench commands `observe / where / goto /
step / walk / act / stop`.

The binary is trimmed by feature:

| build | size | C toolchain |
|---|---|---|
| `-p agentd` | 3.0 MB | no |
| `--features web,think,mcp` | 9.8 MB | no |
| `--features https` | 12.9 MB | yes |

`justfile`'s `matrix` builds six feature combinations. Release uses thin LTO and one codegen unit and
does not `strip`: a panic on the board has to be able to name its function in the journal.

## 7. Deploy units

The board gains one process: `~/agentd/bin/agentd`, with `~/.config/agentd/agentd.toml` (`0600`).
Starting at boot uses `deploy/agentd.service` (its own user, `Restart=always`, no hard dependency on
`robotd.service`). An upgrade is a new binary and a restart; a rollback is `rm -rf ~/agentd
~/.config/agentd`.

## 8. Three levels of verification

| level | what it is made of | what it proves |
|---|---|---|
| L1 | `agentd-test-support`'s fake robotd (the real protocol, the real framing, the real deadman, a configurable dead zone) | the wiring, the rates, the guard order, convergence |
| L2 | `robotd --sim` + MuJoCo, `mediad --sim-camera`, `tofd --sim` | real physics, real policies, falling over and getting up |
| L3 | a real duck (`192.0.2.10`, `Host duck`) | real servos, a real battery, a real network |

L1's fake daemon and production share the same `Duck` client; it can simulate the gait dead zone
(`FakeOptions::gait_floor`), so "the command is too slow and the policy stands still" is caught at
L1.

## 9. Observation and consistency

- `robot.subscribe {hz: 25}` pushes `robot.state`; `Duck` keeps the latest frame in a `watch`
  channel and subscribers only read the latest.
- `observe` carries `frame_age_ms`; when the frame age passes `telemetry_stale` (500 ms) or the IPC
  closes, `gate` returns `no_telemetry` and no decision is made on a frozen frame.
- After the connection drops, `Duck` reconnects on its own (from 500 ms, doubling to 5 s), rebuilds
  the subscription and carries on publishing on the same pair of `watch` channels, so the process
  holding the `Duck` need not restart; state is cleared while it reconnects and `gate` reports
  `no_telemetry`.
- `where` returns `frame: "odom"`: the origin is fixed at boot, the x axis is the heading at that
  moment, it resets every boot, and it drifts.
- The two frames are never mixed: `goto` eats odom only; `mapd`'s map frame is a separate one
  (disabled here).

## 10. The safety boundary

- The guard chain is evaluated in a fixed order, and any hit stops before it answers (`yielded` and
  `taken` only answer, they do not stop).
- Standing aside includes keeping quiet: `robotd` is last-writer-wins, and sending `robot.stop` would
  be taking the wheel.
- `stop` is a local bypass: it consults neither the model nor the skill loop.
- The panel binds `0.0.0.0:8770` by default and `/mcp` binds whatever `--http` was given; startup
  prints one line with the address to reach it, and there is no authentication built in.
