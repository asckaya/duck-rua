# rua-env

Episodes for MicroDuck's tool surface: the fake duck and the tools in this process, no child
processes.

```python
from rua_env import DuckEnv, EnvPool, Task


async def one():
    env = DuckEnv(speed=5.0, task=Task(goal="walk", max_steps=8))
    observation = await env.reset()
    while not env.done:
        step = await env.step_tool("step", forward=0.2)  # waits for the job, then observes
        observation = step.observation
    episode = await env.finished()
    await env.close()
    return episode


async def group():
    async with EnvPool(16, seed=1, spread=(0.5, 0.5, 3.14)) as pool:
        await pool.step_tool("observe")
        return await pool.rewards()
```

`reset()` returns the first observation. `call(tool, **args)` executes one tool; `step_tool(tool, **args)`
returns `StepResult(observation, result, reward, done, truncated, info)`. `observe`, `where`, `wait`,
`cancel` and `stop` are free; the budget charges motions. `finished()` returns the episode with the
final observation and reason (`success`, `max_steps`, `timeout`, `answered`).

The native client awaits each tool through PyO3 and decodes job IDs and images from the structured
result. A motion with automatic waiting counts as one step. Its duration includes the wait and
its shaping reward uses the final outcome. If a pool reset fails, the pool closes every slot
before raising the task group error.

## The in-process fake

`rua_env.native` is a PyO3 module built by maturin: `uv sync` compiles it (a Rust toolchain is
required; after changing the Rust side run `uv sync --reinstall-package rua-env`). `DuckEnv` uses it
directly, so there is no import layer and no subprocess. `from rua_env import Native` is the
low-level handle; `rua_env.native` is only where the compiled code lives.

The fake includes `mapd`, so `place remember/goto` work. It has no camera and no TTS — the fake
robot has neither — so `see` and `speak` answer `unavailable`; every other tool behaves like the
real surface.

## Tool classes

`tools=` selects what the env advertises (and refuses hidden calls):

| class | tools |
|---|---|
| `always` | observe, where |
| `locomotion` | step, goto, drive, act, settle, posture, play, wait, cancel, stop |
| `head` | head |
| `camera` | see, scan |
| `map` | place |
| `sound` | say, volume |
| `speech` | speak |
| `light` | face |
| `config` | mode, autonomy, skills, policy_list, policy_load, skill_add, skill_remove |

`tools="all,-camera"` is a duck without a camera; `tools="always,locomotion"` is a navigation-only
surface. Individual names work too (`tools="all,-play"`). Unknown names fail at startup.

## Errors and pictures

Every result carries `code`: `ok`, `refused` (the robot's guard said no), `invalid` (bad arguments,
unknown skill/place/sound), `unavailable` (no camera/tof/map/speaker), `timeout`, `not_reached` (a
motion gave up), `budget`, `done`, `failed`. Reward shaping can branch on it without reading text.

`see` and `scan` keep their pictures in `result.images` (`Image(mime, data)`); the MCP text is still
there for a text-only policy.

## Randomization and deadlines

`seed`, `start=(x, y, yaw)` and `spread=(x, y, yaw)` sample a fresh start pose per reset; the same
seed replays the same sequence. `timeout_s` truncates an episode after that many wall seconds.
`EnvPool(tasks=[...])` assigns one task per slot. `task`/`tasks` carry `success`, `reward` and
`shaping` callbacks; the budget only counts motions.

## Performance

A fresh env boots in a few milliseconds, `reset()` in a few milliseconds, `observe` in tens of
microseconds, and a 0.2 m `step` in ~150–200 ms at `speed=4–5`. Eight envs boot in ~20 ms. `brief=True` sends one sentence per tool: the
22-tool schema falls from 20.5 KB to 12.8 KB. `uv sync --extra perf` adds uvloop;
`uvloop.run(main())` shaves ~10%.

`speed` compresses simulated time: 5× turns a one-second walk into 200 ms. Above ~5 the controller
overshoots; raise it for observe-only tasks, never for MuJoCo at 1×.

## Training helpers

`chat_tools(await env.tools())` maps the MCP schemas to OpenAI tool definitions;
`initial_messages(task)` and `episode_messages(episode)` turn a transcript into chat messages.

```sh
uv sync --extra dev
uv run pytest
uv run ruff check . && uv run tach check
uv run python bench.py
```

The fake duck is the unit; nothing about the robot's semantics is re-implemented here.
