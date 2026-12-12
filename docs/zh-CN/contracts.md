# 契约

> [English](../contracts.md) · **中文**

这些数字和顺序是接口，不是建议。改动它们等于改动行为，要连同测试一起改。

## 速率

| 环节 | 速率 | 说明 |
|---|---|---|
| agent（模型） | 0.2–1 Hz | 一次 `tools/call` |
| skill loop | 20 Hz / 50 ms | 重发 `robot.move`；`deadman` 500 ms，10 倍余量 |
| telemetry | 25 Hz | `robot.subscribe` |
| control | 50 Hz | `robotd` 内部 |
| 面板 | 头相机 8.7 fps、仿真视 10 fps | `multipart/x-mixed-replace` |

`robot.move` 是 notification（无 id）。`robot.stop` 是 call，可以等回执。

## 步态区间

速度低于地板时策略站着不动，不会"慢慢走"。区间两端都是硬边界：`Law` 用 `floor()` 保证
「要么不请求前进，要么请求一个会动的速度」。

| 命令 vx | 4 秒位移 |
|---|---|
| 0.10 | 0.0055 m |
| 0.15 | 0.012 m |
| 0.20 | 0.461 m |
| 0.25 | 0.689 m |
| 0.30 | 0.786 m |
| 0.40 | 0.928 m |

| 命令 vyaw | 1.2 秒转角速度 |
|---|---|
| 0.8 | 0.002 rad/s |
| 1.1 | 0.018 rad/s |
| 1.2 | 0.243 rad/s |
| 1.3 | 0.316 rad/s |
| 1.6 | 0.888 rad/s |

**仿真的地板比鸭子高**：同一套 `drive` 在仿真里 `vx 0.18 / 0.22` 只有 6–8 mm 位移（0.5 s 内
`stalled`），`0.26` 走 0.191 m、`0.28` 走 0.240 m —— 边界落在 0.22–0.26 之间。上面的表是**真机**
的数。`drive` 是定速开环，落在死区里就是站着不动；`step`/`goto` 是闭环，用一个高于地板的下限
把命令顶上去了。`drive` 因此会在 `stalled` 的文案里直接说这件事。

`Law::default()`：`k_linear 1.6`、`k_yaw 2.2`、`max_vx 0.35`、`min_vx 0.22`、`max_vy 0.12`、
`max_vyaw 1.8`、`min_vyaw 1.25`、`rotate_first_rad 0.7`。`goto`/`step` 的容差 5 cm、0.12 rad，
默认超时 20 s，可给 1–120 s。

姿态偏移（`robot.pose`，`active: true`）会让守护进程**停走**：`robotd/src/control.rs` 的
`step()` 里 `if body_active { c.twist = [0.0; 3]; }`，并切到站立网络（`intents.rs` 的注释就写着
"Standing body pose"）。所以 `posture` 是站着的姿势，不是走路时叠加的偏移；要走之前先
`posture {active:false}`，否则命令会被接受、鸭子站着不动、最后报 `stalled`。

`Law::for_mode(mode)` 让律法跟着 `robot.policies` 报的模式走：`walk` 就是上面这组**量出来的**数，
`roller` 是另一组——`k_linear 1.8`、`k_yaw 2.2`、`max_vx 0.30`、`min_vx 0`、`max_vy 0`、
`max_vyaw 1.6`、`min_vyaw 0`、`rotate_first_rad 0.5`。轮子没有步态死区，所以地板是 0 而不是
0.22；两轮平衡不能侧移，所以 `max_vy` 是 0。

**这组数还没在轮子上量过**，上限不超过上表走路的对应值。

`mode` 工具在调用 `robot.setMode` 之前先看技能表：名字里有 `roller_*`（真鸭是 `roller_spin`、
`roller_stand`）才允许，否则拒绝并列出这只鸭子真正有的技能。接受名字不等于有轮子：仿真鸭子会
接受 `setMode roller`，然后立刻摔倒。

## 起身

`robot.init` 只给关节上电并回到 home 位，不会启动行走 policy；冷启动的 `robotd` 需要
`robot.enable { on: true }` 之后 `robot.move`/`robot.do` 才会动，而坐着的鸭子要
`robot.do sit_toggle` 才起身。`settle wake` 依次做这三件事（`enable` → `init` → 若 `sitting`
再 `sit_toggle`），所以能让休息后的鸭子走起来的是它，而不是单独的 `init`。

## guard 顺序

