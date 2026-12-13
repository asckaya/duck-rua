# 仿真器

> [English](../simulator.md) · **中文**

`robotd --sim` 加 MuJoCo 身体：真实物理、真实策略。

```sh
git submodule update --init
cargo xtask sim setup
cargo xtask sim up
cargo xtask sim status | e2e | down
cargo xtask sim ctl robot do sit_toggle

./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock \
    --tof ~/.cache/agentd-sim/tofd.sock walk --vx 0.15 --seconds 4
```

`walk` 报的是实测位移，不是命令值。

## 配置

`sim/config.toml`：

```toml
daemons = "vendor/microduck"
rl = "vendor/microduck_rl"
state = "~/.cache/agentd-sim"
mode = "sim"            # 或 "fidelity"
scene = "cluttered"
view = false
camera = false
media = false
[ports]
body = 7801
frame = 7901
view = 7902
media = 8080
[fidelity]
latency_ms = 45
scale = 0.94
```

三种入口：文件、`--set key=value`、`-c other.toml`。不读环境变量。
`cargo xtask sim config|get|env` 供脚本读取。

`mode = "fidelity"` 在 robotd 与客户端之间加 `sim/fidelity.py`：里程计 ×0.94、航向漂移
0.012 rad/m、+45 ms 抖动、丢帧、电压跌落。

相机退化：`[camera] degrade = true`（模糊、噪声、更高压缩的 JPEG）。

## 级别

| 级别 | 组成 | 证明 |
|---|---|---|
| L1 | `agentd-test-support` 的假 robotd | 接线、频率、guard、收敛 |
| L2 | MuJoCo、`mediad --sim-camera`、`tofd --sim` | 物理、策略、摔倒 |
| L3 | 真机 | 舵机、电池、网络 |

## 场景与深度

默认 `sim/scenes/cluttered.xml`：地板、篮球、矮桌、木箱、路锥。`scene = "empty"` 是上游空场景。
模型与网格在 `vendor/microduck_rl`（CC-BY-NC-SA）。

`tofd` 向身体要 `{"op":"tof"}`：8×8 射线、45° 视场、4 m、ST 状态码（5/9 有效，255 无目标）。
头朝下，所以下面几行总是地板，与真机一致。

## 端口

| 端口 | 用途 |
|---|---|
| 7801 | 身体：舵机、IMU、trunk |
| 7901 | 头部相机，UYVY 640×360 |
| 7902 | 第三人称 RGB 480×270，10 Hz |
| 8080 | `mediad` 控制台与 `/frame` |

## 多个假鸭子

```sh
cargo run -p agentd-puppet -- --dir /tmp/ducks --instances 16 --speed 5
# <dir>/<n>/duck.sock、map.sock、<dir>/manifest.json
```

每个实例独立；`--speed` 超过约 5 会让闭环动作来回找点。`python/rua_env` 封装了这些
（`DuckEnv`、`EnvPool`、`Task`）。训练用假鸭子，评估用 MuJoCo。

## 平台

| | macOS | Linux |
|---|---|---|
| `--set view=true` | `mjpython` | python |
| 相机 | `brew install gstreamer libnice-gstreamer` | `libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev` |
