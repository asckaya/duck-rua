"""Task files: data for the goal, a registry name for the check, code stays in the caller."""

from __future__ import annotations

import tomllib
from pathlib import Path
from typing import Any

from .checks import CHECKS, REWARDS
from .models import Episode, Task


def task_from_mapping(data: dict[str, Any]) -> Task:
    options: dict[str, Any] = {"goal": str(data.get("goal", "")), "max_steps": int(data.get("max_steps", 8))}
    if (spec := data.get("success")) is not None:
        name = spec["check"]
        if name not in CHECKS:
            raise KeyError(f"no check named {name!r}; known: {sorted(CHECKS)}")
        check = CHECKS[name]
        args = {key: value for key, value in spec.items() if key != "check"}
        options["success"] = lambda episode, _check=check: bool(_check(episode, args))
    if (spec := data.get("reward")) is not None:
        name = spec["name"]
        if name not in REWARDS:
            raise KeyError(f"no reward named {name!r}; known: {sorted(REWARDS)}")
        options["reward"] = REWARDS[name]
    return Task(**options)


def load_task(path: Path) -> Task:
    with path.open("rb") as stream:
        return task_from_mapping(tomllib.load(stream))


def describe(task: Task) -> Episode:
    return Episode(task=task.goal)