`crates/agentd-core/src/guard.rs` 的 `check()` 按此顺序求值，第一条命中即返回：

1. `fallen`
2. `yielded`（`pad_holding`）
3. `yielded`（`pad_released < pad_handback`，默认 1500 ms）
4. `taken`（`autonomous`）
5. `taken`（`other_driver`）
6. `disabled`（`robot.policies` 的 `enabled: false`：没有任何东西会驱动它）
7. `not_homed` / `unknown`（宽限 `homing_grace`，默认 6 s，等待期不发命令）
8. `low_battery`（默认 6.9 V）
9. `blocked`（前方 < 0.25 m 且 vx > 0；`front_stop_m` 为 `None` 时不启用）
10. 调用方超时 / 取消 / panic → `robot.stop()`

第 2、3、4、5 条**不发任何命令**：`robotd` 是 last-writer-wins，发 `robot.stop` 会抢走方向盘。

### 转身不发前进

到了容差内、只剩朝向没对时，线性速度归零：转身是转身。不归零时残余的位置误差会经 `min_vx` 地板变成前进分量，鸭子绕着目标画弧，距离不再改善，最后以 `stalled` 结束。

## 动作的终止与归属

| 判据 | 值 | 含义 |
|---|---|---|
| 卡住 | 6 tick 内最好的进展 < 2 mm | 命令有效性没问题，腿没动 → `stalled` |
| 发散 | 连续 3 tick 每 tick 远 ≥ 2 cm | 追着漂移的坐标跑 → `diverging` |
| 抢占 | `Lease::cancelled()` | 方向盘被拿走 → `preempted` |

- **一个 `Resource` 一份独占**：`jobs.rs` 里所有移动动作共享同一把，第二个动作排队等轮子。
- **进展只在真的发出命令的那一 tick 上评估**：等待起身期间不算停滞。
- **`Report.executed`** 分 `none` / `some` / `unknown`；`Report.stop_confirmed` 说明停车是否拿到回执。
- **抢占**：`cancel`、`stop`、面板 WASD。手柄、`autod`、另一个 `agentd` 进程不抢占，它们让动作以 `yielded` / `taken` 结束。被抢占的动作不写新 twist。

## 观测

- `robot.state` 里没有电池；`volts` 来自 `robot.health`，每 2 s 轮询。
- `frame_age_ms > telemetry_stale`（500 ms）或 IPC 关闭 → `gate` 为 `no_telemetry`。
- `homed` 有三个值：`true` / `false` / `null`（守护进程尚未回答）。`null` 不等同于 `false`。
- `where` 的 `frame` 恒为 `odom`：原点在开机时确定，x 轴是那一刻的朝向，每次开机清零，会漂。

## 日志

`tracing`，写 stderr，一条事件一行 —— stdout 只属于调用方要解析的答案。`--log` 收指令列表
（`agentd=debug,ipc=off`）；不给时取 `RUST_LOG`，再退到 `warn`。`--log-format json` 每行一个对象
（`timestamp`、`level`、`target`、`fields`），给 journald 或采集器；文本形态只在 stderr 是终端时上色，
并保留 `target`，可以只关掉某个 crate 的噪声。

## tool 面

- 唯一真源 `crates/agentd-mcp/src/catalog.rs`；MCP `tools/list`、OpenAI `tools`、面板按钮全部派生。
- skill 名运行时读 `robot.policies` 的 `skills`；不在列表里的名字被拒绝并列出真名。
- 移动 tool 立刻回 job id，结果由 `wait` 收；`cancel` 停一个，`stop` 停全部。
- 每个移动 tool 都有终点与 `stop` 原因；`stop` 原因带一句 `hint`。
- `stop` 不经过模型，也不经过 skill loop，并先取消所有 job。

## 构建

- `agentd-core` 不依赖 HTTP、MCP、JSON Schema。
- 默认 feature 集为空；`just matrix` 覆盖六种组合。
- 默认不带 TLS：依赖图里因此没有 C 代码，`rustup target add aarch64-unknown-linux-musl` +
  `-C linker=rust-lld` 即可交叉编译。
- `crates/agentd-panel/assets/index.html` 是 `web/` 的构建产物，随源码提交；`cargo build` 不调用 node。

## 网络

- 面板默认绑 `0.0.0.0:8770`，启动打印一行到达地址；`--addr 127.0.0.1:8770` 只留本机。
- 没有内建鉴权：能连上端口的人可以驱动这台鸭子。
