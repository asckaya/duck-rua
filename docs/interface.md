# Training interface

What a training repo needs, and what this repo promises not to change silently.

## Transport

The fake duck and the tools run in this process (`rua_env.native`, a PyO3 module built by maturin).
`Duck`/`DuckEnv` speak the `initialize` / `tools/list` / `tools/call` shapes to it; no socket or
child process is involved.

## An episode

`DuckEnv()` starts a fresh fake duck, its `mapd` and the tool surface.

`python/rua_env` owns the lifetime: `reset()` returns the structured observation;
`call(tool, **args)` runs one tool; `step_tool(tool, **args)` waits for a motion's job, observes, and
returns `StepResult(observation, result, reward, done, truncated, info)`; then `finished()`,
`reward()`, `close()`. `reset()` closes the previous fake and builds a new one, so nothing survives an
episode. `brief=True` shortens tool descriptions to one sentence (20.5 KB of schema to 12.8 KB).

`seed`, `start=(x, y, yaw)` and `spread` sample a fresh pose per reset. `timeout_s` truncates the
episode; `EnvPool(tasks=[...])` assigns one task per slot. `tools=` selects the advertised classes:
`always`, `locomotion`, `head`, `camera`, `map`, `sound`, `speech`, `light`, `config` (individual names and
`-class` are allowed). Results carry `code` (`ok`, `refused`, `invalid`, `unavailable`, `timeout`,
`not_reached`, `budget`, `done`, `failed`) and `images` as decoded bytes.

## Tasks

A task is data, a check is code.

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

Built-ins: checks `gate_clear`, `text_contains`, `pose_within`, `reached`, `used`; rewards
`success`, `success_minus_steps`. `register_check` / `register_reward` add names; a missing name
raises `KeyError` listing what exists.

## Episode

`steps` (name, args, text, failed, job, ms), `observation` (`observe(json=True)`), `text`, `reason`
(`answered`, `max_steps`, `cancelled`, `running`), `task`.

`max_steps` charges motions only: `observe`, `where`, `wait`, `cancel`, `stop` are free.

## Concurrency

`EnvPool(n)` drives `n` `DuckEnv`s in one event loop. Sixteen slots are sixteen in-process fakes
plus their `mapd` sockets, not sixteen daemons. MuJoCo evaluation wants fewer: one core per body at
real time.

## Compatibility

Tool names, argument fields, and `observe(json=True)`'s shape are the interface. Speed above ~5
makes the motion controller hunt (tuned for 20 ms ticks).
