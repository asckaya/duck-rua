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

## Design

Every colour has a job; none of them is decoration:

| token | value | what it is for |
| --- | --- | --- |
| `--color-void` | `#0a0c0d` | the page |
| `--color-panel` | `#131719` | cards, the drawer, strips |
| `--color-well` | `#05080a` | the dark well the pictures sit in |
| `--color-ink` / `-ink-2` / `-ink-3` | `#e6e9e6` / `#98a3a1` / `#697573` | three levels of text |
| `--color-line` / `-line-soft` | `#242b2f` / `#1a2024` | rules and hairlines |
| `--color-pond` | `#5aa9bd` | focus rings, anything clickable, live dictation |
| `--color-reed` | `#74b085` | a result that went through |
| `--color-rust` | `#d96a4d` | blocked, failed, STOP |
| `--color-bill` | `#e9a53f` | the duck itself |

Three type roles, all from local stacks (`--ui` system sans, `--ming` a Ming face, `--mono`
monospace): what you said in sans, what the duck answers in Ming one size up, and every name,
number and argument in monospace. Numbers are `tabular-nums`, so a reading does not jitter left and
right as it refreshes.

The head camera and the sim view are two panes of one well, and the seam between them is the
divider: drag it, nudge it with the arrow keys, double-click to reset. A horizon line drawn in
`mix-blend-mode: difference` runs across both panes and stays visible on a bright picture. Four
corner marks, and one monospace strip of readings along the bottom (`x y ψ z V %`). When
`/api/view` is 404 the second pane goes away and the well becomes a single window.

## Shape

```
src/
  App.tsx        polling, SSE, the telemetry loop, shortcuts, the final STOP
  Eyes.tsx       the eye plate: head camera + sim view + the strip of readings
  MapView.tsx    the odometry canvas (1 m grid, trail, heading triangle, origin)
  Hands.tsx      skill / sound chips, the WASD pad
  Talk.tsx       the transcript, hold-to-talk, the input box
  Settings.tsx   the drawer: model / voice / head camera / sim view
  Split.tsx      a divider that takes focus, takes keys, and resets on a double-click
  store.ts       sizes and collapsed state in localStorage (key `microduck.panel.v1`)
  api.ts         the contract types + one fetch at a time
  i18n.tsx       the two languages, and `t(中文, English)`
  usePoll / useCamera / useTeleop / useRecorder / useSpeech
styles.css       all of the styling; its header states the split between colours and type
```

## The contract with the back end

There is one contract, and the page is written to it: `/api/status`, `/api/state`, `/api/skills`,
`/api/sounds`, `/api/frame`, `/api/view`, `/api/config`, `/api/test`, `/api/tool`, `/api/chat`,
`/api/chat/new`, `/api/teleop`, `/api/voice`, `/api/speak`, `/api/tof`. Same origin, and the server
serves nothing but bytes, which is why the whole application has to be one HTML file.

No skill is hard-coded in the page: the chips come from `/api/skills`, and every click is
`POST /api/tool {name,args}`.

## Close at hand

- Sound chips are called with `{name, args}` from `/api/sounds`; `label` is only ever displayed.
- Sizes live in `localStorage` under `microduck.panel.v1`: `rail` (the talk column's width), `mapH`,
  `head` (the ratio between the two panes), `closed.{eyes,map,hands}`, `tts`. The divider moves
  16 px per arrow press (48 px with Shift), Home/End go to the ends, and a double-click or Enter
  resets it.
- Telemetry at 8 Hz, released key = stop, and nothing steals a key while you are typing in the box.
- The panel speaks two languages (`i18n.tsx`, `t(中文, English)` at every call site, no dictionary
  file); the settings drawer switches them, and the choice lives in `localStorage`.
