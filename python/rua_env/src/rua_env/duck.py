"""A duck behind a transport: spawn one over a pipe, or connect to one by URL."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import anyio

from .models import ToolResult
from .transport import HttpTransport, StdioTransport, Transport


class Duck:
    """One agent in front of one duck. One instance per episode.

    Jobs and guards are process state, so two rollouts sharing a client would share a job table
    and a pose. A separate process is the isolation, not a flag inside one.
    """

    def __init__(self, transport: Transport) -> None:
        self._transport = transport
        self.server: dict[str, Any] = {}
        self._closed = False

    @classmethod
    async def spawn(
        cls,
        agentd: Path,
        socket: Path,
        *,
        map_socket: Path | None = None,
        tof_socket: Path | None = None,
        log: str = "error",
    ) -> Duck:
        command = [str(agentd), "--socket", str(socket)]
        if map_socket is not None:
            command += ["--map", str(map_socket)]
        if tof_socket is not None:
            command += ["--tof", str(tof_socket)]
        command += ["--log", log, "serve", "--mcp"]
        duck = cls(await StdioTransport.start(command))
        await duck._start()
        return duck

    @classmethod
    async def connect(cls, url: str) -> Duck:
        """An `agentd serve --mcp --http` already running somewhere."""
        duck = cls(HttpTransport.open(url))
        await duck._start()
        return duck

    async def call(
        self,
        tool: str,
        *,
        timeout: float | None = None,  # noqa: ASYNC109 — applied with `fail_after`, not slept
        **arguments: Any,
    ) -> ToolResult:
        """One tool call.

        `timeout` is wall-clock seconds; a tool that answers later than that is a tool the episode
        has already outlived, and `TimeoutError` says so rather than letting a slot hang.
        """
        request = self._transport.request("tools/call", {"name": tool, "arguments": arguments})
        if timeout is not None:
            with anyio.fail_after(timeout):
                reply = await request
        else:
            reply = await request
        result = reply.get("result", {})
        content = result.get("content", [])
        text = "\n".join(part.get("text", "") for part in content if part.get("type") == "text")
        images = sum(1 for part in content if part.get("type") == "image")
        return ToolResult(
            text=text,
            failed=bool(result.get("isError")) or text.startswith("refused"),
            images=images,
            job=_job(text),
        )

    async def tools(self) -> list[dict[str, Any]]:
        """The tool surface as the daemon describes it — what a prompt is rendered from."""
        reply = await self._transport.request("tools/list", {})
        return reply.get("result", {}).get("tools", [])

    async def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        await self._transport.close()

    async def _start(self) -> None:
        reply = await self._transport.request(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "rua-env", "version": "0.1.0"},
            },
        )
        self.server = reply.get("result", {}).get("serverInfo", {})
        name = str(self.server.get("name", ""))
        if "agentd" not in name:
            raise RuntimeError(f"the thing behind this transport is not agentd: {name!r}")
        await self._transport.notify("notifications/initialized")

    async def __aenter__(self) -> Duck:
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()


def _job(text: str) -> int | None:
    """The job a receipt started, from the one line that names it."""
    for line in text.splitlines():
        if line.startswith("job "):
            try:
                return int(line.split()[1].rstrip(":"))
            except (IndexError, ValueError):
                return None
    return None
