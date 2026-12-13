# 架构

> [English](../architecture.md) · **中文**

agentd 是机器人 agent harness：把模型决定变成会结束、会解释、可拒绝的动作。

## 分层

```
agent       MCP / HTTP 客户端 · 面板 · agentd think
orchestration  catalog · 分发 · skill loop（20 Hz）· guard
service     Duck（IPC/遥测/guard）· Eyes · Voice
backend     robotd · mediad · tofd · mapd · MuJoCo · LLM/ASR/TTS
```

crate 边界就是分层：`agentd-core`（无 HTTP/MCP/schema）与 `agentd-config` → `agentd-mcp` →
`agentd-panel` → `agentd`（bin）；`agentd-wake` 独立。

## 词汇

| 词 | 含义 |
|---|---|
| catalog | `catalog.rs` 里的 22 个工具 |
| skill loop | `crates/agentd-core/src/motion/`，20 Hz |
| primitive | 单条命令：`robot.move` / `head` / `do` |
| guard | 执行前的拒绝，`guard.rs` |
| deadman | robotd 的 500 ms 看门狗 |
| job | 比工具调用活得久的动作，`wait` 收集 |
| stop | 动作结束的原因 |

## 频率

| 层 | 频率 | 载体 |
|---|---|---|
| 模型 | 0.2–1 Hz | `tools/call` |
| skill loop | 20 Hz | 重发 `robot.move` |
| 遥测 | 25 Hz | `robot.subscribe` |
| 控制 | 50 Hz | robotd 内部 |

## 验证

| 级别 | 组成 | 证明 |
|---|---|---|
| L1 | `agentd-test-support` 的假 robotd | 接线、频率、guard、收敛 |
| L2 | MuJoCo、`mediad`、`tofd` | 物理、策略、摔倒 |
| L3 | 真机 | 舵机、电池、网络 |

## 一致性

- 最新 `robot.state` 在 `watch` 里；`frame_age_ms > 500` 或 IPC 断开 → `no_telemetry`。
- 连接自动重连（500 ms 起，倍增到 5 s），watch 通道不变。
- `odom` 每次开机重置并漂移；map 帧独立，不混用。
- `stop` 不经过模型和 skill loop。
