"""Built-in success checks and rewards, and the registries a training repo extends.

A task file is TOML, which is data; a check is a function, which is code. The registry is the
bridge: `[success] check = "pose_within"` names a function, and `register_check` is how a training
repo adds its own without forking this package.
"""

from __future__ import annotations

import math
from typing import Any

from .models import Check, Episode, Reward

CHECKS: dict[str, Check] = {}
REWARDS: dict[str, Reward] = {}


def register_check(name: str, check: Check) -> None:
    CHECKS[name] = check


def register_reward(name: str, reward: Reward) -> None:
    REWARDS[name] = reward


def _pose(episode: Episode) -> dict[str, float] | None:
    if episode.observation is None:
        return None
    pose = episode.observation.get("pose")
    return pose if isinstance(pose, dict) else None


def gate_clear(episode: Episode, _: dict[str, Any]) -> bool:
    if episode.observation is not None:
        return bool((episode.observation.get("gate") or {}).get("ok"))
    return "gate   clear" in episode.text


def text_contains(episode: Episode, args: dict[str, Any]) -> bool:
    return str(args.get("contains", "")) in episode.text


def pose_within(episode: Episode, args: dict[str, Any]) -> bool:
    """The final pose is within `radius` metres of `(x, y)`, in the observation's own frame."""
    pose = _pose(episode)
    if pose is None:
        return False
    radius = float(args.get("radius", 0.1))
    return math.dist((pose["x"], pose["y"]), (float(args["x"]), float(args["y"]))) <= radius


def reached(episode: Episode, _: dict[str, Any]) -> bool:
    return any(step.tool == "goto" and "reached" in step.text for step in episode.steps)


def used(episode: Episode, args: dict[str, Any]) -> bool:
    return any(step.tool == args.get("tool") for step in episode.steps)


def success(episode: Episode) -> float:
    return 1.0 if gate_clear(episode, {}) else 0.0


def success_minus_steps(episode: Episode) -> float:
    return (1.0 if gate_clear(episode, {}) else 0.0) - 0.01 * len(episode.steps)


register_check("gate_clear", gate_clear)
register_check("text_contains", text_contains)
register_check("pose_within", pose_within)
register_check("reached", reached)
register_check("used", used)

register_reward("success", success)
register_reward("success_minus_steps", success_minus_steps)
