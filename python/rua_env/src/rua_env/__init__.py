"""MicroDuck's tool surface as episodes.

The duck is a process: `agentd serve --mcp` speaks JSON-RPC on stdin/stdout, and the fake duck
(`agentd-fake`) or the MuJoCo stack answers behind it. This package owns the process lifetime and
gives a training loop `reset()` / `call()` / `reward()` — nothing about the robot's semantics is
re-implemented here.
"""

from .duck import Duck, ToolResult
from .env import DuckEnv, Task
from .farm import FakeFarm
from .pool import EnvPool

__all__ = ["Duck", "DuckEnv", "EnvPool", "FakeFarm", "Task", "ToolResult"]
