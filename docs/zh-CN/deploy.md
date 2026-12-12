# 部署

> [English](../deploy.md) · **中文**

目标状态：板子上多一个进程 `~/agentd/bin/agentd` 和一份配置 `~/.config/agentd/agentd.toml`
（`0600`，含 key）。`robotd`、`mediad`、`tofd`、小智都不动。

```
robotd ──/run/robotd.sock──┐
mediad ── :8080/frame ─────┤
xiaozhi ── 声卡 ───────────┴── agentd ── http://<局域网>/v1 ── LLM / ASR / TTS
                                 └─ 面板 0.0.0.0:8770（手机/电脑直连鸭子的地址；要只本机就 `--addr 127.0.0.1:8770`）
```

agentd 读 `robotd.sock`，运行用户要在 `robot` 组。识别与合成在网络上，不占本机声卡。

## 脚本

```
cargo xtask deploy                  # 编译 + 拷上去 + 只读自检 + 从板子测端点
cargo xtask deploy --check-only      # 只测端点
cargo xtask deploy --dry-run         # 只打印会做什么
```

步骤：交叉编译 → 打印 host / arch / uptime / 空闲内存 / socket 是否存在 / 是否有别的 agentd 在跑
→ **从板子上 curl 配置里所有非 loopback 端点** → 拷二进制与配置 → 跑 `--version` 与 `observe`
（只读，鸭子不动）。

撤销：`rm -rf ~/agentd ~/.config/agentd`。

## 交叉编译

```sh
rustup target add aarch64-unknown-linux-musl
RUSTFLAGS="-C linker=rust-lld" cargo build --release --target aarch64-unknown-linux-musl -p agentd
```

| 构建 | 大小 | C 工具链 |
|---|---|---|
| `-p agentd` | 3.0 MB | 不要 |
| `--features web,think,mcp` | 9.8 MB | 不要 |
| `--features https` | 12.9 MB | 要（`aws-lc-rs`） |
| `--features web,think,mcp,wake` | 10.8 MB | 要（`aarch64-linux-gnu-gcc`） |

`wake` 是唯一改动**目标三元组**的 feature：它要 `libsherpa-onnx-c-api.so` 与
`libonnxruntime.so`（41 MB，glibc 的），静态 musl 链不上。于是 `cargo xtask deploy` 看到 `wake` 就改用
`aarch64-unknown-linux-gnu`，并顺带把两个 `.so`、四个模型文件和 `deploy/wake-keywords.txt`
一起拷到 `~/agentd/lib`、`~/agentd/models/kws`。两样东西都是一次性下载，缓存在 `.cache/`
（已在 `.gitignore`），第一次部署会多花 45 MB 流量。

```sh
cargo xtask deploy --features web,think,mcp,wake
```

默认不带 TLS。端点换成 https 时把 `https` 加进 `AGENTD_DEPLOY_FEATURES`，并准备 C 交叉编译链。

## 开机自起

`deploy/agentd.service` 是一个 **user unit**，跑在鸭子自己的账号下：喇叭是 `audio` 组里的
`/dev/snd`，配置在 `~/.config/agentd/`，两者都属于账号。`cargo xtask service` 是它的全部用法：

```sh
cargo xtask service install     # 复制 unit、enable --now、开 linger
cargo xtask service restart
cargo xtask service status
cargo xtask service logs
cargo xtask service uninstall
```

unit 的 `ExecStart` 用 `--config %h/.config/agentd/agentd.toml` 指名文件。除了这个路径，
agentd 只认 `$XDG_CONFIG_HOME/agentd/agentd.toml`；板上那个 `/etc/microduck/` 是安装目录，
不是设置文件，也不会被读。`Restart=always`、`RestartSec=2`，且不写
`After=robotd.service`——守护进程重启不应连带重启 agent。

`install` 会 `pkill` 掉手工起的进程（它占着 8770 与声卡，unit 会重启失败）。

**linger** 是唯一需要 root 的一步：`sudo loginctl enable-linger microduck`。没有它，user
manager 随最后一个登录会话消失，agentd 也跟着停。

## 谁在开车

三方：手柄（`padd`）、`autod`、agentd。`robotd` 的槽位是 last-writer-wins。

- 手柄在开：agentd 只回答，不发命令；手柄松开后另等 `pad_handback`（1.5 s = deadman 0.5 s +
  `autod` 1 s）。
- `autonomous` 为真，或 `move.source` 是别人：agentd 只回答，不发命令。
- 其余情况由技能层按 20 Hz 重发 twist。

## "去某处"

`goto` 吃 odom 坐标：原点在开机时确定，x 轴是那一刻的朝向，鸭子转身不带动坐标轴。`where` 的
`yaw` 正数向左。原点每次开机清零，长距离会漂，量级约 0.3%/米（仿真）。

| 做法 | 需要什么 | 有效范围 |
|---|---|---|
| `step --forward 0.5` | 无 | 任何一次对话 |
| 命名地点（记 odom 位姿） | 走一遍 | 本次开机 |
| `mapd` 地图帧 | 上游 `mapd` + `[map] enabled` | 跨开机 |

`where --frame map` 和 `observe` 的 map 行每两秒读一次 `map.status`；没有地图守护进程应答时
它们会直说，而不是编一个位姿。
