# rua-env

Episodes for MicroDuck's tool surface, for RL training and evaluation in Python.

The duck is a process: `agentd serve --mcp` speaks JSON-RPC on stdin/stdout, and either
`agentd-fake` (no physics, a unicycle, milliseconds) or the MuJoCo stack answers behind it. This
package owns the process lifetime and gives a training loop three verbs — `reset()`, `call()`,
`reward()` — and nothing about the robot's semantics is re-implemented here.

```python
import anyio
from pathlib import Path
from rua_env import DuckEnv, EnvPool, Task


async def one():
    task = Task(goal="walk forward", success=lambda text: "gate   clear" in text)
    async with DuckEnv(Path("/tmp/duck-0"), speed=5.0, task=task) as env:
        await env.step(forward=0.2)
        return await env.reward()


async def group():
    async with EnvPool(16, Path("/tmp/ducks")) as pool:
        results = await pool.step(forward=0.2)  # 16 episodes, one task group
        return await pool.rewards()
```

## Tasks and rewards

A task is data, a check is code, and the registry is the bridge. Three callables, all optional:

```python
from rua_env import Task, register_check

register_check("near_origin", lambda episode, args: episode.observation["pose"]["x"] < args["x"])

task = Task(
    goal="walk a little and look",
    max_steps=6,
    success=lambda episode: episode.observation is not None,
    reward=lambda episode: 0.9 + 0.1 * len(episode.calls("step")),
    shaping=lambda step, episode: -0.01 if step.failed else 0.0,
)
```

`Task` before the run, `Episode` after it: `steps` (every call), `observation` (structured), `text`
(the same as JSON), `reason`. The budget charges motions, not looks. Task files are TOML and name a
registered check — `load_task("tasks/corner.toml")`.

The full contract, including what this package promises not to change, is
[`docs/interface.md`](../../docs/interface.md).

## Why it is shaped this way

- **One process per episode.** Jobs, guards and the pose are process state; two rollouts sharing
  a client would share a job table. Sixteen slots are sixteen `agentd` processes (about 30 MB
  each) beside one fake farm — that is the isolation, not a flag.
- **`speed` compresses simulated seconds.** A plant with no physics cannot get time wrong; 5×
  turns a one-second walk into two hundred milliseconds. The real MuJoCo stack stays at 1× and is
  what you evaluate on. Speeds above ~5 fight the motion controller, which is tuned for 20 ms
  ticks — raise it for `observe`-only workloads, not for `step`.
- **Reward reads the sentence a person reads.** A task whose success cannot be judged from what
  the tools printed is a task whose reward lives somewhere else; this package has no somewhere
  else.

## Toolchain

`uv` for environments and locking, Python 3.12+ (`type` parameters, `TaskGroup`), `anyio` for
structured concurrency (one backend — asyncio — because the boundary is processes), `pydantic`
for the two models, `msgspec` for the wire, `httpx` for the HTTP transport, `ruff` for lint and
format, `tach` for module boundaries **and** its pytest plugin (unaffected tests are skipped),
`pytest-xdist` for the workers.

```sh
uv sync --extra dev
uv run pytest          # -n auto, via addopts
uv run ruff check . && uv run ruff format --check .
uv run tach check      # the import graph, not the tests
```

## On a Rust extension

A round trip is **1.4 ms** over the pipe (1000 observations, warm). An LLM turn is two orders of
magnitude slower, so a PyO3 module embedding the fake sim would optimise the wrong thing. If a
profile ever says otherwise, the place to add it is a `rua_env._native` backend implementing the
same `Transport` protocol, with a parity test against the pipe — not a rewrite of the tools.
