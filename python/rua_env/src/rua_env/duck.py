"""An asynchronous client for the in-process duck."""

from __future__ import annotations

from typing import Any

import anyio
import msgspec

from .models import Image, ToolResult
from .transport import Transport, decode_output


class Duck:
    def __init__(self, transport: Transport) -> None:
        self._transport = transport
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
        try:
            from rua_env.native import Native
        except ImportError as error:
            raise RuntimeError("the native backend needs the maturin build: run uv sync") from error
        return cls(Native(tools, brief, speed, x, y, yaw, sitting, fallen))

    async def call(
        self,
        tool: str,
        *,
        timeout: float | None = None,  # noqa: ASYNC109
        **arguments: Any,
    ) -> ToolResult:
        args = msgspec.json.encode(arguments).decode()
        try:
            with anyio.fail_after(timeout):
                raw = await self._transport.call(tool, args)
        except ValueError as error:
            return ToolResult(text=str(error), failed=True, code="invalid")
        output = decode_output(raw)
        return ToolResult(
            text=output.text,
            failed=output.failed,
            code=output.code,
            job=output.job,
            images=[Image(mime=image.mime, data=image.data_base64) for image in output.images],
        )

    async def tools(self) -> list[dict[str, Any]]:
        return msgspec.json.decode(self._transport.tools_json())["tools"]

    async def close(self) -> None:
        if not self._closed:
            self._transport.close()
            self._closed = True

    async def __aenter__(self) -> Duck:
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()
