# 文档

> [English](../README.md) · **中文**

## 入口

- [`README.md`](README.md) — 定位、三条路、现状
- [`architecture.md`](architecture.md) — 五层与术语
- [`contracts.md`](contracts.md) — 数字与顺序

## 主题

| 想知道 | 去哪 |
|---|---|
| 分层、术语、频率契约 | [`architecture.md`](architecture.md) |
| 速率、步态区间、guard 顺序、构建约束 | [`contracts.md`](contracts.md) |
| 22 个 tool 各自什么时候用、`stop` 怎么归因 | [`tools.md`](tools.md) |
| 面板、两块画面、`multipart` 视频流 | [`panel.md`](panel.md) |
| 语音端点、参考部署、实测 | [`voice.md`](voice.md) |
| 叫它一声就开始说话（唤醒词） | [`wake.md`](wake.md) |
| 装到真鸭子、交叉编译、谁在开车 | [`deploy.md`](deploy.md) |
| 死区、终止原因、场景与端口 | [`simulator.md`](simulator.md) |
| Claude / 手机 / 别的 agent 连上来 | [`clients.md`](clients.md) |
| 训练仓要照着写的契约（episode、奖励、任务） | [`interface.md`](interface.md) |

## 代码即文档

- `crates/agentd-mcp/src/catalog.rs` — 22 个 tool 的真源（名字、说明、JSON Schema）
- `crates/agentd-panel/src/routes.rs` — 面板的每一条路由与它的超时
- `crates/agentd-core/src/guard.rs` — guard 顺序就是 `check()` 的顺序
- `crates/agentd-core/src/motion/` — 步态区间与终止条件
- `cargo xtask try` — 一条命令跑起来

新增文档时同时在 `README.md` 的文档表里加一行，并保证被 `docs-check` 通过。
