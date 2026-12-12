# Tools

> [English](../tools.md) · **中文**

22 个 tool 是模型能看到的全部。每个动作都有终点，失败归因到 `stop`，并附一句 `hint` 说明下一步。

| tool | 用途 | 返回 |
|---|---|---|
| `observe` | 一次读全：pose、电压、policy、谁在开车、会不会被拒、头部深度最近一格、地图里的位置、地图有多大。不动车；`json: true` 返回结构化观测而不是句子 | `text`，可 JSON |
| `where` | 只要坐标，带 `frame` 名：`odom`（默认）或 `map` | `frame odom  x=… y=… yaw=…`；`frame: map` 需要 `mapd` |
| `see` | 看一眼前面，可先用 `x`/`y`/`z`（躯干系，米）把头转过去。返回 **图片** 和拍摄时的位姿/时刻，识别交给模型 | `text` + JPEG |
| `scan` | 转一圈看四周。`steps` 1–8，`images` 0–4（少于步数时等距取），每张约 14 kB base64；首行给出起点位姿与时刻 | `job`，`wait` 得 `text` + 最多 4 张图 |
| `head` | 头部四个关节（弧度）：`neck_pitch`、`head_pitch`、`head_yaw`、`head_roll`；省略的关节保持原角度，`alpha` 覆盖滑动速率 | `ok` / 越界 |
| `step` | 身体坐标：`forward` 米、`left` 米、`turn` 弧度。转向先做 | `job`，`wait` 得 `stop` + `travelled_m` |
| `goto` | `frame` 为 `odom`（默认）或 `map` 的一个点，闭环到 5 cm / 0.12 rad | `job`，`wait` 得 `stop` + `err_m` + `err_yaw_rad` |
| `place` | 命名地点：`remember`（帧 `map` 或 `odom`）、`forget`、`list`、`goto` | `ok` / 已存的名字 |
| `drive` | 给定 twist 走固定时长，或 `chunks` —— 最多 8 段 `[vx, vy, vyaw, seconds]` 连续回放（VLA 前缀）；twist 经 `motion::cap` 截断 | `job`，`wait` 得 `stop` + `travelled_m` |
| `act` | 跑一个一次性 skill，名字来自 `robot.policies`；`command` `[x,y,z]`（米）是策略类技能的目标 | `ok` / 拒绝原因 |
| `wait` | 收一个动作的结果；不给 `job` 就收最先结束的那个。`timeout_s` 默认等到结束（上限 300 秒），可显式给更短 | `stop` + 数字，或"还在排队/还在跑" |
| `cancel` | 按 `job` 停一个动作；不给 `job` 就全停并停鸭子 | `cancelled` |
| `stop` | 立刻停，不经过模型 | `stopped` |
| `speak` | 用鸭子自己的喇叭说一句话（要 `[tts] play`；没有就明说没有） | `ok` / 没有嘴或合成失败 |
| `say` | 播音效：`greet` `inquire` `chirp` `peck` `alarm` `coo` `wheee` `bwep` | `ok` / 未知名字 |
| `settle` | 身体在干什么，而不是去哪：`wake`（开策略、上电回 home、解除坐姿）/ `rest`（坐下→rest pose→断电→重启舵机，结束是 limp）/ `limp`（原地断电，会塌）/ `reboot`（重启舵机，结束断电） | `ok` / 四个名字提示 |
| `play` | 鸭子自己的玩法：`soccer`（找球、走过去、踢，自己会走）/ `theremin`（深度当琴，手是音高）/ `chorale`（找别的鸭子合唱，`piece` 用名字或 id）/ `laser`（跟地上的光点） | `ok` / 拒绝原因 |
| `face` | 连续的表情：`mouth` 0–1 张合；头顶灯 `light` 开关、`color`（white red green blue yellow cyan magenta）、`brightness` 0–1 | `ok` / 越界或没有灯 |
| `volume` | 喇叭音量（百分比）；省略 `level` 读，`0` 静音 | `ok` / 超过 100 或没有 mixer |
| `posture` | 站着的姿态偏移：`z` 蹲下（米）、`roll`/`pitch`（弧度）；**保持期间不走**（守护进程切到站立网络），`active:false` 立刻回正 | `ok` / 要偏移又要清空 |
| `mode` | 驱动方式：`walk` 两条腿、`roller` 轮子（无步态死区、不能横移）；`roller` 要求技能表里有 `roller_*`，没有就直接拒 | `ok` / 这只鸭子能走的模式 |
| `autonomy` | 把身体交给 `autod`（`on:true`）或收回来（`on:false`）；交出去时移动工具让位 | `ok` / 拒绝原因 |

