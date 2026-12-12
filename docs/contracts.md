# Contracts

> **English** · [中文](zh-CN/contracts.md)

These numbers and these orders are the interface, not a suggestion. Changing one changes behaviour,
and it changes with its tests.

## Rates

| step | rate | notes |
|---|---|---|
| the agent (model) | 0.2–1 Hz | one `tools/call` |
| the skill loop | 20 Hz / 50 ms | re-sends `robot.move`; `deadman` is 500 ms, ten times the margin |
| telemetry | 25 Hz | `robot.subscribe` |
| control | 50 Hz | inside `robotd` |
| the panel | head camera 8.7 fps, simulated view 10 fps | `multipart/x-mixed-replace` |

`robot.move` is a notification (no id). `robot.stop` is a call and can wait for a receipt.

## The gait band

Below the floor the policy stands still; it does not walk slowly. Both ends of the band are hard
edges: `Law` uses `floor()` so that it either asks for no forward motion or asks for a speed that
moves.

| commanded vx | displacement in 4 s |
|---|---|
| 0.10 | 0.0055 m |
| 0.15 | 0.012 m |
| 0.20 | 0.461 m |
| 0.25 | 0.689 m |
| 0.30 | 0.786 m |
| 0.40 | 0.928 m |

| commanded vyaw | turn rate over 1.2 s |
|---|---|
| 0.8 | 0.002 rad/s |
| 1.1 | 0.018 rad/s |
| 1.2 | 0.243 rad/s |
| 1.3 | 0.316 rad/s |
| 1.6 | 0.888 rad/s |

**The simulated floor is higher than the duck's**: the same `drive` in simulation moves 6–8 mm at
`vx 0.18 / 0.22` (`stalled` within 0.5 s), 0.191 m at `0.26` and 0.240 m at `0.28` — the edge falls
between 0.22 and 0.26. The tables above are **on the robot**. `drive` is open loop at a set speed, so
landing in the dead zone means standing still; `step` and `goto` are closed loop and push the command
up with a floor above it. Which is why `drive` says exactly this in its `stalled` message.

`Law::default()`: `k_linear 1.6`, `k_yaw 2.2`, `max_vx 0.35`, `min_vx 0.22`, `max_vy 0.12`,
`max_vyaw 1.8`, `min_vyaw 1.25`, `rotate_first_rad 0.7`. `goto`/`step` tolerate 5 cm and 0.12 rad,
timing out at 20 s by default, 1–120 s if you ask.

A posture offset (`robot.pose`, `active: true`) makes the daemon **stop walking**: in
`robotd/src/control.rs`'s `step()`, `if body_active { c.twist = [0.0; 3]; }`, and it switches to the
stand network (the comment in `intents.rs` says "Standing body pose"). So `posture` is a standing
pose, not an offset layered on top of walking; before walking, `posture {active:false}`, or the
command is accepted, the duck stands still, and it ends as `stalled`.

`Law::for_mode(mode)` makes the law follow the mode `robot.policies` reports: `walk` is the
**measured** set above, and `roller` is another — `k_linear 1.8`, `k_yaw 2.2`, `max_vx 0.30`,
`min_vx 0`, `max_vy 0`, `max_vyaw 1.6`, `min_vyaw 0`, `rotate_first_rad 0.5`. Wheels have no gait
dead zone, so the floor is 0 rather than 0.22; a two-wheel balance cannot strafe, so `max_vy` is 0.

**These numbers have not been measured on wheels yet**, and their ceilings are no higher than the
walking values above.

The `mode` tool reads the skill table before calling `robot.setMode`: a name containing `roller_*`
(`roller_spin`, `roller_stand` on a real duck) is allowed, anything else is refused with the list of
skills this duck actually has. Accepting the name is not the same as having wheels: the simulated
duck accepts `setMode roller` and falls over at once.

## Guard order

`check()` in `crates/agentd-core/src/guard.rs` is evaluated in this order, and the first hit
returns:

1. `fallen`
2. `yielded` (`pad_holding`)
3. `yielded` (`pad_released < pad_handback`, 1500 ms by default)
4. `taken` (`autonomous`)
5. `taken` (`other_driver`)
6. `disabled` (`robot.policies` says `enabled: false`: nothing will drive it)
7. `not_homed` / `unknown` (`homing_grace`, 6 s by default; nothing is sent while waiting)
8. `low_battery` (6.9 V by default)
9. `blocked` (ahead < 0.25 m and vx > 0; not enforced when `front_stop_m` is `None`)
10. the caller timed out / cancelled / panicked → `robot.stop()`

