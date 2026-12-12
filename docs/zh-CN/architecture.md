# agentd 架构

> [English](../architecture.md) · **中文**

agentd 是一台机器人的 **RUA harness**（robot-use agent harness）：把模型的判断变成会结束、
会解释、会拒绝的物理动作。它面向一台 MicroDuck，但分层和术语与通用 RUA 一致，换机器人只换
service 与 backend 两层。

## 1. 分层

```
┌─ agent layer ────────────────────────────────────────────────┐
│  MCP client · HTTP client · 网页面板 · agentd think（内置循环） │
└──────────────────────────┬───────────────────────────────────┘
                           │  22 个 tool call（JSON、1 Hz 上下）
┌─ orchestration layer ────┴───────────────────────────────────┐
│  catalog（tool spec）· dispatcher · skill loop（20 Hz）· guard │
└──────────────────────────┬───────────────────────────────────┘
                           │  duck IPC（JSON-RPC、25 Hz 遥测）
┌─ service layer ──────────┴───────────────────────────────────┐
│  Duck（IPC/遥测/守卫）· Eyes（camera）· Voice（ASR/TTS）        │
└──────────────────────────┬───────────────────────────────────┘
                           │  Unix socket · HTTP · TCP
┌─ backend layer ──────────┴───────────────────────────────────┐
│  robotd · mediad · tofd（真鸭） / robotd --sim + MuJoCo（仿真）  │
│  LLM / ASR / TTS：OpenAI 兼容端点                              │
└──────────────────────────────────────────────────────────────┘
```

代码边界是 crate 边界，编译器守：`agentd-core`（service + orchestration 里与硬件无关的部分）与
`agentd-config`（设置）→ `agentd-mcp`（tool 层与 agent 层）→ `agentd-panel`（面板，mcp 的客户端）→
`agentd`（bin）；`agentd-wake` 是单独的一条（sherpa-onnx 与 silero，只有 `listen` 用）。`agentd-core` 不认识 HTTP、MCP、JSON Schema。

## 2. 术语

| 词 | 在这个仓库里的意思 |
|---|---|
| harness | 整个 agentd：把 tool 调度、执行、反馈串起来 |
| toolkit / catalog | `crates/agentd-mcp/src/catalog.rs` 的 `CATALOG`，22 个 tool 的唯一真源 |
| tool spec | 一个 `ToolDef`：名字、说明、JSON Schema |
| agent runtime | 外部的 MCP 客户端，或内置的 `agentd think` |
| skill loop | `crates/agentd-core/src/motion/`，以 20 Hz 把一次 tool call 执行到终点 |
| primitive | `robot.move` / `robot.head` / `robot.do` 这类单步命令 |
| guard | 执行前的否决：`crates/agentd-core/src/guard.rs` |
| deadman | `robotd` 的 500 ms 看门狗：速度必须持续重发 |
| snapshot | 一次 `observe` 读到的遥测 + 位姿 + 帧龄 |
| outcome | tool 的返回：`text` + `failed` + 图片；`stop` 是动作结束的原因 |

## 3. 频率契约

| 层 | 速率 | 载体 |
|---|---|---|
| agent（模型） | 0.2–1 Hz | `tools/call` |
| skill loop | 20 Hz（50 ms） | `robot.move` 重发，对 500 ms deadman 有 10× 余量 |
| telemetry | 25 Hz | `robot.subscribe` |
| control | 50 Hz | `robotd` 内部 |

移动类 tool 立刻回 job id；`wait` 默认 20 s，可给 1–120 s。`stop` 不经过 skill loop，也不经过模型。

## 4. Tool 层

22 个 tool，四个族：

- **感知**：`observe`（一次读全：pose、电压、policy、谁在开车、会被拒的原因、深度、手柄、地图）、
  `where`（odom 或 map）、`see`（返回图片和拍摄时刻，识别交给模型）、`scan`（转一圈，最多四张图）、
  `head`（头部四关节直接给角）
- **移动**：`step`（身体坐标，米/弧度）、`goto`（odom 或 map）、`place`（命名地点）、
  `drive`（固定 twist，或按段回放的前缀）、`wait` / `cancel`（取 job 的结果、停掉它）
- **身体**：`act`（一次性 skill，名字运行时读，可带瞄准）、`posture`（站着时的姿态偏移）、`mode`
  （walk / roller，要技能表里有 `roller_*`）、`autonomy`（把身体交给 `autod`）
