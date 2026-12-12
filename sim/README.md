# sim — the duck's body, without the duck

`microduck_sim` is a MuJoCo body server: it steps the physics of a MicroDuck, serves the joint
state a servo bus would report, and applies the targets a servo bus would receive. `robotd --sim`
talks to it over TCP instead of talking to fifteen motors, so everything above the bus — the 50 Hz
control loop, the ONNX policies, the safety envelope, fall detection, odometry, the whole IPC
surface — is the code that runs on a real duck.

```
git submodule update --init          # the two official repositories, pinned
cargo xtask sim setup                # sim/.venv + the daemons
cargo xtask sim up                   # body + robotd + tofd + mapd
cargo xtask sim e2e                  # the whole tool surface, against the stack that is up
cargo xtask sim ctl robot do sit_toggle   # the official robotctl, pointed here
cargo run -p agentd -- observe
```

## What is here, and where it came from

| file | what it does |
| --- | --- |
| `microduck_sim/body_server.py` | the body: `mj_step` at 50 Hz, one TCP port per duck, `read`/`write`/`hello` |
| `microduck_sim/camera.py` | the head camera (UYVY 640×360 on its own port) and **our third-person `View`** |
| `microduck_sim/tof.py` | the 8×8 depth array as a height field, drawn onto rendered frames |
| `microduck_sim/__init__.py` | provenance and the one addition |

Vendored from `pollen-robotics/microduck_rl`, `src/mjlab_microduck/sim/` (the tree the submodule
`vendor/microduck_rl` pins). **Code is Apache-2.0** and vendored under the
terms in the repository's `LICENSE`. The robot description — meshes, MJCF, actuator parameters,
25 MB of STL that live in `.../src/mjlab_microduck/robot/` upstream — is **CC-BY-NC-SA-4.0** in the
upstream `pyproject.toml`, so it is *not* copied here. Both are submodules under `vendor/` — `vendor/microduck`
(the daemons) and `vendor/microduck_rl` (the model and training tree) — so the commit a stack runs
on is a line in this repository's history, and the meshes stay in the repository whose licence
covers them.

```sh
export MICRODUCK_RL=$PWD/vendor/microduck_rl
```

or `MICRODUCK_SCENES=<...>/src/mjlab_microduck/robot/microduck` to name the directory directly.
Those two variables are this loader's own, for running the body by hand; `cargo xtask sim` sets them
from `sim/config.toml` and reads no environment itself.

## The one addition: `View`

`View` renders the scene from outside — a free camera one arm's length from the trunk, following it,
480×270 RGB at 10 fps, one TCP port, `struct.pack("<IHHB", len, w, h, 3) + rgb` per frame.

Why it exists: the head camera is for the duck's eyes, and it is the wrong picture for the person
watching. A panel with one image can show what the duck sees or what the duck does, never both, and
"is it walking or is the odometry lying" is answered by the outside view. Why RGB and 9 header bytes:
the only consumer is a browser panel, so guessing a pixel format is a bug waiting for a second
consumer; the head camera keeps its 4-byte header because both ends of that one already know it is
UYVY 640×360.

## Ports

| port | who |
| --- | --- |
| 7801 | the body's servo-state socket (`robotd --sim` connects here) |
| 7901 | head camera frames, UYVY (opt-in: `--set camera=true` in `cargo xtask sim`, or `--cameras a` here) |
| 7902 | third-person view frames, RGB (opt-in: `--set media=true` in `cargo xtask sim`, or `--view-port` here) |
| 8080 | `mediad`'s web console and `/frame` PNG |

## Linux and macOS

Both work. The differences are the ones you would guess:

* **Viewer.** `cargo xtask sim --set view=true up` opens the MuJoCo window. On macOS the viewer must own the main thread,
  which is what `mjpython` is for; under plain `python` MuJoCo raises, catches, and runs headless —
  which looks exactly like "the window did not open". `cargo xtask sim` picks `mjpython` when it is there.
  On Linux the normal interpreter is enough.
* **GStreamer.** Only `mediad` needs it, and only for the head camera in the panel. macOS:
  `brew install gstreamer libnice-gstreamer` (two formulas; Homebrew's `gstreamer` does not depend
  on `libnice-gstreamer`, and without it `webrtcbin` has no ICE agent). Debian/Ubuntu:
  `libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev`. The first run scans ~270
  plugins and takes minutes; `mediad` is fine, it is just counting.
* **The two upstream build bugs.** At the pinned commit `configd` does not compile on Darwin
  (`libc::CLOCK_BOOTTIME`), and `robotctl` does not compile anywhere (a `SkillDef` is built without
  `phase_end`/`phase_period`). Neither is between the agent and the robot, so `cargo xtask sim setup` builds
  `robotd` and `mediad` and leaves them alone. On Linux, `daemon/microduck-feetech-src/scripts/duck-sim`
  builds everything and is the fuller tool.
