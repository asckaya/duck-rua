"""MicroDuck's tool surface as episodes: the fake duck and its tools in this process."""

from .checks import CHECKS, REWARDS, register_check, register_reward
from .duck import Duck
from .env import DuckEnv
from .messages import chat_tools, episode_messages, initial_messages
from .models import Episode, Image, Step, StepResult, Task, ToolResult
from .pool import EnvPool
from .tasks import load_task, task_from_mapping

__all__ = [
    "CHECKS",
    "REWARDS",
    "Duck",
    "DuckEnv",
    "EnvPool",
    "Episode",
    "Image",
    "Step",
    "StepResult",
    "Task",
    "ToolResult",
    "chat_tools",
    "episode_messages",
    "initial_messages",
    "load_task",
    "register_check",
    "register_reward",
    "task_from_mapping",
]


def __getattr__(name: str) -> object:
    if name == "Native":
        from .native import Native

        return Native
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