`step` 是默认的"人说的地方"：`forward 0.5` 就是往前走半米，与坐标系无关。
`goto` 的 `frame`：`odom`（默认，原点在开机时确定，x 轴是那一刻的朝向，转身不转轴）或 `map`（`mapd` 的坐标，跨重启）。想按身体说话用 `step`。

`goto`、`step`、`drive`、`scan`、`place goto` 都立刻返回 job id，动作在后台跑，`wait` 收结果。

`scan` 的图片数少于步数时按等距取，例如 `steps 4, images 2` 拍第 1 与第 3 个朝向。

## 动作是一个 job

`goto`、`step`、`drive`、`scan` 立刻回一个 job id，动作在后台跑，`wait` 收结果。

- **一次一只鸭子只有一只手能开**：第二个动作排队，拿到轮子之前不会发命令。排队不是失败，`wait` 会告诉你它在排队。
- **`wait` 的 `timeout_s` 是"我等多久"，不是"它能跑多久"**：默认等到动作自己结束，短于动作预算合法，回一句"还在跑"。
- **`cancel` 只停你点的那一个**：排队中的动作没有 twist，取消它不会动鸭子；取消全部（不给 `job`）才停鸭子。要立刻站住用 `stop`。
- 面板 WASD 一按、手柄一碰，都算抢占——在跑的动作以 `preempted` 结束，鸭子停住。
- **`executed` 分开陈述**：`none`（没发出命令）、`some`（发了）、`unknown`（发出后连接断了）。`reached` 也可以是 `none`：起点就在容差内时，鸭子没有需要驱动的地方。

## Stop 原因

| `stop` | 含义 | 下一步 |
|---|---|---|
| `reached` | 到点 | — |
| `timeout` | 自己超时 | 换更小的目标或更长的 `timeout_s` |
| `stalled` | 命令发了，鸭子没动（步态死区、被压住、腿没使上劲） | 换更大一步或看 `observe` |
| `diverging` | 一 tick 一 tick 越来越远 | 重新 `observe`，多半是追着漂移的坐标跑 |
| `preempted` | 正在开时被别人拿走方向盘（手柄、`autod`、另一个进程） | 别抢回来，说出来 |
| `fallen` | 摔了，等 `autod` 起身 | 等 6 s 再 `observe` |
| `yielded` | 手柄在开 | 别重试，等 |
| `taken` | 鸭子在自己的程序里，或别人握着方向盘 | 别重试，说出来 |
| `not_homed` | 策略刚载入，还没站起来 | 等，`observe` 确认 `homed=yes`；`settle wake` 会启动它 |
| `disabled` | 配置里把策略关了（`[policy] enabled = false`） | 没有东西会驱动它；打开后重启 `robotd` |
| `unknown` | 守护进程还没回答它跑什么策略 | 等一秒再 `observe` |
| `low_battery` | 电压低于地板 | 充电 |
| `blocked` | 正前方有东西 | 转向或换路线 |
| `no_telemetry` | 没有新帧（断链或守护进程卡住） | 检查 `robotd` |

## guard 链

按顺序，第一条命中即返回。第 2–6 条只回答，不发命令。

1. `fallen` — 摔倒了；等 `autod` 起身，最多 6 s
2. `yielded` — 手柄在开车（`move.source == "padd"` 且不是 deadman）
3. `yielded` — 手柄刚松开（`pad_handback` 默认 1.5 s：deadman 0.5 s + `autod` 1 s）
4. `taken` — `autonomous` 为真，鸭子在自己跑
5. `taken` — `move.source` 是一个既不是我们、也不是 `padd` 的活着的写入者
6. `disabled` — `robot.policies` 说 `enabled: false`；等待没有意义
7. `not_homed` / `unknown` — 还没站起来，或守护进程没回答；宽限 6 s，等待期不发命令
8. `low_battery` — 低于 6.9 V
9. `blocked` — 正前方 25 cm 内有东西且要前进；探针是本 tick 真正要发的命令
10. 调用方超时 / 取消 / panic — `robot.stop()`

`observe` 的 `drive` 行给出 `source`、`pad_held`、`autonomous`、`clamped_by`，模型在看之前就知道
车是不是它的。

`tof` 行给出头部深度最近的一格：`tof    8x8 raw, 49 of 64 zones ranged; nearest 0.376 m at row 7 col 6`，
没有传感器时说明原因（`tofd` 不在就是 `no reading (tofd not answering; it is a separate daemon)`）。
写的是行列而不是方向：zone 在传感器坐标系里，变成「左前方」要头部正向运动学。头朝下看，最近的一格
通常是眼前的地板，所以 `guard` 的 `blocked` 不看它（`blocked` 用的是本 tick 要发的命令 + 前向 ToF 锥，
见 [`contracts.md`](contracts.md)）。
