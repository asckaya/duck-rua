"""The MCP-shaped bridge to the fake duck in this process."""

from __future__ import annotations

import json
from typing import Any, Protocol


class RpcError(Exception):
    """The tools refused the call before it became a tool result."""


class Transport(Protocol):
    async def request(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]: ...

    async def notify(self, method: str, params: dict[str, Any] | None = None) -> None: ...

    async def close(self) -> None: ...


INSTANT = frozenset({"observe", "where", "cancel", "stop", "mode", "autonomy", "volume", "face", "say", "see", "place"})


class NativeTransport:
    """The fake and the tools in this process, without a pipe or a child."""

    def __init__(
        self,
        *,
        tools: str = "all",
        brief: bool = False,
        speed: float = 1.0,
        x: float = 0.0,
        y: float = 0.0,
        yaw: float = 0.0,
        sitting: bool = False,
        fallen: bool = False,
    ) -> None:
        try:
            from rua_env.native import Native
        except ImportError as error:
            raise RuntimeError("the native backend needs the maturin build: run uv sync") from error

        self._native = Native(tools, brief, speed, x, y, yaw, sitting, fallen)

    async def request(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        if method == "initialize":
            return {
                "result": {
                    "protocolVersion": "2025-06-18",
                    "serverInfo": {"name": "agentd-native", "version": "0.1.0"},
                }
            }
        if method == "ping":
            return {"result": {}}
        if method == "tools/list":
            return {"result": json.loads(self._native.tools_json())}
        if method != "tools/call":
            raise RpcError(f"unknown method {method}")
        call = params or {}
        name = str(call.get("name"))
        args = json.dumps(call.get("arguments") or {})
        try:
            if name in INSTANT:
                output = json.loads(self._native.call_now(name, args))
            else:
                output = json.loads(await self._native.call(name, args))
        except Exception as error:
            raise RpcError(str(error)) from error
        content: list[dict[str, Any]] = [{"type": "text", "text": output["text"]}]
        for image in output.get("images") or []:
            content.append({"type": "image", "mimeType": image["mime"], "data": image["data_base64"]})
        return {
            "result": {
                "content": content,
                "structuredContent": {"code": output["code"]},
                "isError": output["failed"],
            }
        }

    async def notify(self, method: str, params: dict[str, Any] | None = None) -> None:
        return None

    async def close(self) -> None:
        self._native.close()
