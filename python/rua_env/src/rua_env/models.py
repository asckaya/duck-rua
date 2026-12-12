"""The small, typed shapes a rollout passes around."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from pydantic import BaseModel, ConfigDict, Field


class ToolResult(BaseModel):
    """What a tool returned: the sentence, whether it failed, and the job it started."""

    model_config = ConfigDict(frozen=True)

    text: str
    failed: bool = False
    images: int = 0
    job: int | None = None

    @property
    def reached(self) -> bool:
        return not self.failed and "reached" in self.text


class Step(BaseModel):
    """One tool call, as the episode saw it."""

    tool: str
    arguments: dict[str, Any] = Field(default_factory=dict)
    text: str = ""
    failed: bool = False
    job: int | None = None
    ms: float = 0.0


class Episode(BaseModel):
    """Everything a reward may look at, and nothing the robot has to explain twice.

    `observation` is the structured read (the same facts as `text`, with numbers), `steps` is the
    transcript, and `reason` says why the episode ended — a verifier that treats "cancelled" and
    "max_steps" the same way is a verifier that rewards giving up.
    """

    task: str = ""
    steps: list[Step] = Field(default_factory=list)
    observation: dict[str, Any] | None = None
    text: str = ""
    reason: str = "max_steps"

    def calls(self, tool: str) -> list[Step]:
        return [step for step in self.steps if step.tool == tool]

    @property
    def failed_steps(self) -> int:
        return sum(1 for step in self.steps if step.failed)


Check = Callable[[Episode, dict[str, Any]], bool]
Reward = Callable[[Episode], float]


class Task(BaseModel):
    """What an episode is for, and how to score it.

    Three extension points, all callables or registries, so a training repo can add a task
    without editing this package:

    - `success`: a predicate over the finished episode
    - `reward`: a scalar over the finished episode (defaults to `1.0 if success else 0.0`)
    - `shaping`: an optional per-step term, added as the episode runs
    """

    model_config = ConfigDict(arbitrary_types_allowed=True)

    goal: str = ""
    max_steps: int = Field(default=8, ge=1)
    success: Callable[[Episode], bool] = Field(
        default=lambda episode: bool(((episode.observation or {}).get("gate") or {}).get("ok"))
    )
    reward: Reward | None = None
    shaping: Callable[[Step, Episode], float] | None = None

    def score(self, episode: Episode) -> float:
        if self.reward is not None:
            return float(self.reward(episode))
        return 1.0 if self.success(episode) else 0.0
