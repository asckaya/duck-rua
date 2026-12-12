# The panel

> **English** · [中文](zh-CN/panel.md)

The page `serve --web` serves, calling the same set of tools as MCP and `think`. The front end lives
in `web/` (React + TypeScript + Vite) and builds into a single html (300 kB / 94 kB gzip), which is
`include_str!`ed into the binary.

```
cargo build --features web,fake
./target/debug/fake-robotd /tmp/duck.sock &
./target/debug/agentd --socket /tmp/duck.sock serve --web     # http://<this machine>:8770
```

Sharing a port with `/mcp`: `serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770`.

## Layout

- Left column: two pictures (the head camera, which is what the duck sees, and the simulator's
  third-person view), and below them a readout bar, the head depth grid, the odometry minimap, WASD
  driving, `STOP`, the skill buttons read from `robot.policies`, and the sound buttons. The minimap
  draws the map `mapd` built as occupied cells under the trail: walls only, placed with the
  map-to-odom transform of the same instant, so they sit still while the duck walks.
- Right column: the conversation. One line per tool call, with any returned image hanging off that
  line as a thumbnail; a text box and a microphone at the bottom. Once there is something to clear, a
  `新对话` appears in the header: it empties this page and makes the model forget the whole
  conversation so far (`POST /api/chat/new`), after which it answers with only the opening briefing
  in hand.
- Top right: four readouts — model / voltage / policy / gate — and a gear that opens a settings
  drawer (LLM base, model, key, camera address, config path, `测试连接`).

The two pictures split by their own aspect ratios (a portrait head camera beside a 16:9 simulated
view puts the seam at 0.24), and dragging the divider pins a manual ratio. With no simulated view,
only one picture is drawn.

## The pictures

Each head-camera frame is a whole `mediad` snapshot (about 90 ms on a Mac), and both streams use
`multipart/x-mixed-replace`: `/api/frame.mjpg`, `/api/view.mjpg`. One `<img>`, one decoder, replaced
as each frame arrives. Measured: the head camera at 8.7 fps, the simulated view at 10 fps
(`VIEW_FPS = 10`).

`FRAME_GAP = 110 ms`, `VIEW_GAP = 100 ms`; when a stream drops the front end falls back to fetching
frame by frame, and the server re-sends the last frame while it cannot get a new one.

**The head camera is portrait**: the Zero 3W's IMX219 is mounted turned by 90°, so the sensor's
640×360 landscape picture is portrait in the room. `mediad` reports the angle in
`MediaFrameHeader.rotate` only, and `snapshot::png` rotates once by the mount angle; the MuJoCo
camera rolls by the same mount angle, so the simulated picture is portrait too.

## Head depth

`tofd` is a separate daemon on a separate socket (`/run/tofd/tof.sock`, `$STATE/tofd.sock` in
simulation), and `robotd` never sees a frame of it. So `agentd` opens a second connection and keeps
the latest frame in memory; `/api/tof` gives it to the page at 5 Hz, and `observe` reads the same
frame each time.

What the page draws is the **raw 8×8 zones**: row 0 at the top, column 0 on the sensor's left, rust
red up close shading to cyan far away, an empty cell meaning "nothing was measured in this
direction" (the sensor's `255`), and a hatched cell meaning "measured and failed" (a status code
with ST). Three states, three drawings, no shared colour ramp.

The grid is drawn by row and column, without perspective.

**Direction is computed separately, and only where a direction is needed.** `crates/agentd-core/
src/depth.rs` pushes each cell through `robot.model`'s `tof_beams` (64 rays in the sensor frame),
`RobotState::frames.tof`'s pose and `safety.gravity` (the gravity projection in the body frame) to
get a body-frame direction, keeps only rays inside a ±25° forward cone and −30°..+20° of elevation,
then removes "floor" by the body's height above it; the smallest of what is left is `observe`'s
`front_m`, which the readout bar calls `正前方`. The guard refuses to go forward below
`front_m < 0.25 m` (`Stop::Blocked`); with no sensor or no `robot.model` that fact is `None`, the rule
does not fire, and **"not measured" is never treated as "clear"**.

## Body facts

