# 训练接口

训练仓需要这个仓库提供什么，以及这个仓库承诺不悄悄改什么。训练本身——数据集、GRPO、推理
服务——有意留在别处。

## 两种传输，一份契约

| | 怎么用 | 什么时候 |
|---|---|---|
| stdio | `agentd serve --mcp`，stdin/stdout | 一条 episode、不用分端口、随进程结束 |
| HTTP | `agentd serve --mcp --http HOST:PORT`，`/mcp` 上的 streamable HTTP | 一个 daemon 多个客户端，或集群偏好 URL |

两者说同一套 JSON-RPC：`initialize`，然后 `tools/list` 与 `tools/call`。`tools/list` 的答案就是
契约——名字、说明、JSON Schema——prompt 就是从它渲染出来的。一个传输上能用的 MCP 客户端，换一种
也能用。

## 一条 episode

鸭子的状态（位姿、job、地图、坐姿）是进程状态，所以一条 episode 就是一只鸭子前的一个 `agentd`：

```
agentd-fake --dir DIR --instances 1 --speed 5     # 一个世界（或 `sim up` 起 MuJoCo）
agentd --socket DIR/0/duck.sock --map DIR/0/map.sock serve --mcp
```

`python/rua_env` 负责这段生命周期：

- `DuckEnv.reset()` —— 起一对新进程，返回第一次 `observe`
- `DuckEnv.call(tool, **args)` —— 一次 tool 调用，并记录
- `DuckEnv.observe_json()` —— 结构化观测，给 verifier 用
- `DuckEnv.finished()` —— `Episode`：调用记录、最终观测、为什么结束
- `DuckEnv.reward()` —— `Task.score(finished())`
- `DuckEnv.close()` —— 停两个进程；幂等

`reset()` 是唯一真正的复位：fake 进程被杀掉重起，所以上一条的 job、位姿、地图都不会留下。

## 写一个任务

任务是数据，check 是代码，registry 是桥。

```python
from rua_env import Task, register_check

register_check("near_origin", lambda episode, args: episode.observation["pose"]["x"] < args["x"])

task = Task(
    goal="往前挪一点再看一圈",
    max_steps=6,
    success=lambda episode: episode.observation is not None,
    reward=lambda episode: 1.0 if episode.calls("step") else 0.0,
    shaping=lambda step, episode: -0.01 if step.failed else 0.0,
)
```

三个扩展点都是可调用对象：`success`（对最终 `Episode` 的谓词）、`reward`（同一对象的标量）、
`shaping`（每步的项，运行时累加）。`reward` 默认是 `1.0 if success else 0.0`。

同一份任务写成文件，给住在数据里的任务集：

```toml
goal = "走到墙角"
max_steps = 8

[success]
check = "pose_within"
x = 0.3
y = 0.0
radius = 0.1

[reward]
name = "success_minus_steps"
```

内置 check：`gate_clear`、`text_contains`、`pose_within`、`reached`、`used`。内置 reward：
`success`、`success_minus_steps`。`register_check` / `register_reward` 加名字；名字不在 registry
里会抛 `KeyError` 并列出已有的。

## `Episode` 里有什么

- `steps` —— 每次 tool 调用：名字、参数、文本、是否失败、job、毫秒
- `observation` —— `observe(json=True)` 的答案（位姿、gate、电压、地图位姿……）
- `text` —— 同一份观测的 JSON，给按字符串写的 check
- `reason` —— `answered`、`max_steps`、`cancelled`、`running`
- `task` —— 目标，抄一份进来

预算（`max_steps`）只对动作收费，不对"看"收费：`observe`、`where`、`wait`、`cancel`、`stop` 免费，
因为"看一眼也要付费"的策略会学会不看。

## 并发

`EnvPool(n)` 是 `n` 个独立 `DuckEnv`，由一个 anyio task group 驱动。一个槽里的 `wait` 慢，只挂起
那条协程，不挡别的。十六个槽是十六个 `agentd` 进程（各约 30 MB）加一个 fake farm；MuJoCo 评测要
少一些，因为每个机体实时吃一个核。

## 兼容性

- tool 名字、参数字段、`observe(json=True)` 的形状，就是接口。
- MCP `initialize` 的答案带 daemon 名与版本；`Duck` 拒绝不是 `agentd` 的服务端，所以 URL 写错会在
  连接时失败，而不是在第一次算奖励时。
- `speed` 超过 5 左右会让运动控制器来回找点而不是停住（它按 20 ms 节拍整定）。按负载选 `speed`，
  不要按墙钟。
