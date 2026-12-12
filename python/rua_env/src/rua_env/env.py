"""An episode: a fresh fake duck, an agent in front of it, and a task to judge."""

from __future__ import annotations

from pathlib import Path

from .duck import Duck
from .farm import FakeFarm
from .models import Task, ToolResult


def _repo_root() -> Path:
    """The workspace this package was checked out in: the nearest ancestor with Cargo.toml."""
    for parent in Path(__file__).resolve().parents:
        if (parent / "Cargo.toml").is_file() and (parent / "crates").is_dir():
            return parent
    raise FileNotFoundError("no workspace root above rua_env")


def _binary(name: str) -> Path:
    candidate = _repo_root() / "target" / "debug" / name
    if not candidate.is_file():
        raise FileNotFoundError(f"{candidate} is missing — `cargo build -p agentd -p agentd-fake`")
    return candidate


class DuckEnv:
    """One duck, one episode, one process pair (`agentd-fake` + `agentd serve --mcp`)."""

    def __init__(
        self,
        root: Path,
        *,
        speed: float = 5.0,
        task: Task | None = None,
        sitting: bool = False,
        fallen: bool = False,
    ) -> None:
        self.root = root
        self.speed = speed
        self.task = task or Task(goal="")
        self.sitting = sitting
        self.fallen = fallen
        self._farm: FakeFarm | None = None
        self._duck: Duck | None = None

    async def reset(self) -> ToolResult:
        await self.close()
        self._farm = await FakeFarm.start(
            _binary("agentd-fake"),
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

    async def call(self, tool: str, **arguments: object) -> ToolResult:
        if self._duck is None:
            raise RuntimeError("call reset() before using the environment")
        return await self._duck.call(tool, **arguments)

    async def observe(self) -> ToolResult:
        return await self.call("observe")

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

    async def reward(self) -> float:
        return 1.0 if self.task.success((await self.observe()).text) else 0.0

    async def close(self) -> None:
        if self._duck is not None:
            await self._duck.close()
            self._duck = None
        if self._farm is not None:
            await self._farm.stop()
            self._farm = None

    async def __aenter__(self) -> DuckEnv:
        await self.reset()
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()
