# The panel

> **English** · [中文](zh-CN/panel.md)

`serve --web` serves one page (`web/`, React + Vite, built into `crates/agentd-panel/assets/index.html`)
that calls the same tools as MCP and `think`.

```sh
cargo build --features web,fake
./target/debug/fake-robotd /tmp/duck.sock &
./target/debug/agentd --socket /tmp/duck.sock serve --web    # http://<host>:8770
```

Share the port with `/mcp`: `serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770`.

## Layout

- Left: head camera and simulator view, readout bar, depth grid, odometry minimap, WASD, `STOP`,
  skill buttons from `robot.policies`, sound buttons.
- Right: conversation, one line per tool call with thumbnails; text box, microphone, `新对话`.
- Top right: model / voltage / policy / gate, and a settings drawer.

## Pictures

The head camera is shown through a direct WebRTC stream from `mediad` (`ws://<robot>:8443` by default),
so the capture pipeline stays active and its auto-exposure converges. The browser rewrites
`.local` ICE candidates to the address reported by `/api/peer`; if signalling or ICE fails, or for
remote/tunnel access where port 8443 is unreachable, the page falls back to the
`multipart/x-mixed-replace` snapshot stream `/api/frame.mjpg`. The simulator view remains
`/api/view.mjpg`. Both HTTP streams use one capture loop per source for all viewers; model tools
(`see`, `scan`) keep using `/api/frame` snapshots.

The head camera is portrait: the IMX219 is mounted rotated 90°; `mediad` reports the angle and the
MuJoCo camera rolls by the same angle.

## Depth

`tofd` is a second daemon on a second socket; `agentd` keeps the latest frame. `/api/tof` gives the
page the raw 8×8 zones (empty = 255 no target, hatched = measurement failed). `observe`'s
`front_m` comes from `crates/agentd-core/src/depth.rs`: rays from `robot.model.tof_beams`, the
sensor pose from `RobotState.frames.tof`, gravity from `safety.gravity`, ±25° cone, floor removed.
The guard blocks forward motion below 0.25 m. No sensor means `None`: "not measured" is not "clear".

## Voice in the browser

`SpeechRecognition` / `speechSynthesis` by default; with server ASR/TTS the page posts raw audio to
`/api/voice` and reads SSE (`heard`, `tool`, `result`, `reply`, `audio`, `done`).

Simulation has no sound card, so the page is the sound card:

| endpoint | direction |
|---|---|
| `GET /api/mic.ws?rate=16000&session=<id>` | page uploads 100 ms blocks over one WebSocket |
| `GET /api/mic` | `listen` subscribes to the room (SSE, base64 PCM) |
| `POST /api/play` | `[tts] play` pushes PCM; a listening page plays it |
| `GET /api/play` | page subscribes to playback |
| `POST /api/heard` | `listen` reports events |
| `GET /api/heard` | page subscribes to the same events |

The microphone lease is "who is talking" (2 s renewed per block). Uplink is off while playing: no
echo cancellation, so turns are half duplex.

## Endpoints

| path | purpose |
|---|---|
| `/api/status`, `/api/state`, `/api/tof`, `/api/peer`, `/api/skills`, `/api/sounds` | readouts |
| `/api/frame[.mjpg]`, `/api/view[.mjpg]` | pictures |
| `/api/config` GET/POST, `/api/test` POST | settings (keys answer `key_set`) |
| `/api/chat`, `/api/chat/new`, `/api/tool` | conversation and direct tool calls |
| `/api/voice`, `/api/speak` | voice |
| `/api/mic`, `/api/play`, `/api/heard` | browser sound card |
| `/api/teleop` | WASD twist at 8 Hz; non-zero cancels jobs, zero is letting go |
| `/api/openapi.json`, `/api/docs` | spec and reader |

Changing the front end: `bun run build`, commit `assets/index.html`; CI compares.
