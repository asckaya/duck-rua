# Contracts

> **English** · [中文](zh-CN/contracts.md)

These numbers are the interface. Changing one changes behaviour and its tests.

## Rates

| step | rate | notes |
|---|---|---|
| the agent (model) | 0.2–1 Hz | one `tools/call` |
| the skill loop | 20 Hz / 50 ms | re-sends `robot.move`; deadman is 500 ms |
| telemetry | 25 Hz | `robot.subscribe` |
| control | 50 Hz | inside `robotd` |
| the panel | head camera 8.7 fps, view 10 fps | `multipart/x-mixed-replace` |

`robot.move` is a notification (no id). `robot.stop` is a call and can wait for a receipt.

## Gait band

Below the floor the policy stands still. `Law` uses `floor()`: ask for no forward motion, or for a
speed that moves.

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

Measured on the robot. Simulation's floor is higher: 6–8 mm at vx 0.18/0.22, 0.191 m at 0.26 and
0.240 m at 0.28. `drive` is open loop; `step` and `goto` push the command above the floor.

`Law::default()`: `k_linear 1.6`, `k_yaw 2.2`, `max_vx 0.35`, `min_vx 0.22`, `max_vy 0.12`,
`max_vyaw 1.8`, `min_vyaw 1.25`, `rotate_first_rad 0.7`. `goto`/`step` tolerate 5 cm and 0.12 rad,
timeout 20 s default, 1–120 s.

`Law::for_mode("roller")`: `k_linear 1.8`, `k_yaw 2.2`, `max_vx 0.30`, `min_vx 0`, `max_vy 0`,
`max_vyaw 1.6`, `min_vyaw 0`, `rotate_first_rad 0.5`. Unmeasured on wheels.

A held posture (`robot.pose { active: true }`) makes `robotd` stop walking and switch to the stand
network. Clear it before `step`/`goto`/`drive`, or the motion ends `stalled`.

## Guard order

`Guard::check()` returns the first hit:

1. `fallen`
2. `yielded` (`pad_holding`)
3. `yielded` (`pad_released < pad_handback`, 1500 ms)
4. `taken` (`autonomous`)
5. `taken` (`other_driver`)
6. `disabled`
7. `not_homed` / `unknown` (6 s grace, nothing sent while waiting)
8. `low_battery` (6.9 V)
9. `blocked` (ahead < 0.25 m and vx > 0)
10. caller timeout / cancel → `robot.stop()`

Items 2–6 send nothing: `robotd` is last-writer-wins, and `robot.stop` would take the wheel.

`robot.init` powers the joints and homes them; it does not start the policy. `robot.enable { on: true }`
is what a cold `robotd` needs. `settle wake` does `enable`, `init`, and `sit_toggle` if seated.

A turn sends no forward motion: inside tolerance, linear speed is zero.

## How an action ends

| criterion | value | result |
|---|---|---|
| stalled | best progress over 6 ticks < 2 mm | `stalled` |
| diverging | 3 ticks at least 2 cm further away | `diverging` |
| preempted | `Lease::cancelled()` | `preempted` |

One `Resource`, one owner: motions queue for the wheel. Progress is judged only on ticks that sent
a command. `Report.executed` is `none`/`some`/`unknown`; `stop_confirmed` says the stop was acked.
`cancel` and panel teleop preempt; pad, `autod` and another client end as `yielded`/`taken`.

## Observation

- `volts` comes from `robot.health`, polled every 2 s; `robot.state` has no battery.
- `frame_age_ms > 500` or a closed IPC makes `gate` `no_telemetry`.
- `homed` is `true`/`false`/`null`; `null` is not `false`.
- `where` is always `odom`: origin fixed at boot, x along the boot heading, resets every boot, drifts.

## Build

- `agentd-core` has no HTTP, MCP or JSON Schema.
- Default features are empty; `just matrix` covers six combinations.
- No TLS by default: no C in the graph. `rustup target add aarch64-unknown-linux-musl` plus
  `-C linker=rust-lld` cross-compiles.
- `crates/agentd-panel/assets/index.html` is committed build output; `cargo build` does not run node.

## Network

- Panel binds `0.0.0.0:8770` by default and prints the URL. `--addr 127.0.0.1:8770` keeps it local.
- No authentication: whoever reaches the port can drive the duck.
