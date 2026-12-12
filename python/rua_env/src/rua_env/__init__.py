"""MicroDuck's tool surface as episodes.

The duck is a process: `agentd serve --mcp` speaks JSON-RPC on stdin/stdout, and the fake duck
(`agentd-fake`) or the MuJoCo stack answers behind it. This package owns the process lifetime and
gives a training loop `reset()` / `call()` / `reward()` — nothing about the robot's semantics is
re-implemented here.
"""

from .checks import CHECKS, REWARDS, register_check, register_reward
from .duck import Duck
from .env import DuckEnv
from .farm import FakeFarm
from .models import Episode, Step, Task, ToolResult
from .pool import EnvPool
from .tasks import load_task, task_from_mapping

__all__ = [
    "CHECKS",
    "REWARDS",
    "Duck",
    "DuckEnv",
    "EnvPool",
    "Episode",
    "FakeFarm",
    "Step",
    "Task",
    "ToolResult",
    "load_task",
    "register_check",
    "register_reward",
    "task_from_mapping",
]
