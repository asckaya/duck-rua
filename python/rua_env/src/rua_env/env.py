"""An episode: a fresh fake duck, an agent in front of it, and a task to judge."""

from __future__ import annotations

import json
import shutil
import time
from pathlib import Path
from typing import Any

from .duck import Duck
from .farm import FakeFarm
from .models import Episode, Step, Task, ToolResult

_REPO = Path(__file__).resolve().parents[3]


def _repo_root() -> Path:
    """The workspace this package was checked out in: the nearest ancestor with Cargo.toml."""
    for parent in Path(__file__).resolve().parents:
        if (parent / "Cargo.toml").is_file() and (parent / "crates").is_dir():
            return parent
    raise FileNotFoundError("no workspace root above rua_env")


def _binary(name: str) -> Path:
    candidate = _repo_root() / "target" / "debug" / name
    if not candidate.is_file():
        raise FileNotFoundError(
            f"{candidate} is missing — `cargo build -p agentd -p agentd-puppet`"
        )
    return candidate


class DuckEnv:
    """One duck, one episode, one process pair (`puppet` + `agentd serve --mcp`).

    `max_steps` is a budget on tool calls that move the robot; `observe`, `wait` and `cancel` are
    free, because a policy that is charged for looking learns not to look.
    """

    FREE = frozenset({"observe", "where", "wait", "cancel", "stop"})

    def __init__(
        self,
        root: Path,
        *,
        speed: float = 5.0,
        task: Task | None = None,
        sitting: bool = False,
        fallen: bool = False,
        cleanup: bool = False,
    ) -> None:
        self.root = root
        self.speed = speed
        self.task = task or Task()
        self.sitting = sitting
        self.fallen = fallen
        self.cleanup = cleanup
        self._farm: FakeFarm | None = None
        self._duck: Duck | None = None
        self._steps: list[Step] = []
        self._used = 0
        self._shaping = 0.0
        self._closed = False

    async def reset(self) -> ToolResult:
        await self.close()
        self._closed = False
        self._steps.clear()
        self._used = 0
        self._shaping = 0.0
        self._farm = await FakeFarm.start(
            _binary("puppet"),
            self.root,
            speed=self.speed,
            sitting=self.sitting,
            fallen=self.fallen,
        )
        self._duck = await Duck.spawn(
            _binary("agentd"),
            self._farm.duck_socket,
            map_socket=self._farm.map_socket,
        )
        return await self.observe()

    async def call(
        self,
        tool: str,
        *,
        timeout: float | None = None,  # noqa: ASYNC109 — passed to `Duck.call`
        **arguments: Any,
    ) -> ToolResult:
        duck = self._duck
        if duck is None:
            raise RuntimeError("call reset() before using the environment")
        if tool not in self.FREE and self._used >= self.task.max_steps:
            return ToolResult(
                text=f"episode budget exhausted ({self.task.max_steps} steps)", failed=True
            )

        started = time.perf_counter()
        try:
            result = await duck.call(tool, timeout=timeout, **arguments)
        except TimeoutError:
            result = ToolResult(text=f"{tool} timed out after {timeout} s", failed=True)
        elapsed = (time.perf_counter() - started) * 1000
        step = Step(
            tool=tool,
            arguments=arguments,
            text=result.text,
            failed=result.failed,
            job=result.job,
            ms=elapsed,
        )
        self._steps.append(step)
        if tool not in self.FREE:
            self._used += 1
        if self.task.shaping is not None:
            self._shaping += float(self.task.shaping(step, self.episode()))
        return result

    async def observe(self) -> ToolResult:
        return await self.call("observe")

    async def observe_json(self) -> dict[str, Any]:
        """The same read, with numbers: what a verifier parses."""
        return json.loads((await self.call("observe", json=True)).text)

    async def step(
        self,
        forward: float = 0.0,
        left: float = 0.0,
        turn: float = 0.0,
        *,
        wait: bool = True,
    ) -> ToolResult:
        """Walk a twist. `wait=False` hands back the receipt, for a caller that watches the job."""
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
        """The transcript so far. `observation` is filled by `finished()`."""
        return Episode(
            task=self.task.goal,
            steps=list(self._steps),
            reason="max_steps" if self._used >= self.task.max_steps else "running",
        )

    async def finished(self) -> Episode:
        """The episode as a reward sees it: transcript, final observation, why it ended."""
        observation = await self.observe_json()
        episode = self.episode()
        episode.observation = observation
        episode.text = json.dumps(observation)
        if episode.reason == "running":
            episode.reason = "max_steps" if self._used >= self.task.max_steps else "answered"
        return episode

    async def reward(self) -> float:
        return self.task.score(await self.finished()) + self._shaping

    async def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        if self._duck is not None:
            await self._duck.close()
            self._duck = None
        if self._farm is not None:
            await self._farm.stop()
            self._farm = None
        if self.cleanup:
            shutil.rmtree(self.root, ignore_errors=True)

    async def __aenter__(self) -> DuckEnv:
        await self.reset()
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()
