# microduck panel · web/

The screen that stands next to the duck. Three things: see what it sees, say something and watch
what it does, and — when it is stopped — see exactly why.

> **English** · [中文](../docs/zh-CN/web.md)

## Rebuild

```sh
cd agentd/web
bun install        # the first time
bun run build      # tsc --noEmit && vite build
```

The output always lands in `agentd/crates/agentd-panel/assets/index.html` (`build.outDir` in
`vite.config.ts`) and is **one** self-contained file: CSS and JS are inlined, and no font is fetched
over the network. That directory is emptied on every build, so hand-written pages (such as
`crates/agentd-panel/pages/docs.html`, served at `/api/docs`) live outside `assets/`. `cargo build`
only reads this file and never calls node, so a change to the interface has to be committed
together with the build it produced.

The development loop, with the panel already running on `127.0.0.1:8770`:

```sh
cd agentd/web
bun run dev        # http://localhost:5173, /api proxied to 8770 by vite
bun run preview    # http://localhost:4173, the same proxy, serving the build output
```

## Workspace

On wide displays the camera and motion pad share a column, depth and odometry share the
next, and chat occupies a resizable rail. Below 1080 px chat opens as a sheet. Below 800 px
or 600 px high, use the bottom navigation to switch between controls and sensors.
STOP stays in the top bar while settings, chat or a picture is open.

The camera and simulator share a draggable divider. Use the arrow keys to nudge a divider
or double-click to reset it. The panel keeps the camera split, chat width and speech preference
in local storage under `microduck.panel.v1`. Language is stored separately under `agentd.locale`.

## Modules

| Module | Responsibility |
| --- | --- |
| `App.tsx` | Session, overlays, keyboard shortcuts and STOP |
| `StatusBar.tsx` | Power, pose, guard and model status |
| `Dashboard.tsx` | Responsive layout and sensor selection |
| `Eyes.tsx`, `useCamera.ts` | Camera streams, fallback snapshots and pose readings |
| `BodyFacts.tsx`, `MapView.tsx`, `TofView.tsx` | Body telemetry, odometry trail and depth grid |
| `Hands.tsx`, `useTeleop.ts` | Direction pad, key state, skill and sound selection |
| `Talk.tsx`, `useConversation.ts` | Transcript, speech, tool results and cancellation |
| `Settings.tsx` | Language, model, camera and speech configuration |
| `api.ts` | HTTP payloads and streaming events |

## Device interaction

Holding a direction sends a velocity at 8 Hz. Releasing the last direction sends zero.
Keyboard driving is disabled in compact mode and while editing text. The on-screen pad
also supports touch. Select a skill or sound and press its play button to run it.
The lists come from `/api/skills` and `/api/sounds`.

The Rust panel serves the API reference at `/api/docs`. Its `controls`, `telemetry`,
`frames` and `settings` modules handle the corresponding requests. Stills and MJPEG clients
share one capture task per active source. Each client reads the most recent frame.