- **出声与表情**：`say`（内置音效）、`speak`（合成一句话，鸭子自己的喇叭）、`settle`
  （wake / rest / limp / reboot）、`play`（soccer / theremin / chorale / laser）、`face`（嘴、灯色与亮度）、`volume`、`stop`

每个 tool 的返回都带 `stop` 原因（`reached` / `timeout` / `fallen` / `taken` / …）和一句
`hint`，下一句话该说什么由它给出。`tool call 成功`、`动作执行了`、`任务达成` 是三件事，
返回里分开表达：`failed` 表示没到达/没完成，`stop` 表示动作怎么结束的，`executed` 表示鸭子是否真的驱动了（`reached` 可以是 `none`——本来就在容差内）。

## 5. 浏览器与终端是同一套 tool

`serve --web`、`serve --mcp`、`serve --http`、`think` 共用 `CATALOG` 和同一个 dispatcher，
面板按钮与模型调用是同一条代码路径。

面板与 `/mcp` 可以共用一个端口（`--web --http <addr>`），一台鸭子一个地址。

## 6. build 单元

一个 bin，四个面：`serve --mcp`（stdio）、`serve --http`（streamable HTTP）、`serve --web`
（面板，可挂 `/mcp`）、`think --goal`；以及台架命令 `observe / where / goto / step / walk /
act / stop`。

二进制按 feature 裁剪：

| 构建 | 大小 | C 工具链 |
|---|---|---|
| `-p agentd` | 3.0 MB | 不要 |
| `--features web,think,mcp` | 9.8 MB | 不要 |
| `--features https` | 12.9 MB | 要 |

`justfile` 的 `matrix` 编六种 feature 组合。release 用 thin LTO 与一个 codegen unit，不
`strip`：板子上的 panic 要能在 journal 里指名函数。

## 7. 部署单元

板子上只多一个进程：`~/agentd/bin/agentd`，配置 `~/.config/agentd/agentd.toml`（`0600`）。
需要开机自起时用 `deploy/agentd.service`（独立用户、`Restart=always`、不硬依赖 `robotd.service`）。
升级是替换二进制 + 重启；撤回是 `rm -rf ~/agentd ~/.config/agentd`。

## 8. 三级验证

| 级 | 组成 | 证明什么 |
|---|---|---|
| L1 | `agentd-test-support` 的假 robotd（真协议、真 framing、真 deadman、可配死区） | 接线、帧率、guard 顺序、收敛 |
| L2 | `robotd --sim` + MuJoCo，`mediad --sim-camera`，`tofd --sim` | 真物理、真 policy、摔倒与起身 |
| L3 | 真鸭（`192.0.2.10`，`Host duck`） | 真舵机、真电池、真网络 |

L1 的假 daemon 与生产共用同一个 `Duck` 客户端；它能模拟步态死区（`FakeOptions::gait_floor`），
「命令太慢、策略站着不动」在 L1 就能抓住。

## 9. 观测与一致性

- `robot.subscribe {hz: 25}` 推 `robot.state`；`Duck` 用 `watch` 通道保留最新一帧，订阅者只读最新。
- `observe` 带 `frame_age_ms`；帧龄超过 `telemetry_stale`（500 ms）或 IPC 关闭时，`gate` 返回
  `no_telemetry`，不拿冻结帧做判断。
- 连接断开后 `Duck` 自己重连（500 ms 起、倍增到 5 s），重建订阅并继续在同一对 `watch` 上发布，
  持有 `Duck` 的进程不必重启；重连期间状态清空，`gate` 报 `no_telemetry`。
- `where` 返回 `frame: "odom"`：原点在开机时确定，x 轴是那一刻的朝向，每次开机清零，会漂。
- 两个坐标系不混用：`goto` 只吃 odom；`mapd` 的地图系是另一套（本机未启用）。

## 10. 安全边界

- guard 链按固定顺序求值，任何一条命中都先停再答（`yielded` / `taken` 两条只答不停）。
- 让路包含闭嘴：`robotd` 是 last-writer-wins，发 `robot.stop` 会抢走方向盘。
- `stop` 是本地旁路：不经过模型，不经过 skill loop。
- 面板默认绑 `0.0.0.0:8770`，`/mcp` 绑 `--http` 给的地址；启动打印一行到达地址，没有内建鉴权。
