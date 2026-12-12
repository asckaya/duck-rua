# microduck 面板 · web/

> [English](../../web/README.md) · **中文**

放在鸭子旁边的那块屏幕。三个动作：看它看见什么、说一句话看它怎么做、被拦住时看清楚为什么。

## 重建

```sh
cd agentd/web
bun install        # 第一次
bun run build      # tsc --noEmit && vite build
```

产物固定落在 `agentd/crates/agentd-panel/assets/index.html`（`vite.config.ts` 里的 `build.outDir`），
是**一个**自包含文件：CSS 与 JS 都内联，不引网络字体。这个目录每次构建都会被清空，手写的页面
（如 `/api/docs` 的 `crates/agentd-panel/pages/docs.html`）放在 `assets/` 之外。`cargo build` 只读这个文件，从不调用 node，
所以改完界面必须把这次构建的结果一起提交。

开发循环（面板已经在 `127.0.0.1:8770` 上跑着的时候）：

```sh
cd agentd/web
bun run dev        # http://localhost:5173，/api 由 vite 代理到 8770
bun run preview    # http://localhost:4173，同样的代理，跑的是构建产物
```

## 设计

颜色都带任务，没有装饰色：

| token | 值 | 用途 |
| --- | --- | --- |
| `--color-void` | `#0a0c0d` | 页底 |
| `--color-panel` | `#131719` | 卡片、抽屉、条带 |
| `--color-well` | `#05080a` | 画面区的暗井 |
| `--color-ink` / `-ink-2` / `-ink-3` | `#e6e9e6` / `#98a3a1` / `#697573` | 三级文字 |
| `--color-line` / `-line-soft` | `#242b2f` / `#1a2024` | 分隔线 |
| `--color-pond` | `#5aa9bd` | 焦点环、可点、听写中的转写 |
| `--color-reed` | `#74b085` | 通过、成功的结果 |
| `--color-rust` | `#d96a4d` | 被拦住、失败、STOP |
| `--color-bill` | `#e9a53f` | 鸭子本身 |

字体三种角色，全部本地栈（`--ui` 系统无衬线、`--ming` 宋体、`--mono` 等宽）：你说的话用无衬线，
鸭子回话用宋体且大一号，名字、数字、参数一律等宽。数字用 `tabular-nums`，刷新时不左右跳。

头相机与仿真视是同一块暗井里对开的两扇窗，中间那条缝就是分隔条：可拖、可按方向键、双击复位。
一条 `mix-blend-mode: difference` 的视平线横穿两扇窗，亮画面上也看得见。四角有准星，底部一条
等宽读数带（`x y ψ z V %`）。`/api/view` 404 时第二扇窗消失，暗井变成单窗。

## 结构

```
src/
  App.tsx        轮询、SSE、遥测循环、快捷键、终局 STOP
  Eyes.tsx       眼板：头相机 + 仿真视 + 读数带
  MapView.tsx    里程计画布（1 m 网格、轨迹、朝向三角、原点）
  Hands.tsx      技能 / 声音芯片、WASD 方向键
  Talk.tsx       转写、按住说话、输入框
  Settings.tsx   抽屉：模型 / 语音 / 头相机 / 仿真视
  Split.tsx      可聚焦、可键盘、可双击复位的分隔条
  store.ts       localStorage 里的尺寸与折叠状态（键 `microduck.panel.v1`）
  api.ts         契约类型 + 一次次 fetch
  i18n.tsx       两种语言，以及 `t(中文, English)`
  usePoll / useCamera / useTeleop / useRecorder / useSpeech
styles.css       全部样式；文件头写了配色与字体的分工
```

## 和后端的约定

服务端只有一份契约，页面按它写死：`/api/status`、`/api/state`、`/api/skills`、`/api/sounds`、
`/api/frame`、`/api/view`、`/api/config`、`/api/test`、`/api/tool`、`/api/chat`、`/api/chat/new`、
`/api/teleop`、`/api/voice`、`/api/speak`、`/api/tof`。同源，服务端只发静态字节，所以整个应用
必须是一个 HTML 文件。

技能名一个都不写死在页面里：芯片来自 `/api/skills`，点击一律 `POST /api/tool {name,args}`。

## 手边的事

- 声音芯片用 `/api/sounds` 的 `{name, args}` 调用，`label` 只作显示。
- 尺寸都存在 `localStorage` 的 `microduck.panel.v1`：`rail`（说话栏宽）、`mapH`、`head`（两扇窗的比例）、
  `closed.{eyes,map,hands}`、`tts`。分隔条按方向键 16 px（Shift 48 px）、Home/End 到头、双击或 Enter 复位。
- 遥测 8 Hz，松键即停；正在输入框里打字时不抢键。
