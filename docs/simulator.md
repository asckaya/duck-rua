# Simulator

> **English** · [中文](zh-CN/simulator.md)

The same agentd, with `--socket` pointed at the simulation, runs against the simulation. The
simulation side is `robotd --sim` plus a duck's body in MuJoCo: real physics, real policies.

```sh
git submodule update --init  # once: the two official repositories, pinned
cargo xtask sim setup        # once: sim/.venv, build the daemons
cargo xtask sim up                         # body + robotd --sim + tofd + mapd (+ camera / view)
cargo xtask sim status
cargo xtask sim e2e                        # the whole tool surface against the live stack
cargo xtask sim ctl robot do sit_toggle    # the official robotctl, on this stack
cargo xtask sim down

./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock \
    --tof ~/.cache/agentd-sim/tofd.sock observe
./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock \
    --tof ~/.cache/agentd-sim/tofd.sock walk --vx 0.15 --seconds 4
```

`walk` reports the measured displacement, not the commanded one.

## Configuration

`sim/config.toml` is this stack's only parameter file: paths, ports, scene, cameras, and the items
written into robotd are all in it, so one file shows what a stack is made of.

```toml
daemons = "vendor/microduck"
rl = "vendor/microduck_rl"
state = "~/.cache/agentd-sim"
mode = "sim"                # or "fidelity"
scene = "cluttered"         # sim/scenes/<name>.xml; "empty" is upstream's bare floor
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

`cargo xtask sim config` prints the values this shell actually resolved. Three entry points, no
fourth:

```sh
cargo xtask sim up                                   # this file
cargo xtask sim --set media=true --set camera=true up # one key changed, for this run
cargo xtask sim -c /tmp/other.toml up                 # another file
```

**It reads no environment variables at all.** A stack is decided by this file plus the command
line's `--set` / `-c`, and both go through the same `assign`. An unknown key, an illegal boolean, an
illegal mode or a missing key is an error. It parses with awk rather than `tomllib`, because the
script has to run before `sim/.venv` exists.

`cargo xtask sim get mode|ports.view|state|...` prints a single value, for other scripts
(`cargo xtask try`); `cargo xtask sim env` prints the two exports the agent needs.

## Three levels

| level | what it is made of | what it can prove |
|---|---|---|
| L1 | `agentd-test-support`'s fake robotd: the real protocol, the real framing, the real deadman, a configurable dead zone | the wiring, the rates, the guard order, convergence |
| L2 | `robotd --sim` + MuJoCo, `mediad --sim-camera`, `tofd --sim` | real physics, real policies, falling over and getting up |
| L3 | a real duck | real servos, a real battery, a real network |

L1's fake daemon and production share the same `Duck`; `FakeOptions::gait_floor` simulates the gait
dead zone.

## Two modes

`mode = "sim"` (the default) and `mode = "fidelity"`. Both have the same `robot.state` fields on the
same channel; what differs is the quality of the numbers. `fidelity` puts a `sim/fidelity.py` proxy
between `robotd` and the client, scaling odometry by 0.94, drifting the heading with the distance
walked (0.012 rad/m), adding 45 ms of latency with ±40% jitter, dropping a frame every N, and letting
the voltage sag under load. The model still sees `pose`, `volts` and `frame_age_ms`; they just start
to look real.

```sh
cargo xtask sim --set mode=fidelity --set camera=true --set media=true up
cargo xtask sim --set fidelity.scale=0.9 --set fidelity.latency_ms=60 up
python3 -m unittest discover -s sim -p 'test_*.py'   # the proxy's own 8 tests
```

`cargo xtask try` does not guess the socket: it calls `cargo xtask sim env` for `SOCK` and `TOF`.

Camera degradation is a setting (`[camera] degrade = true`: blur, noise, heavier JPEG), closing the
gap to the on-board camera. `cargo xtask try` writes exactly this setting.

## Scenes

By default it loads `sim/scenes/cluttered.xml`: upstream's `scene.xml` plus a basketball (which can be
pushed), a low table, a wooden crate and a traffic cone.

`scene = "empty"` goes back to upstream's bare scene; the meshes are CC-BY-NC-SA and live in the
submodule `vendor/microduck_rl`, so `meshdir` is rewritten at startup to the directory `scenes =`
names (or, left empty, the one derived from `rl =`). Changing the scene is not changing a file: add another xml to
`sim/scenes/` and set `scene` in `sim/config.toml` to its name.

```
cargo xtask demo                    # L1
cargo xtask sim up && cargo xtask try # L2 + the panel
```

## Measuring the dead zone

The gait band is in [`contracts.md`](contracts.md). How to check it again:

```sh
cargo xtask sim up
./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock walk --vx 0.15 --seconds 4
python3 -c 'import socket,json;s=socket.create_connection(("127.0.0.1",7801));s.sendall(b"{\"op\":\"hello\",\"protocol\":1,\"joints\":15}\n");s.sendall(b"{\"op\":\"read\"}\n");print(json.loads(s.makefile().readline())["trunk"])'
```

The second line reads MuJoCo's own trunk world position, independent of odometry. At 0.15 m/s the
trunk barely moves while the joint targets in `robot.state` swing by only 0.008 rad, which says
"standing", not "walking slowly".

## Depth

`tofd` is in this stack too; `cargo xtask sim setup` builds it (`cargo build -p tof` — the package is `tof`,
the artifact is `tofd`) and `up` mounts it at `$STATE/tofd.sock`:

```sh
"$DAEMONS/target/debug/tofd" --sim "127.0.0.1:$PORT" --socket "$TOFD_SOCK"
```

`--sim` makes `tofd` ask the body for `{"op":"tof"}` once per frame. The body side is
`microduck_sim/tof.py`: 64 rays along the sensor site's +x forward / +y left / +z up, 8×8, 45° FOV,
4 m, with ST's status codes (`5`/`9` valid, `255` no target). The duck's head is down, so the rows
below it are always floor — which is what the real robot looks like, not the simulation cutting
corners.

`tofd` warns `the depth stream stays private to tofd` (there is no `robot` group on this machine);
the same user can still connect, and `--tof $STATE/tofd.sock` is enough.

## Ports

| port | who |
|---|---|
| 7801 | the body: servo positions/speeds/IMU/trunk |
| 7901 | the body: head camera, UYVY 640×360 (4-byte length prefix) |
| 7902 | the body: third-person RGB 480×270 (9-byte header: length/width/height/channels, 10 Hz) |
| 8080 | `mediad`'s console and `/frame` |

## Training: many fake ducks

An RL loop needs episodes, and MuJoCo is the wrong shape for a thousand of them: one body is one
core at real time. The level-1 fake is a process for that:

```sh
cargo run -p agentd-puppet -- --dir /tmp/ducks --instances 16 --speed 5
# <dir>/<n>/duck.sock, <dir>/<n>/map.sock, <dir>/manifest.json
```

Each instance is an independent world — pose, jobs, map, seat — with the real wire protocol and a
fake `mapd` beside it. `--speed 5` gives five simulated seconds per wall-clock second; a plant with
no physics cannot get time wrong, but the motion controller is tuned for 20 ms ticks, so speeds
above about five make `step`/`goto` hunt instead of stopping. Use them for `observe`-heavy work,
not for walking.

`python/rua_env` wraps this: `DuckEnv` for one episode, `EnvPool` for sixteen at once, `Task` for
the reward predicate. Training runs on the fake; MuJoCo (`sim up`) is what evaluation runs on.

`sim up` waits for `/frame` to answer with a PNG before it says the stack is up (30 s at most), and
`see` retries a `503` once a beat later: a camera daemon that just started is between frames, not
broken. A camera that is really down still gets the same sentence, 400 ms later.

## Platforms

| | macOS | Linux |
|---|---|---|
| open the window `--set view=true` | `mjpython` (the viewer wants the main thread) | plain python |
| head camera `--set camera=true --set media=true` | `brew install gstreamer libnice-gstreamer` | `libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev` |

## Source

`sim/microduck_sim/` is the MuJoCo body's source (Apache-2.0, from a pinned commit of
`pollen-robotics/microduck_rl`), distributed with this repository. The robot description (MJCF /
meshes / actuator parameters, about 25 MB) is CC-BY-NC-SA-4.0: its repository is the submodule
`vendor/microduck_rl`, `sim/config.toml`'s `rl =` points at it, and `scenes =` can name the scene
directory outright. The details are in [`sim/README.md`](../sim/README.md) and
[`NOTICE.md`](../NOTICE.md).

## Rest and wake

`robot.rest` sits the duck down, cuts torque and leaves the seat latched with the policy off.
Standing it again is three calls in this order: `robot.enable` (the policy drives), `robot.init`
(power, ramp home) and `robot.do sit_toggle` (the latch lifts). `settle wake` sends exactly that
and `sit_toggle` only when `robot.policies.sitting` says it is needed, so a rested duck is walkable
without restarting the stack.
