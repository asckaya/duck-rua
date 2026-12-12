"""Two ways to speak MCP to a duck: a pipe, or a URL.

The pipe is the default: `agentd serve --mcp` on stdin/stdout, no port to allocate, and a process
boundary that dies with the episode. The URL exists because the same tools are served over
streamable HTTP, and a cluster may prefer one address to many pipes.
"""

from __future__ import annotations

import itertools
from typing import Any, Protocol

import anyio
import httpx
import msgspec
from anyio.streams.buffered import BufferedByteReceiveStream

_LINE = 1 << 20


class Transport(Protocol):
    async def request(
        self, method: str, params: dict[str, Any] | None = None
    ) -> dict[str, Any]: ...

    async def notify(self, method: str, params: dict[str, Any] | None = None) -> None: ...

    async def close(self) -> None: ...


class StdioTransport:
    """One subprocess, one pipe, one request at a time."""

    def __init__(self, process: anyio.abc.Process) -> None:
        self._process = process
        self._lines = BufferedByteReceiveStream(process.stdout)  # type: ignore[arg-type]
        self._lock = anyio.Lock()
        self._ids = itertools.count(1)

    @classmethod
    async def start(cls, command: list[str]) -> StdioTransport:
        process = await anyio.open_process(command, stdin=-1, stdout=-1, stderr=-1)
        return cls(process)

    async def request(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        async with self._lock:
            request_id = next(self._ids)
            await self._write(
                {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
            )
            while True:
                reply = msgspec.json.decode(await self._readline())
                if reply.get("id") == request_id:
                    if "error" in reply:
                        raise RuntimeError(reply["error"].get("message", "mcp error"))
                    return reply

    async def notify(self, method: str, params: dict[str, Any] | None = None) -> None:
        async with self._lock:
            await self._write({"jsonrpc": "2.0", "method": method, "params": params})

    async def close(self) -> None:
        if self._process.stdin is not None:
            await self._process.stdin.aclose()
        self._process.terminate()
        with anyio.move_on_after(5):
            await self._process.wait()

    async def _write(self, frame: dict[str, Any]) -> None:
        if self._process.stdin is None:
            raise RuntimeError("the duck's stdin is gone")
        await self._process.stdin.send(msgspec.json.encode(frame) + b"\n")

    async def _readline(self) -> bytes:
        try:
            line = await self._lines.receive_until(b"\n", _LINE)
        except (anyio.EndOfStream, anyio.BrokenResourceError) as error:
            raise RuntimeError("agentd closed the pipe") from error
        return line


class HttpTransport:
    """`agentd serve --mcp --http HOST:PORT`, addressed by URL."""

    def __init__(self, client: httpx.AsyncClient, url: str) -> None:
        self._client = client
        self._url = url
        self._session: str | None = None
        self._lock = anyio.Lock()
        self._ids = itertools.count(1)

    @classmethod
    def open(cls, url: str) -> HttpTransport:
        return cls(httpx.AsyncClient(timeout=httpx.Timeout(60.0)), url)

    async def request(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        async with self._lock:
            request_id = next(self._ids)
            reply = await self._post(
                {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
            )
            if "error" in reply:
                raise RuntimeError(reply["error"].get("message", "mcp error"))
            return reply

    async def notify(self, method: str, params: dict[str, Any] | None = None) -> None:
        async with self._lock:
            await self._post({"jsonrpc": "2.0", "method": method, "params": params})

    async def close(self) -> None:
        await self._client.aclose()

    async def _post(self, frame: dict[str, Any]) -> dict[str, Any]:
        headers = {"accept": "application/json, text/event-stream"}
        if self._session is not None:
            headers["mcp-session-id"] = self._session
        response = await self._client.post(self._url, json=frame, headers=headers)
        if (session := response.headers.get("mcp-session-id")) is not None:
            self._session = session
        if response.status_code >= 400:
            raise RuntimeError(f"{self._url} said {response.status_code}: {response.text[:200]}")
        if response.headers.get("content-type", "").startswith("text/event-stream"):
            return _last_event(response.text)
        return response.json()


def _last_event(body: str) -> dict[str, Any]:
    """The last `data:` frame of an SSE reply — what a JSON-RPC answer is inside one."""
    payloads = [line[5:].strip() for line in body.splitlines() if line.startswith("data:")]
    if not payloads:
        raise RuntimeError("the stream carried no data frame")
    return msgspec.json.decode(payloads[-1].encode())
