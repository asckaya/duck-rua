"""Many environments, one event loop."""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from typing import Any

from .env import DuckEnv, Pose
from .models import Episode, StepResult, Task, ToolResult


async def _fan[T](envs: list[DuckEnv], call: Callable[[DuckEnv], Awaitable[T]]) -> list[T]:
    return await asyncio.gather(*(call(env) for env in envs))


class EnvPool:
    def __init__(
        self,
        n: int,
        *,
        speed: float = 5.0,
        task: Task | None = None,
        tasks: list[Task] | None = None,
        seed: int | None = None,
        start: Pose = (0.0, 0.0, 0.0),
        spread: Pose = (0.0, 0.0, 0.0),
        timeout_s: float | None = None,
        tools: str = "all",
        brief: bool = False,
    ) -> None:
        self.n = n
        self._envs = [
            DuckEnv(
                speed=speed,
                task=(tasks[i % len(tasks)] if tasks else task),
                seed=None if seed is None else seed + i,
                start=start,
                spread=spread,
                timeout_s=timeout_s,
                tools=tools,
                brief=brief,
            )
            for i in range(n)
        ]

    async def reset(self) -> list[dict[str, Any]]:
        try:
            async with asyncio.TaskGroup() as group:
                tasks = [group.create_task(env.reset()) for env in self._envs]
            return [task.result() for task in tasks]
        except BaseException:
            await self.close()
            raise

    async def step(
        self,
        forward: float = 0.0,
        left: float = 0.0,
        turn: float = 0.0,
        *,
        wait: bool = True,
    ) -> list[ToolResult]:
        return await _fan(self._envs, lambda env: env.step(forward=forward, left=left, turn=turn, wait=wait))

    async def step_tool(self, tool: str, **arguments: Any) -> list[StepResult]:
        return await _fan(self._envs, lambda env: env.step_tool(tool, **arguments))

    async def call(self, tool: str, **arguments: Any) -> list[ToolResult]:
        return await _fan(self._envs, lambda env: env.call(tool, **arguments))

    async def episodes(self) -> list[Episode]:
        return await _fan(self._envs, DuckEnv.finished)

    async def rewards(self) -> list[float]:
        return await _fan(self._envs, DuckEnv.reward)

    async def close(self) -> None:
        await _fan(self._envs, DuckEnv.close)

    async def __aenter__(self) -> EnvPool:
        await self.reset()
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()
