# 训练接口

> [English](../interface.md) · **中文**

训练仓库需要的，以及本仓库承诺不会悄悄改的。

## 传输

假鸭子和工具都在当前进程里（`rua_env.native`，由 maturin 构建的 PyO3 模块）。`Duck`/`DuckEnv`
对它使用 `initialize` / `tools/list` / `tools/call` 的形状；没有 socket，也没有子进程。

## Episode

`DuckEnv()` 启动一只新假鸭子、它的 `mapd` 和工具面。

`python/rua_env` 负责生命周期：`reset()` 返回结构化观测；`call(tool, **args)` 执行一个工具；
`step_tool(tool, **args)` 等 motion 的 job 结束再观测，返回
`StepResult(observation, result, reward, done, truncated, info)`；之后 `finished()`、`reward()`、
`close()`。`reset()` 关掉上一个假鸭子再建一个新的，状态不跨 episode。`brief=True` 把工具描述压成
一句（schema 从 20.5 KB 到 12.8 KB）。

`seed`、`start=(x, y, yaw)`、`spread` 在每次 reset 采样新的初始位姿。`timeout_s` 截断 episode；
`EnvPool(tasks=[...])` 为每个槽分配任务。`tools=` 选择工具类：`always`、`locomotion`、`head`、
`camera`、`map`、`sound`、`speech`、`light`、`config`（也支持单个名字和 `-类`）。结果带 `code`
（`ok`、`refused`、`invalid`、`unavailable`、`timeout`、`not_reached`、`budget`、`done`、`failed`）
和解码后的 `images` 字节。

## 任务

任务用数据，检查用代码。

```python
from rua_env import Task, register_check

register_check("near_origin", lambda episode, args: episode.observation["pose"]["x"] < args["x"])

task = Task(
    goal="walk a little and look",
    max_steps=6,
    success=lambda episode: episode.observation is not None,
    reward=lambda episode: 1.0 if episode.calls("step") else 0.0,
    shaping=lambda step, episode: -0.01 if step.failed else 0.0,
)
```

内置检查：`gate_clear`、`text_contains`、`pose_within`、`reached`、`used`；奖励：`success`、
`success_minus_steps`。缺失的名字抛 `KeyError` 并列出已有的。

## Episode 内容

`steps`（名字、参数、文本、失败、job、毫秒）、`observation`（`observe(json=True)`）、`text`、
`reason`（`answered`、`max_steps`、`cancelled`、`running`）、`task`。

`max_steps` 只计移动：`observe`、`where`、`wait`、`cancel`、`stop` 免费。

## 并发

`EnvPool(n)` 在一个事件循环里跑 `n` 个 `DuckEnv`。16 个槽就是 16 个进程内假鸭子加它们的
`mapd` socket，不是 16 个守护进程。MuJoCo 评估要少一些：每个身体实时占一个核。

## 兼容性

工具名、参数字段、`observe(json=True)` 的结构是接口。速度超过约 5 会让控制器来回找点
（按 20 ms tick 调参）。
