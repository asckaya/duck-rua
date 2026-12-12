"""The small, typed shapes a rollout passes around."""

from __future__ import annotations

from collections.abc import Callable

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


class Task(BaseModel):
    """What an episode is for.

    `success` reads the final observation sentence — the same text a person reads. A task whose
    reward cannot be judged from what the tools printed is a task whose reward lives somewhere
    else, and this package deliberately has no somewhere else.
    """

    model_config = ConfigDict(arbitrary_types_allowed=True)

    goal: str
    max_steps: int = Field(default=8, ge=1)
    success: Callable[[str], bool] = Field(default=lambda text: "gate   clear" in text)
