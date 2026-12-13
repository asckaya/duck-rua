"""The typed shapes a rollout passes around."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from pydantic import BaseModel, ConfigDict, Field


class Image(BaseModel):
    model_config = ConfigDict(frozen=True)

    mime: str = "image/png"
    data: bytes


class ToolResult(BaseModel):
    model_config = ConfigDict(frozen=True)

    text: str
    failed: bool = False
    code: str = "ok"
    images: list[Image] = Field(default_factory=list)
    job: int | None = None

    @property
    def reached(self) -> bool:
        return not self.failed and "reached" in self.text

    @property
    def image_count(self) -> int:
        return len(self.images)


class Step(BaseModel):
    tool: str
    arguments: dict[str, Any] = Field(default_factory=dict)
    text: str = ""
    failed: bool = False
    code: str = "ok"
    job: int | None = None
    ms: float = 0.0
    observation: dict[str, Any] | None = None


class Episode(BaseModel):
    task: str = ""
    steps: list[Step] = Field(default_factory=list)
    observation: dict[str, Any] | None = None
    text: str = ""
    reason: str = "max_steps"

    def calls(self, tool: str) -> list[Step]:
        return [step for step in self.steps if step.tool == tool]

    @property
    def failed_steps(self) -> int:
        return sum(step.failed for step in self.steps)


class StepResult(BaseModel):
    observation: dict[str, Any]
    result: ToolResult
    reward: float = 0.0
    done: bool = False
    truncated: bool = False
    info: dict[str, Any] = Field(default_factory=dict)


Check = Callable[[Episode, dict[str, Any]], bool]
Reward = Callable[[Episode], float]


def _gate_ok(episode: Episode) -> bool:
    return bool(((episode.observation or {}).get("gate") or {}).get("ok"))


class Task(BaseModel):
    model_config = ConfigDict(arbitrary_types_allowed=True)

    goal: str = ""
    max_steps: int = Field(default=8, ge=1)
    success: Callable[[Episode], bool] = Field(default=_gate_ok)
    reward: Reward | None = None
    shaping: Callable[[Step, Episode], float] | None = None

    def score(self, episode: Episode) -> float:
        if self.reward is not None:
            return float(self.reward(episode))
        return 1.0 if self.success(episode) else 0.0
