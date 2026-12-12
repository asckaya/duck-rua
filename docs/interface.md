# The training interface

What a training repo needs from this one, and what this one promises not to change without saying
so. Training itself — datasets, GRPO, model serving — lives elsewhere on purpose.

## Two transports, one contract

| | how | when |
|---|---|---|
| stdio | `agentd serve --mcp` on stdin/stdout | one episode, no port to allocate, dies with the process |
| HTTP | `agentd serve --mcp --http HOST:PORT`, MCP streamable HTTP at `/mcp` | one daemon, many clients, or a cluster that prefers URLs |

Both speak the same JSON-RPC: `initialize`, then `tools/list` and `tools/call`. The `tools/list`
answer is the contract — names, descriptions and JSON Schemas — and it is what a prompt is rendered
from. An MCP client that works with one transport works with the other.

## An episode

A duck's state (pose, jobs, map, seat) is process state. One episode is therefore one
`agentd` process in front of one duck:

```
agentd-fake --dir DIR --instances 1 --speed 5     # a world (or `sim up` for MuJoCo)
agentd --socket DIR/0/duck.sock --map DIR/0/map.sock serve --mcp
```

`python/rua_env` owns that lifetime:

- `DuckEnv.reset()` — start a fresh pair, return the first `observe`
- `DuckEnv.call(tool, **args)` — one tool call, recorded
- `DuckEnv.observe_json()` — the structured observation, for a verifier
- `DuckEnv.finished()` — the `Episode`: transcript, final observation, why it ended
- `DuckEnv.reward()` — `Task.score(finished())`
- `DuckEnv.close()` — stop both processes; idempotent

`reset()` is the only true reset: the fake process is killed and started again, so no job, no pose
and no map survives from the last episode.

## Writing a task

A task is data; a check is code; the registry is the bridge.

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

Three extension points, all callables: `success` (predicate over the finished `Episode`),
`reward` (scalar over the same), `shaping` (per-step term, added as the episode runs). The default
`reward` is `1.0 if success else 0.0`.

The same task as a file, for a suite that lives in data:

```toml
goal = "walk to the corner"
max_steps = 8

[success]
check = "pose_within"
x = 0.3
y = 0.0
radius = 0.1

[reward]
name = "success_minus_steps"
```

Built-in checks: `gate_clear`, `text_contains`, `pose_within`, `reached`, `used`. Built-in rewards:
`success`, `success_minus_steps`. `register_check` / `register_reward` add names; a name missing
from the registry is a `KeyError` that lists what exists.

## What an `Episode` holds

- `steps` — every tool call: name, arguments, text, failed, job, milliseconds
- `observation` — the `observe(json=True)` answer (pose, gate, volts, map pose, …)
- `text` — the same observation as JSON, for checks written against strings
- `reason` — `answered`, `max_steps`, `cancelled`, `running`
- `task` — the goal, copied in

The budget (`max_steps`) is charged to motions, not to looks: `observe`, `where`, `wait`, `cancel`
and `stop` are free, because a policy that is charged for looking learns not to look.

## Concurrency

`EnvPool(n)` is `n` independent `DuckEnv`s driven by one anyio task group. A slow `wait` in one slot
parks that coroutine and nothing else. Sixteen slots are sixteen `agentd` processes (≈30 MB each)
beside one fake farm; MuJoCo evaluation wants fewer, because each body is a core at real time.

## Compatibility

- Tool names, argument fields and the shape of `observe(json=True)` are the interface.
- The MCP `initialize` answer carries the daemon's name and version; `Duck` refuses a server that
  is not `agentd`, so a typo in a URL fails at connect rather than at the first reward.
- Speed above about five makes the motion controller hunt instead of stopping (it is tuned for
  20 ms ticks). Set `speed` for the workload, not for the wall clock.
