# agentd

> [English](../../README.md) · **中文**

MicroDuck 的 RUA harness（robot-use agent）。模型做决定，harness 把决定变成会结束、会解释、
会拒绝的动作。

```
agent（LLM / MCP client / 面板）   0.2–1 Hz
        │  22 tools
orchestration（catalog · dispatcher · skill loop · guard）   20 Hz
        │  duck IPC
service（Duck · Eyes · Voice）
        │  Unix socket · HTTP · TCP
backend（robotd · mediad · tofd · MuJoCo · LLM / ASR / TTS）
```

`robot.move` 是 notification，`deadman` 500 ms：速度要持续重发，否则自动停。技能层以 20 Hz 重发，
移动类 tool 立刻回 job id，`wait` 取结果（默认 20 s）。

## 三条路

协议 crate 来自子模块：第一次构建前用 `git clone --recurse-submodules`，或跑一次
`git submodule update --init`。

| 想做什么 | 命令 | 需要 |
|---|---|---|
| 看它怎么工作 | `cargo xtask demo` | Rust |
| 让鸭子走动、说话、看见 | `cargo xtask try` | `uv sync`（`sim/`） |
| 让 Claude / 手机 / 别的 agent 开它 | `serve --mcp` / `serve --http` | 同上，或一台真鸭子 |

`cargo xtask demo` 起假 `robotd`（真协议、真 framing、真 500 ms deadman），把 22 个 tool 走一遍，其中
包含一次被拒绝的调用。`cargo xtask try` 起 MuJoCo 的鸭子、`mediad`（头相机 + 第三人称视角）、
网页面板；没有模型配置时用 `scripts/fake-llm.py` + `scripts/fake-speech.py`。

```
cargo xtask try            # http://<this machine>:8770
cargo xtask try --down
```

## 现状

| | |
|---|---|
| 22 个 tool：`observe where see scan head step goto place drive act wait cancel stop say speak settle play face volume posture mode autonomy` | L1 + 仿真 + 真鸭三层验证 |
| guard 链：`fallen yielded taken disabled not_homed low_battery blocked timeout` | 顺序即代码 |
| MCP stdio / streamable HTTP，共用 `catalog.rs` | 端到端测试 |
| 网页面板：两块画面、遥测、skill 按钮、语音、对话 | `serve --web` |
| `think`：内置 agent loop | `agentd think "…"` |
| ASR / TTS：OpenAI 兼容端点，可分开部署 | 真模型跑通 |
| 静态 musl aarch64 二进制 10.7 MB（`web,think,mcp`）；`wake` 换 gnu 目标 10.8 MB（要 C 库） | 已在真鸭运行 |
| MuJoCo / 真鸭 / L1 三级验证 | 见 [`docs/simulator.md`](simulator.md) |

## 快速开始

```sh
cargo test --workspace --all-features
cargo xtask demo
cargo xtask sim setup && cargo xtask try
```

给板子：

```sh
just arm        # aarch64-unknown-linux-musl 静态二进制
just matrix     # 六种 feature 组合
```

## 文档

| 文件 | 内容 |
|---|---|
| [`docs/architecture.md`](architecture.md) | 五层、术语、频率、build 与部署单元 |
| [`docs/contracts.md`](contracts.md) | 速率、步态区间、guard 顺序、tool 面、构建 |
| [`docs/tools.md`](tools.md) | 22 个 tool 与 guard 顺序 |
| [`docs/panel.md`](panel.md) | 面板、两块画面、`multipart` 视频流 |
| [`docs/voice.md`](voice.md) | ASR/TTS 端点与实测 |
| [`docs/wake.md`](wake.md) | 唤醒词（示例「小鸭」）、模型、怎么测 |
| [`docs/deploy.md`](deploy.md) | 真鸭部署、交叉编译、谁在开车 |
| [`docs/simulator.md`](simulator.md) | L1/L2/L3、端口、平台差异 |
| [`docs/clients.md`](clients.md) | MCP 的两种传输 |
| [`sim/README.md`](sim.md) | vendored 仿真源码与许可边界 |
| [`web/README.md`](web.md) | 面板源码与设计意图 |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | 改这个仓库的规矩 |

## 目录

```
crates/agentd-core          IPC、guard、skill loop、observation
crates/agentd-config        agentd.toml：设置在哪里、里面有什么
crates/agentd-mcp           tool 语义、catalog、MCP / HTTP 面、agent loop
crates/agentd-panel         面板：页面、两块画面、SSE
crates/agentd               一个 bin：observe / where / step / goto / act / stop / serve / think / wake / listen
crates/agentd-wake          唤醒词与断句：sherpa-onnx 关键词、silero-vad
crates/agentd-test-support  L1 假 robotd，与生产共用同一个 Duck
crates/agentd-panel/assets  前端构建产物（单文件 html，构建时清空）
crates/agentd-panel/pages   手写页（OpenAPI 的 docs.html），构建不碰
web/                        面板源码（React + TS + Vite）
sim/                        MuJoCo body 源码 + pyproject.toml / uv.lock
vendor/microduck            submodule：协议 crate、官方 daemon，仿真在这里编译
vendor/microduck_rl         submodule：MJCF、meshes、场景（CC-BY-NC-SA）与训练树
scripts/                    两个 Python 假服务：fake-llm.py、fake-speech.py
deploy/                     systemd unit、MCP 客户端配置
docs/                       上面的表
```

根目录没有“统一配置”这种东西：每个检查各认一个文件名，六个工具就是六份文件，合并任何两个都
只会让其中一头静默失效。

| 文件 | 谁读它 |
|---|---|
| `Cargo.toml` / `Cargo.lock` | cargo（workspace 根） |
| `rust-toolchain.toml` | rustup：版本 + 两个交叉目标 |
| `rustfmt.toml` | `cargo fmt` 的换行与缩进 |
| `.cargo/config.toml` | 交叉编译的 rpath（`wake` 的 `.so`） |
| `deny.toml` | `cargo-deny`：许可证与安全公告 |
| `_typos.toml` | `typos`：拼写检查的白名单（`_` 前缀是它的三个合法名字之一，排在 `ls` 最前） |
| `.taplo.toml` | `taplo`：所有 TOML 的格式 |
| `.editorconfig` | 编辑器：唯一跨语言的空白规则 |
| `justfile` | `just`：CI 跑的那串命令 |

## 许可

Apache-2.0（`LICENSE`）。vendored 的仿真源码同为 Apache-2.0；机器人描述文件是
CC-BY-NC-SA-4.0，放在它自己的仓库里，以子模块 `vendor/microduck_rl` 的形式钉住。逐项见 [`NOTICE.md`](../../NOTICE.md)。
