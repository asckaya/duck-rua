# 参与

> [English](../../CONTRIBUTING.md) · **中文**

## 提交前

```sh
just            # fmt、TOML、clippy、六种 feature、测试、拼写、前端产物、文档链接、许可
just test lint  # 或者只跑要跑的那几个
```

一个提交一件事，说明写"改了什么、为什么这个改动是对的"。测试全绿才提交。

## 代码约定

- `agentd-core` 不引入 HTTP、MCP、JSON Schema；网络相关留在 `agentd-mcp` / `agentd-panel`。
- 不写 `unsafe`（workspace lint `unsafe_code = "forbid"`）。
- 新增 feature 的同时加进 `justfile` 的 `matrix`。
- tool 的名字、说明、schema 只写在 `crates/agentd-mcp/src/catalog.rs`；MCP、OpenAI、面板都从它派生。
- skill 名从 `robot.policies` 读，不写字面量。
- 移动类 tool 必须有终点、`stop` 原因和 `hint`。
- guard 的顺序改动要连带 `crates/agentd-core/src/guard.rs` 的测试与 `docs/contracts.md`。
- 协议 crate 就是 `vendor/microduck/duck-ipc-proto`，直接从子模块编译；协议更新等于移动子模块指针，diff 要过一眼。
- 注释写机制与约束，不写改动过程。

## 子模块

两个官方仓库是子模块：`vendor/microduck`（协议 crate 与 daemon；仿真在它里面编译）
与 `vendor/microduck_rl`（MJCF、meshes、场景；CC-BY-NC-SA，不会拷进本仓库）。
`git submodule update --init` 一次；pin 是本仓库历史里的提交，移动 pin 是可评审的改动。

## 命令

- 仓库命令都是同一个二进制的子命令：`cargo xtask <名字>`，清单在 `xtask/src/main.rs`
  （`sim`、`demo`、`try`、`wake-test`、`service`、`deploy`、`docs`）。`just` 的
  recipe 只有一行，调其中之一。
- `scripts/` 不是 shell 的落脚处。它放的是没配模型时顶替模型的 Python 服务；shell 脚本一旦长出
  `if`，就该搬进 `xtask/`——那里会编译、有测试，参数解析也和其他命令一致。

## 前端

源码在 `web/`。改完 `just web` 重新构建，产物 `crates/agentd-panel/assets/index.html` 与源码
一起提交；CI 会重跑构建并比对。

## 文档

- 中文为主，专有名词保留英文（`guard`、`deadman`、`skill`、`harness`、`snapshot`、`stop`）。
- 写当前状态：接口、数字、命令、返回。数字变了就改，删掉的理由不留在文里。
- 每篇新文档在 `README.md` 的文档表里加一行；`cargo xtask docs` 检查链接、锚点与可达性。
