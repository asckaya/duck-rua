# agentd

MicroDuck 的 RUA harness：模型做决定，harness 把决定变成一个会结束、会解释、可以拒绝的动作。

> [English](../../README.md) · **中文**

```
agent（LLM / MCP / 面板）        0.2–1 Hz
  │ 22 个工具
orchestration（catalog · 分发 · guard）  20 Hz
  │ duck IPC
service（Duck · Eyes · Voice）
  │ Unix socket · HTTP · TCP
backend（robotd · mediad · tofd · mapd · MuJoCo · LLM / ASR / TTS）
```

`robot.move` 是通知，500 ms deadman。移动类工具立刻返回 job id，`wait` 收集结果，`stop` 绕过一切。

## 三种入口

先 `git submodule update --init`。

| 想做什么 | 命令 | 需要 |
|---|---|---|
| 看它怎么工作 | `cargo xtask demo` | Rust |
| 让鸭子走、说、看 | `cargo xtask try` | `sim/` 里 `uv sync` |
| 让 Claude / 手机 / 别的 agent 驱动 | `serve --mcp` / `serve --http` | 同上，或真机 |

```sh
cargo test --workspace --all-features
cargo xtask demo
cargo xtask sim setup && cargo xtask try    # http://<host>:8770
just arm                                    # aarch64 musl 静态二进制
```

端到端：`cargo xtask sim up`，再 `cargo xtask sim e2e`。

## 文档

| 文件 | 内容 |
|---|---|
| [`architecture.md`](architecture.md) | 分层、词汇 |
| [`contracts.md`](contracts.md) | 频率、步态区间、guard 顺序 |
| [`tools.md`](tools.md) | job、stop 原因 |
| [`panel.md`](panel.md) | 面板与视频流 |
| [`voice.md`](voice.md) | ASR / TTS |
| [`wake.md`](wake.md) | 唤醒词 |
| [`deploy.md`](deploy.md) | 部署、交叉编译 |
| [`simulator.md`](simulator.md) | L1/L2/L3、端口 |
| [`clients.md`](clients.md) | MCP 传输 |
| [`interface.md`](interface.md) | 训练契约 |

## 许可

Apache-2.0；机器人描述为 CC-BY-NC-SA-4.0（`vendor/microduck_rl`）。见 [`NOTICE.md`](../../NOTICE.md)。
