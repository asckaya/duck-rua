# 部署

> [English](../deploy.md) · **中文**

目标：板上多一个进程 `~/agentd/bin/agentd`，一个配置文件 `~/.config/agentd/agentd.toml`（`0600`）。
其它守护进程不动。运行用户需在 `robot` 组。

```sh
cargo xtask deploy                 # 构建、上传、只读自检、从板上 curl 各端点
cargo xtask deploy --check-only
cargo xtask deploy --dry-run
```

撤销：`rm -rf ~/agentd ~/.config/agentd`。

## 个性

在正在使用的 `agentd.toml` 同目录放一个可选的 `SOUL.md`（默认
`~/.config/agentd/SOUL.md`）。agentd 启动时读取它，并追加到模型的 system prompt 里，用来定义
说话的语气、风格和性格。文件不存在或为空就使用默认 prompt；基础机器人规则仍然优先。内容会去掉
首尾空白并限制在 20,000 字符以内，修改后需要重启 agentd。

```md
# SOUL.md - Who You Are

- 跳过客套话，直接说重点。
- 有自己的观点；觉得不对就直说。
- 除非确实需要展开，否则保持简短。
```

## 交叉编译

```sh
rustup target add aarch64-unknown-linux-musl
RUSTFLAGS="-C linker=rust-lld" cargo build --release --target aarch64-unknown-linux-musl -p agentd
```

| 构建 | 大小 | C 工具链 |
|---|---|---|
| `-p agentd` | 3.0 MB | 不需要 |
| `--features web,think,mcp` | 9.8 MB | 不需要 |
| `--features https` | 12.9 MB | 需要 |
| `--features web,think,mcp,wake` | 10.8 MB | 需要（`aarch64-linux-gnu-gcc`） |

`wake` 链接 sherpa-onnx 与 onnxruntime（glibc），所以 deploy 切到 `aarch64-unknown-linux-gnu`，
并把两个 `.so` 和模型复制到 `~/agentd/lib`、`~/agentd/models/kws`。下载缓存在 `.cache/`。

## systemd

```sh
cargo xtask service install     # 复制 unit，enable --now，linger
cargo xtask service restart|status|logs|uninstall
```

`Restart=always`、`RestartSec=2`、不依赖 `robotd.service`。`install` 会先杀掉手工起的 agentd
（它占着 8770 和声卡）。linger 需要 root 一次：`sudo loginctl enable-linger microduck`。

## 谁在开

robotd 的 twist 槽是 last-writer-wins。

- 手柄在开：agentd 只回答，松开后还等 `pad_handback`（1.5 s）。
- `autonomous` 或别的进程在写：只回答。
- 否则 skill loop 以 20 Hz 重发。

## 坐标

`goto` 用 odom：开机为原点，x 沿开机朝向，重启重置，约 0.3 %/m 漂移。`where` 的 yaw 左正。

| 方式 | 需要 | 有效期 |
|---|---|---|
| `step --forward 0.5` | 无 | 一次对话 |
| 命名地点（odom） | 走过一次 | 本次开机 |
| `mapd` map 帧 | `mapd` + `[map] enabled` | 跨重启 |
