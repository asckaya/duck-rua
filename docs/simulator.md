# Simulator

> **English** · [中文](zh-CN/simulator.md)

`robotd --sim` plus a MuJoCo duck: real physics and policies.

```sh
git submodule update --init                 # once
cargo xtask sim setup                       # once: .venv, daemons
cargo xtask sim up                          # body + robotd + tofd + mapd
cargo xtask sim status | e2e | down
cargo xtask sim ctl robot do sit_toggle     # upstream robotctl

./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock \
    --tof ~/.cache/agentd-sim/tofd.sock walk --vx 0.15 --seconds 4
```

`walk` reports measured displacement, not commanded.

## Config

`sim/config.toml`: paths, ports, scene, cameras, and what is written into robotd.

```toml
daemons = "vendor/microduck"
rl = "vendor/microduck_rl"
state = "~/.cache/agentd-sim"
mode = "sim"            # or "fidelity"
scene = "cluttered"
view = false
camera = false
media = false
[ports]
body = 7801
frame = 7901
view = 7902
media = 8080
[fidelity]
latency_ms = 45
scale = 0.94
```

Three entry points: the file, `--set key=value`, `-c other.toml`. No environment variables.
`cargo xtask sim config|get|env` read it for scripts.

`mode = "fidelity"` puts `sim/fidelity.py` between robotd and the client: odometry ×0.94, heading
drift 0.012 rad/m, +45 ms latency with jitter, dropped frames, voltage sag.

Camera degradation: `[camera] degrade = true` (blur, noise, heavier JPEG).

## Levels

| level | made of | proves |
|---|---|---|
| L1 | fake robotd in `agentd-test-support` | wiring, rates, guard order, convergence |
| L2 | MuJoCo, `mediad --sim-camera`, `tofd --sim` | physics, policies, falls |
| L3 | real duck | servos, battery, network |

## Scenes and depth

`sim/scenes/cluttered.xml` is the default: floor, basketball, low table, crate, cone.
`scene = "empty"` is upstream's bare scene. Meshes live in `vendor/microduck_rl` (CC-BY-NC-SA).

`tofd` asks the body for `{"op":"tof"}`: 8×8 rays, 45° FOV, 4 m, ST status codes (5/9 valid,
255 no target). Head down means the lower rows are floor, as on the real duck.

## Ports

| port | who |
|---|---|
| 7801 | body: servos, IMU, trunk |
| 7901 | head camera, UYVY 640×360 |
| 7902 | third-person RGB 480×270, 10 Hz |
| 8080 | `mediad` console and `/frame` |

## Many fake ducks

```sh
cargo run -p agentd-puppet -- --dir /tmp/ducks --instances 16 --speed 5
# <dir>/<n>/duck.sock, map.sock, <dir>/manifest.json
```

Each instance is independent; `--speed` above ~5 makes closed-loop motion hunt. `python/rua_env`
wraps this (`DuckEnv`, `EnvPool`, `Task`). MuJoCo (`sim up`) is for evaluation, the fake is for
training.

## Platforms

| | macOS | Linux |
|---|---|---|
| `--set view=true` | `mjpython` | python |
| camera | `brew install gstreamer libnice-gstreamer` | `libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev` |
