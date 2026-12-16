# 面板

> [English](../panel.md) · **中文**

`serve --web` 提供一个页面（`web/`，React + Vite，构建产物是
`crates/agentd-panel/assets/index.html`），调用与 MCP、`think` 相同的工具。

```sh
cargo build --features web,fake
./target/debug/fake-robotd /tmp/duck.sock &
./target/debug/agentd --socket /tmp/duck.sock serve --web    # http://<host>:8770
```

与 `/mcp` 共用端口：`serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770`。

## 布局

- 左：头部相机与仿真视角、读数条、深度网格、里程计小地图、WASD、`STOP`、技能按钮、声音按钮。
- 右：对话，每个工具调用一行，带图片缩略图；输入框、麦克风、`新对话`。
- 右上：模型 / 电压 / 策略 / gate，以及设置抽屉。

## 画面

头部相机优先通过 `mediad` 的 WebRTC 流播放（默认 `ws://<robot>:8443`），让摄像头采集持续运行、
自动曝光能稳定收敛。浏览器会用 `/api/peer` 返回的本机地址改写 `.local` ICE 候选；信令/ICE 失败
或通过隧道等无法直连 8443 的场景，页面自动降级到 `/api/frame.mjpg`。仿真视角仍走
`/api/view.mjpg`。HTTP 快照每个源一个采集循环、所有观众共享；模型工具 `see`/`scan` 仍然使用
`/api/frame` 单帧。

头部相机是竖的：IMX219 旋转 90° 安装；`mediad` 报告角度，MuJoCo 相机同角度滚转。

## 深度

`tofd` 是另一个守护进程；agentd 保留最新一帧。`/api/tof` 给页面原始 8×8 区域
（空 = 255 无目标，斜线 = 测量失败）。`observe` 的 `front_m` 由
`crates/agentd-core/src/depth.rs` 计算：`robot.model.tof_beams`、`RobotState.frames.tof`、
`safety.gravity`，±25° 锥，去掉地面。前方 0.25 m 内 guard 拒绝前进。没有传感器就是 `None`，
“没测到”不等于“畅通”。

## 网页当声卡

仿真机器没有声卡，页面就是声卡：

| 端点 | 方向 |
|---|---|
| `GET /api/mic.ws?rate=16000&session=<id>` | 页面上传 100 ms 块，一个 WebSocket |
| `GET /api/mic` | `listen` 订阅房间声音（SSE，base64 PCM） |
| `POST /api/play` | `[tts] play` 推 PCM，正在听的页面播放 |
| `GET /api/play` | 页面订阅播放 |
| `POST/GET /api/heard` | `listen` 上报 / 页面订阅事件 |

麦克风租约是“谁在说话”，每块续 2 s。播放时关闭上行：没有回声消除，只能半双工。

## 端点

| 路径 | 用途 |
|---|---|
| `/api/status`、`/api/state`、`/api/tof`、`/api/peer`、`/api/skills`、`/api/sounds` | 读数 |
| `/api/frame[.mjpg]`、`/api/view[.mjpg]` | 画面 |
| `/api/config` GET/POST、`/api/test` POST | 设置（key 只回答 `key_set`） |
| `/api/chat`、`/api/chat/new`、`/api/tool` | 对话与直接调用 |
| `/api/voice`、`/api/speak` | 语音 |
| `/api/mic`、`/api/play`、`/api/heard` | 网页声卡 |
| `/api/teleop` | WASD，8 Hz；非零取消所有 job，零是松手 |
| `/api/openapi.json`、`/api/docs` | 规范与阅读页 |

改前端：`bun run build`，提交 `assets/index.html`；CI 会比对。
