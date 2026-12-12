"""Concurrent episodes: the unit an RL rollout group occupies."""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from pathlib import Path

import anyio

from .env import DuckEnv
from .models import Task, ToolResult


async def _fan[T](envs: list[DuckEnv], action: Callable[[DuckEnv], Awaitable[T]]) -> list[T]:
    """Run `action` on every env at once, and return the answers in slot order."""
    answers: dict[int, T] = {}

    async with anyio.create_task_group() as group:

        async def one(index: int, env: DuckEnv) -> None:
            answers[index] = await action(env)

        for index, env in enumerate(envs):
            group.start_soon(one, index, env)
    return [answers[index] for index in range(len(envs))]


class EnvPool:
    """`n` independent duck environments, reset together, used together.

    Every slot owns its own processes, and the fan-out is a task group rather than threads: a
    slow `wait` in one slot parks that coroutine, not the other fifteen.
    """

    def __init__(
        self, n: int, root: Path, *, speed: float = 5.0, task: Task | None = None
    ) -> None:
        self.n = n
        self._envs = [DuckEnv(root / f"worker-{i}", speed=speed, task=task) for i in range(n)]

    async def reset(self) -> list[ToolResult]:
        return await _fan(self._envs, DuckEnv.reset)

    async def step(self, forward: float = 0.0) -> list[ToolResult]:
        return await _fan(self._envs, lambda env: env.step(forward=forward))

    async def rewards(self) -> list[float]:
        return await _fan(self._envs, DuckEnv.reward)

    async def close(self) -> None:
        await _fan(self._envs, DuckEnv.close)

    def __len__(self) -> int:
        return self.n

    def __iter__(self):
        return iter(self._envs)

    async def __aenter__(self) -> EnvPool:
        await self.reset()
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()
