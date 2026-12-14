"""Wire format shared with agentd_mcp::tools::Output."""

from __future__ import annotations

from typing import Protocol

import msgspec


class Transport(Protocol):
    async def call(self, tool: str, args: str) -> str: ...
    def tools_json(self) -> str: ...
    def close(self) -> None: ...


class Picture(msgspec.Struct):
    mime: str
    data_base64: bytes


class Output(msgspec.Struct):
    text: str
    failed: bool
    code: str
    images: list[Picture]
    job: int | None = None


decode_output = msgspec.json.Decoder(Output).decode