Items 2–6 **send nothing at all**: `robotd` is last-writer-wins, and sending `robot.stop` would be
taking the wheel.

`disabled` is read from `robot.policies`, not inferred from a silent `robot.do`: a robot with
`[policy] enabled = false` is a bench robot, and `not_homed`'s "wait for the rise" would be advice
to wait for something nobody asked for. `settle wake` on such a robot powers the joints and says so
instead of pretending the policy started.

## Starting the body

`robot.init` powers the joints and ramps to the home pose; it does not start the walking policy.
`robot.enable { on: true }` is what a cold `robotd` needs before `robot.move`/`robot.do`, and a
seated duck stays seated until `robot.do sit_toggle`. `settle wake` does all three in that order
(`enable`, `init`, and `sit_toggle` if `robot.policies.sitting`), which is why it — not `init`
alone — is the command that makes a rested duck walkable.

### Turning sends no forward motion

Inside the tolerance with only the heading left to fix, the linear speed goes to zero: a turn is a
turn. Left non-zero, the residual position error becomes a forward component through the `min_vx`
floor, the duck arcs around the target, the distance stops improving, and it ends as `stalled`.

## How an action ends, and who it belongs to

| criterion | value | meaning |
|---|---|---|
| stalled | best progress over 6 ticks < 2 mm | the command is fine, the legs did not move → `stalled` |
| diverging | 3 ticks in a row at least 2 cm further away | chasing a drifting coordinate → `diverging` |
| preempted | `Lease::cancelled()` | the wheel was taken → `preempted` |

- **One `Resource`, one owner**: every moving action in `jobs.rs` shares the same one, and a second
  action queues for the wheel.
- **Progress is judged only on a tick that actually sent a command**: waiting to get up does not
  count as stalled.
- **`Report.executed`** is `none` / `some` / `unknown`; `Report.stop_confirmed` says whether the stop
  got a receipt.
- **Preemption**: `cancel`, `stop`, WASD on the panel. The gamepad, `autod` and another `agentd`
  process do not preempt — they end an action as `yielded` / `taken`. A preempted action writes no
  new twist.

## Observation

- There is no battery in `robot.state`; `volts` comes from `robot.health`, polled every 2 s.
- `frame_age_ms > telemetry_stale` (500 ms), or the IPC closing, makes `gate` `no_telemetry`.
- `homed` has three values: `true` / `false` / `null` (the daemon has not answered yet). `null` is
  not `false`.
- `where`'s `frame` is always `odom`: the origin is fixed at boot, the x axis is the heading at that
  moment, it resets every boot, and it drifts.

## Logs

`tracing`, to stderr, one line per event — stdout belongs to the answer a caller parses. `--log`
takes a directive list (`agentd=debug,ipc=off`); with no flag the value is `RUST_LOG`, then `warn`.
`--log-format json` writes one object per line (`timestamp`, `level`, `target`, `fields`), for
journald or a collector; the text shape colours only when stderr is a terminal and keeps `target`,
so one crate's noise can be filtered without silencing the rest.

## The tool surface

- The single source of truth is `crates/agentd-mcp/src/catalog.rs`; MCP's `tools/list`, OpenAI's
  `tools` and the panel's buttons are all derived from it.
- Skill names are read at runtime from `robot.policies`' `skills`; a name that is not in the list is
  refused with the real names attached.
- A moving tool returns a job id at once and the result is collected by `wait`; `cancel` stops one,
  `stop` stops them all.
- Every moving tool has an end state and a `stop` reason; a `stop` reason carries a `hint`.
- `stop` consults neither the model nor the skill loop, and cancels every job first.

## Building

- `agentd-core` depends on no HTTP, no MCP, no JSON Schema.
- The default feature set is empty; `just matrix` covers six combinations.
- No TLS by default, which keeps C code out of the dependency graph: `rustup target add
  aarch64-unknown-linux-musl` plus `-C linker=rust-lld` is enough to cross-compile.
- `crates/agentd-panel/assets/index.html` is `web/`'s build output and is committed alongside the
  source; `cargo build` does not invoke node.

## Network

- The panel binds `0.0.0.0:8770` by default and prints one line at startup with the address to reach
  it; `--addr 127.0.0.1:8770` keeps it local.
- There is no authentication built in: whoever can reach the port can drive this duck.
