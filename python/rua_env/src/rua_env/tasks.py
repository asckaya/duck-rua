"""Task files: data for the goal, a registry name for the check, code stays in the caller."""

from __future__ import annotations

import tomllib
from pathlib import Path
from typing import Any

from .checks import CHECKS, REWARDS
from .models import Episode, Task


def task_from_mapping(data: dict[str, Any]) -> Task:
    """Build a `Task` from the same shape a TOML file holds.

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
    """
    success_spec = data.get("success")
    if success_spec is None:

        def success(episode: Episode) -> bool:
            return "gate   clear" in episode.text

    else:
        name = success_spec["check"]
        if name not in CHECKS:
            raise KeyError(f"no check named {name!r}; known: {sorted(CHECKS)}")
        args = {key: value for key, value in success_spec.items() if key != "check"}
        check = CHECKS[name]

        def success(episode: Episode, _check: object = check) -> bool:
            return bool(_check(episode, args))  # type: ignore[operator]

    reward_spec = data.get("reward")
    reward = None
    if reward_spec is not None:
        name = reward_spec["name"]
        if name not in REWARDS:
            raise KeyError(f"no reward named {name!r}; known: {sorted(REWARDS)}")
        reward = REWARDS[name]

    return Task(
        goal=str(data.get("goal", "")),
        max_steps=int(data.get("max_steps", 8)),
        success=success,
        reward=reward,
    )


def load_task(path: Path) -> Task:
    with path.open("rb") as stream:
        return task_from_mapping(tomllib.load(stream))


def describe(task: Task) -> Episode:
    """A zero-step episode, for `task.score` checks that do not need a run."""
    return Episode(task=task.goal)
