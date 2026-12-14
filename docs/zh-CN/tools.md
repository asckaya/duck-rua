# 工具

> [English](../tools.md) · **中文**

27 个工具，唯一来源是 `crates/agentd-mcp/src/catalog.rs`。这里只讲 job 和 stop。

移动类（`goto`、`step`、`drive`、`scan`、`place goto`）立刻返回 job id，`wait` 收集结果。

- 同一时间只有一只手：第二个动作排队，拿到轮子前不发命令。
- `wait.timeout_s` 是调用方等多久，不是动作的预算；默认等到动作结束（上限 300 s）。
- `cancel` 结束指定 job；不带 id 结束全部并停车。
- 手柄或面板 teleop 会抢占（`preempted`）。
- `executed` 说明是否真的发过命令：`none` / `some` / `unknown`。

## 策略与技能

`skills` 和 `policy_list` 是读；`policy_load`、`skill_add`、`skill_remove` 是写。每一次写都是一个 IPC
调用，文件归 `robotd` 管：它自己写 `robotd.toml` 再 reload，所以这里不用重启任何东西，也不需要
`/etc` 的写权限。

守护进程不接受的，原样转述而不在这里猜：图不是 `obs[1,61] -> actions[1,14]`；正在驱动时热换；内置技能
（`ground_pick`、`sit_toggle`）没有条目可删。`policy_load` 要绝对路径 —— 守护进程不解析相对路径，它的工作
目录不是调用方的。

## Stop 原因

| `stop` | 含义 | 下一步 |
|---|---|---|
| `reached` | 到达容差内 | 继续 |
| `timeout` | 超时 | 更近的目标或更长 `timeout_s` |
| `stalled` | 发了命令但没动 | 加大步长，或 `observe` |
| `diverging` | 越走越远 | `observe`，坐标在漂 |
| `preempted` | 被抢 | 别抢回来 |
| `fallen` | 摔倒 | 等站起来，再 `observe` |
| `yielded` | 人在用手柄 | 等 |
| `taken` | 鸭子自己的程序或别人在开 | 等 |
| `not_homed` | 策略已加载但没站起来 | 等；`settle wake` |
| `disabled` | 配置里策略关闭 | 改 `robotd.toml` 后重启 |
| `unknown` | 还没答策略状态 | 等一下再 `observe` |
| `low_battery` | 低于 6.9 V | 充电 |
| `blocked` | 前方 25 cm 内有东西 | 转向 |
| `no_telemetry` | 没有新帧 | 查 `robotd` |

## Guard 顺序

`fallen` → `yielded`（按住）→ `yielded`（松开 < 1.5 s）→ `taken`（`autonomous`）→ `taken`（别人在写）
→ `disabled` → `not_homed`/`unknown`（6 s 宽限）→ `low_battery` → `blocked`（仅前进）→ 超时/取消。

2–5 只回答，不发任何命令。`observe` 的 `drive` 行给出同样的信息；`tof` 行给最近区域
（行、列，传感器坐标系，不是方向）。
