# 契约

> [English](../contracts.md) · **中文**

这些数字就是接口。

## 频率

| 层 | 频率 |
|---|---|
| 模型 | 0.2–1 Hz |
| skill loop | 20 Hz / 50 ms；deadman 500 ms |
| 遥测 | 25 Hz |
| 控制 | 50 Hz |

## 步态区间

低于下限就站着不动；`Law` 用 `floor()`：要么不给前进速度，要么给能走的速度。

| vx | 4 s 位移 |
|---|---|
| 0.10 | 0.0055 m |
| 0.15 | 0.012 m |
| 0.20 | 0.461 m |
| 0.25 | 0.689 m |
| 0.30 | 0.786 m |
| 0.40 | 0.928 m |

| vyaw | 1.2 s 转速 |
|---|---|
| 0.8 | 0.002 rad/s |
| 1.1 | 0.018 rad/s |
| 1.2 | 0.243 rad/s |
| 1.3 | 0.316 rad/s |
| 1.6 | 0.888 rad/s |

真机数据。仿真下限更高：0.18/0.22 时 6–8 mm，0.26 时 0.191 m，0.28 时 0.240 m。

`Law::default()`：`k_linear 1.6`、`k_yaw 2.2`、`max_vx 0.35`、`min_vx 0.22`、`max_vy 0.12`、
`max_vyaw 1.8`、`min_vyaw 1.25`、`rotate_first_rad 0.7`。`goto`/`step` 容差 5 cm / 0.12 rad，
默认 20 s，1–120 s。

`Law::for_mode("roller")`：`k_linear 1.8`、`min_vx 0`、`max_vy 0`、`min_vyaw 0`。
轮胎上尚未实测。

保持 `posture`（`active: true`）时 robotd 停止走路；先清掉再 `step`/`goto`/`drive`。

## Guard 顺序

1. `fallen`
2. `yielded`（手柄按住）
3. `yielded`（松开 < 1500 ms）
4. `taken`（`autonomous`）
5. `taken`（别的客户端在写）
6. `disabled`
7. `not_homed` / `unknown`（6 s 宽限）
8. `low_battery`（6.9 V）
9. `blocked`（前方 < 0.25 m 且 vx > 0）
10. 调用方超时 / 取消 → `robot.stop()`

2–6 什么都不发：robotd 是 last-writer-wins，发 `stop` 就是抢方向盘。

`robot.init` 上电回 home，不启动策略；冷启动需要 `robot.enable {on:true}`。`settle wake`
依次做 `enable`、`init`、坐下时 `sit_toggle`。

## 动作结束

| 条件 | 值 | 结果 |
|---|---|---|
| stalled | 6 tick 内最好进展 < 2 mm | `stalled` |
| diverging | 连续 3 tick 远离 ≥ 2 cm | `diverging` |
| preempted | `Lease::cancelled()` | `preempted` |

一个 `Resource` 一个持有者，动作排队。`executed` 为 `none`/`some`/`unknown`。面板 teleop 与
`cancel` 抢占；手柄、`autod`、别的客户端结束为 `yielded`/`taken`。

## 观测

- `volts` 来自每 2 s 轮询的 `robot.health`。
- `frame_age_ms > 500` 或 IPC 关闭 → `gate no_telemetry`。
- `homed` 为 `true`/`false`/`null`；`null` 不是 `false`。
- `where` 永远是 `odom`：开机为原点，沿开机朝向，重启重置，会漂移。

## 构建与网络

- 默认 feature 为空；`just matrix` 覆盖六种组合。
- 默认无 TLS，依赖图里没有 C；`rustup target add aarch64-unknown-linux-musl` + `rust-lld` 即可交叉编译。
- 面板默认 `0.0.0.0:8770`，启动打印地址；没有认证。
