"""An episode: a fresh fake duck and its tools, in this process, with a task to judge."""

from __future__ import annotations

import random
import time
from typing import Any

import msgspec

from .duck import Duck
from .models import Episode, Step, StepResult, Task, ToolResult

Pose = tuple[float, float, float]


class DuckEnv:
    FREE = frozenset({"observe", "where", "wait", "cancel", "stop"})
    # A finished episode is still read back from the backend, but never for longer than this: a
    # wedged backend must not turn a failed slot into a hung collector.
    WIND_DOWN_S = 5.0

    def __init__(
        self,
        *,
        speed: float = 5.0,
        task: Task | None = None,
        sitting: bool = False,
        fallen: bool = False,
        seed: int | None = None,
        start: Pose = (0.0, 0.0, 0.0),
        spread: Pose = (0.0, 0.0, 0.0),
        timeout_s: float | None = None,
        tools: str = "all",
        brief: bool = False,
    ) -> None:
        self.speed = speed
        self.task = task or Task()
        self.sitting = sitting
        self.fallen = fallen
        self.seed = seed
        self.start = start
        self.spread = spread
        self.timeout_s = timeout_s
        self.tool_spec = tools
        self.brief = brief
        self._rng = random.Random(seed)
        self._duck: Duck | None = None
        self._steps: list[Step] = []
        self._observation: dict[str, Any] | None = None
        self._pose: Pose = start
        self._used = 0
        self._shaping = 0.0
        self._deadline: float | None = None
        self._done = False
        self._truncated = False
        self._reason = ""

    @property
    def done(self) -> bool:
        return self._done

    @property
    def truncated(self) -> bool:
        return self._truncated

    @property
    def observation(self) -> dict[str, Any] | None:
        return self._observation

    async def reset(self) -> dict[str, Any]:
        await self.close()
        self._steps.clear()
        self._observation = None
        self._used = 0
        self._shaping = 0.0
        self._done = False
        self._truncated = False
        self._reason = ""
        # The last episode's deadline is in the past; the first look must not be charged to it.
        self._deadline = None
        self._duck, self._pose = await self._boot()
        try:
            observation = await self.observe_json()
        except BaseException:
            await self.close()
            raise
        self._deadline = None if self.timeout_s is None else time.monotonic() + self.timeout_s
        return observation

    async def step_tool(self, tool: str, *, auto_wait: bool = True, **arguments: Any) -> StepResult:
        before = self._shaping
        result = await self._execute(tool, arguments, auto_wait=auto_wait)
        observation = await self._observe_or_last()
        done, truncated, reason = self._decide(observation)
        return StepResult(
            observation=observation,
            result=result,
            reward=self._shaping - before,
            done=done,
            truncated=truncated,
            info={"steps": self._used, "reason": reason, "code": result.code},
        )

    async def call(
        self,
        tool: str,
        *,
        timeout: float | None = None,  # noqa: ASYNC109
        **arguments: Any,
    ) -> ToolResult:
        return await self._execute(tool, arguments, timeout=timeout)

    async def _execute(
        self,
        tool: str,
        arguments: dict[str, Any],
        *,
        timeout: float | None = None,  # noqa: ASYNC109
        auto_wait: bool = False,
    ) -> ToolResult:
        duck = self._duck
        if duck is None:
            raise RuntimeError("call reset() before using the environment")
        if tool not in self.FREE and self._used >= self.task.max_steps:
            return ToolResult(
                text=f"episode budget exhausted ({self.task.max_steps} steps)", failed=True, code="budget"
            )
        if tool not in self.FREE and self._done:
            return ToolResult(text=f"episode is over ({self._reason})", failed=True, code="done")
        # An episode that is over still answers reads: winding it down must not re-arm the clock.
        remaining = None if self._done else self._remaining()
        if remaining is not None and remaining <= 0:
            self._end("timeout", truncated=True)
            return ToolResult(text="episode timed out", failed=True, code="timeout")
        if remaining is not None:
            timeout = remaining if timeout is None else min(timeout, remaining)
        started = time.perf_counter()
        result = await self._invoke(duck, tool, arguments, timeout)
        job = result.job
        if auto_wait and job is not None:
            remaining = self._remaining()
            if remaining is not None and remaining <= 0:
                self._end("timeout", truncated=True)
                result = ToolResult(text="episode timed out", failed=True, code="timeout")
            else:
                result = await self._invoke(duck, "wait", {"job": job, "timeout_s": 30.0}, remaining)
        step = Step(
            tool=tool,
            arguments=arguments,
            text=result.text,
            failed=result.failed,
            code=result.code,
            job=job,
            ms=(time.perf_counter() - started) * 1000,
            observation=self._observation,
        )
        self._steps.append(step)
        if tool not in self.FREE:
            self._used += 1
        if self.task.shaping is not None:
            self._shaping += float(self.task.shaping(step, self.episode()))
        return result

    async def _invoke(
        self,
        duck: Duck,
        tool: str,
        arguments: dict[str, Any],
        timeout: float | None,  # noqa: ASYNC109
    ) -> ToolResult:
        try:
            result = await duck.call(tool, timeout=timeout, **arguments)
        except TimeoutError:
            result = ToolResult(text=f"{tool} timed out after {timeout} s", failed=True, code="timeout")
            if (left := self._remaining()) is not None and left <= 0:
                self._end("timeout", truncated=True)
        return result

    async def observe(self) -> ToolResult:
        return await self.call("observe")

    async def observe_json(self, *, timeout: float | None = None) -> dict[str, Any]:  # noqa: ASYNC109
        result = await self.call("observe", json=True, timeout=timeout)
        if result.failed:
            raise RuntimeError(result.text)
        observation = msgspec.json.decode(result.text)
        self._observation = observation
        return observation

    async def step(
        self,
        forward: float = 0.0,
        left: float = 0.0,
        turn: float = 0.0,
        *,
        wait: bool = True,
    ) -> ToolResult:
        receipt = await self.call("step", forward=forward, left=left, turn=turn)
        if not wait or receipt.job is None:
            return receipt
        return await self.wait(receipt.job)

    async def wait(self, job: int, timeout_s: float = 10.0) -> ToolResult:
        return await self.call("wait", job=job, timeout_s=timeout_s)

    async def cancel(self, job: int) -> ToolResult:
        return await self.call("cancel", job=job)

    async def tools(self) -> list[dict[str, Any]]:
        if self._duck is None:
            raise RuntimeError("call reset() before reading the tools")
        return await self._duck.tools()

    def episode(self) -> Episode:
        return self._episode(self._observation)

    def _episode(self, observation: dict[str, Any] | None) -> Episode:
        return Episode(
            task=self.task.goal,
            steps=list(self._steps),
            observation=observation,
            reason=self._reason or ("max_steps" if self._used >= self.task.max_steps else "running"),
        )

    async def finished(self) -> Episode:
        observation = await self._observe_or_last()
        episode = self._episode(observation)
        episode.text = msgspec.json.encode(observation).decode()
        if episode.reason == "running":
            episode.reason = "max_steps" if self._used >= self.task.max_steps else "answered"
        return episode

    async def reward(self) -> float:
        return self.task.score(await self.finished()) + self._shaping

    async def close(self) -> None:
        if self._duck is not None:
            await self._duck.close()
            self._duck = None

    async def _observe_or_last(self) -> dict[str, Any]:
        """The freshest observation the backend will give, the last good one if it will not.

        Winding an episode down must not raise, and must not hang: a collector that loses one
        slot to an unresponsive backend still wants the episode it already paid for.
        """
        try:
            return await self.observe_json(timeout=self.WIND_DOWN_S if self._done else None)
        except (RuntimeError, msgspec.DecodeError):
            return self._observation or {}

    def _remaining(self) -> float | None:
        return None if self._deadline is None else self._deadline - time.monotonic()

    def _decide(self, observation: dict[str, Any]) -> tuple[bool, bool, str]:
        if self._done:
            return True, self._truncated, self._reason
        if (remaining := self._remaining()) is not None and remaining <= 0:
            self._end("timeout", truncated=True)
        elif self._used >= self.task.max_steps:
            self._end("max_steps", truncated=True)
        elif self.task.success(self._episode(observation)):
            self._end("success", truncated=False)
        return self._done, self._truncated, self._reason or "running"

    def _end(self, reason: str, *, truncated: bool) -> None:
        self._done = True
        self._truncated = truncated
        self._reason = reason

    async def _boot(self) -> tuple[Duck, Pose]:
        pose = (
            self.start[0] + self._rng.uniform(-self.spread[0], self.spread[0]),
            self.start[1] + self._rng.uniform(-self.spread[1], self.spread[1]),
            self.start[2] + self._rng.uniform(-self.spread[2], self.spread[2]),
        )
        duck = await Duck.native(
            tools=self.tool_spec,
            brief=self.brief,
            speed=self.speed,
            x=pose[0],
            y=pose[1],
            yaw=pose[2],
            sitting=self.sitting,
            fallen=self.fallen,
        )
        return duck, pose

    async def __aenter__(self) -> DuckEnv:
        await self.reset()
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()