The column to the right of the depth grid is the rest of `observe`'s body facts, one source per line:
`attitude` (the IMU's pitch/roll/yaw rates, or the quaternion when `safety.gravity` is absent),
`loop_health` (`robot.health.control_loop`'s target and actual rate plus timeout count), `head` (the
four head joints in `RobotState::head`, named by `robot.model`'s `head_joints`), `motors` (the hottest
servo), `hearing` (`RobotState::hearing`'s touch/sound/voice), `impacts` (the non-zero joints in
`impact_guard`), `pad` (`pad.bindings`: which skill each button runs, `关` for a button deliberately
turned off, `✗` for a skill this duck does not have), and `life` (`robot.vetbook`'s boot count, fall
count and total distance). A `null` line is not drawn.

The head looks down, so the nearest zone is usually the floor in front of it (a steady 0.38–0.45 m in
simulation); the raw minimum is not treated as "an obstacle ahead", and `observe`'s `front_m` is the
value after the floor has been removed.

## Voice

In the browser: `SpeechRecognition` to listen, `speechSynthesis` to read aloud, and an `AnalyserNode`
measuring the level before recording (`QUIET_RMS = 0.008`, `MIN_SECONDS = 0.35`) so that too quiet
sends nothing. With server-side ASR/TTS configured it goes through `POST /api/voice` (raw recording
bytes plus `Content-Type`) and SSE answers with `heard`, `tool`, `result`, `reply`, `audio`, `done` in
order; `POST /api/speak` tries the mouth on its own. The wiring is in [`voice.md`](voice.md).

### Ears and mouth in simulation

The simulated machine has no 3.5 mm jack and no `arecord`: the room is on the browser's side. Three
forwarding endpoints turn the page into the simulated machine's sound card, raw PCM at both ends, and
neither end needs to know whether the other is Rust or JavaScript.

| endpoint | method | direction |
|---|---|---|
| `/api/mic.ws?rate=16000&session=<id>` | GET | the page uploads the room in 100 ms blocks: one WebSocket carries the whole session; when another tab holds the microphone, the last text message is the reason |
| `/api/mic` | GET | `listen` subscribes to the room: SSE, each block `{"kind":"pcm","rate":16000,"pcm":"<base64>"}` |
| `/api/play?rate=&channels=` | POST | `[tts] play` pushes the PCM to be spoken; any page listening to the playback stream makes the sound |
| `/api/play` | GET | the page subscribes to audio to play: SSE, each block `{"kind":"audio","rate":R,"channels":C,"pcm":"<base64>"}` |
| `/api/heard` | POST | `listen` reports what it heard (`word`, `segment`, `say`, `reply`, `spoke`, `failure`) |
| `/api/heard` | GET | the page subscribes to the same events, forwarded one by one unchanged |

The microphone lease is "who is talking", not "who is connected": each block renews it for two
seconds, and switching to another session while the lease is live is refused. Blocks from the same
tab do not push each other out.

The page turns the uplink off while it plays: there is no echo cancellation, so what the microphone
hears through the speaker is noise. That half-duplex rule makes "the duck talks" and "the person
talks" take turns, and interrupting is done with a wake word (`barge_in`), not acoustically.

The upload is a socket rather than a POST per block because a browser opens only six connections per
origin, and the panel's two pictures, the forwarding and the polling already fill them; queued blocks
would arrive late, and the queue drops the oldest by design — which sounds like words being spliced,
not like stuttering.

So the simulated machine's configuration is two lines: `[wake] panel = "http://127.0.0.1:8770"` to
take its sound from the browser, and `[tts] play` using `curl` to push the synthesised PCM back to
the page.

## Endpoints

| path | method | what it is for |
|---|---|---|
| `/` | GET | the page |
| `/api/status` | GET | version, model, ASR/TTS, camera, view, tool names |
| `/api/state` | GET | the result of `observe` |
| `/api/tof` | GET | head depth: `connected`, `sensor`, `hz`, `cells` (each `{m}` / `{none}` / `{failed}`), `nearest` |
| `/api/skills` | GET | the skill names in `robot.policies` |
| `/api/sounds` | GET | the three sound buttons |
| `/api/frame`, `/api/frame.mjpg` | GET | the head camera |
| `/api/view`, `/api/view.mjpg` | GET | the simulator's third-person view |
| `/api/config` | GET/POST | read and write the config (a key only answers `key_set`) |
| `/api/test` | POST | try one model connection with the values in the form |
| `/api/chat` | POST | the conversation, SSE |
| `/api/chat/new` | POST | forget this conversation, keep the opening briefing |
| `/api/tool` | POST | call one tool directly |
| `/api/voice`, `/api/speak` | POST | voice |
| `/api/mic` | GET/POST | the browser's microphone: subscribe to the room / upload one 100 ms block |
| `/api/play` | GET/POST | the browser's speaker: subscribe to the PCM to play / push a stretch of PCM |
| `/api/heard` | GET/POST | what `listen` heard: subscribe / report |
| `/api/teleop` | POST | WASD's twist at 8 Hz; only a **non-zero** twist cancels every job (the human has priority), a zero twist is letting go rather than taking the wheel, and the deadman is the backstop |
| `/mcp` | POST | MCP streamable HTTP (mounted when `--http` is given) |
| `/api/openapi.json` | GET | OpenAPI 3.1 for the whole HTTP surface; `x-tools` holds the same tool catalog |
| `/api/docs` | GET | an offline page for reading that document (no CDN, no build step) |

Changing the front end means running `bun run build` again and committing
`crates/agentd-panel/assets/index.html`; CI rebuilds and compares.
