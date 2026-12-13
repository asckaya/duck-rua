"""A duck behind a transport: the fake and the tools in this process."""

from __future__ import annotations

import base64
from typing import Any

import anyio

from .models import Image, ToolResult
from .transport import NativeTransport, RpcError, Transport


class Duck:
    def __init__(self, transport: Transport) -> None:
        self._transport = transport
        self.server: dict[str, Any] = {}
        self._closed = False

    @classmethod
    async def native(
        cls,
        *,
        tools: str = "all",
        brief: bool = False,
        speed: float = 1.0,
        x: float = 0.0,
        y: float = 0.0,
        yaw: float = 0.0,
        sitting: bool = False,
        fallen: bool = False,
    ) -> Duck:
        duck = cls(
            NativeTransport(
                tools=tools,
                brief=brief,
                speed=speed,
                x=x,
                y=y,
                yaw=yaw,
                sitting=sitting,
                fallen=fallen,
            )
        )
        await duck._start()
        return duck

    async def call(
        self,
        tool: str,
        *,
        timeout: float | None = None,  # noqa: ASYNC109
        **arguments: Any,
    ) -> ToolResult:
        request = self._transport.request("tools/call", {"name": tool, "arguments": arguments})
        try:
            if timeout is not None:
                with anyio.fail_after(timeout):
                    reply = await request
            else:
                reply = await request
        except RpcError as error:
            return ToolResult(text=str(error), failed=True, code="invalid")
        result = reply.get("result") or {}
        content = result.get("content") or []
        text = "\n".join(part.get("text", "") for part in content if part.get("type") == "text")
        failed = bool(result.get("isError")) or text.startswith("refused")
        code = (result.get("structuredContent") or {}).get("code") or ("failed" if failed else "ok")
        images = [
            Image(mime=part.get("mimeType", "image/png"), data=base64.b64decode(part["data"]))
            for part in content
            if part.get("type") == "image" and part.get("data")
        ]
        return ToolResult(text=text, failed=failed, code=code, images=images, job=_job(text))

    async def tools(self) -> list[dict[str, Any]]:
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
    """The job id a receipt carries, or `None` when nothing is running."""
    if not text.startswith("job "):
        return None
    head = text.split(":", 1)[0]
    try:
        return int(head.split()[1])
    except (IndexError, ValueError):
        return None
