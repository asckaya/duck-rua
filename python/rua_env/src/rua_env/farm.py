"""The fake duck as a process: start one, get a clean world, stop it."""

from __future__ import annotations

import shutil
import tempfile
from pathlib import Path

import anyio

# Room for `/0/duck.sock` under a Unix socket's 104-byte limit, with something to spare.
_SOCKET_ROOM = 80


def _workdir(directory: Path) -> Path:
    """A directory a Unix socket fits in.

    pytest's `tmp_path` is deep enough that `/…/worker-3/0/duck.sock` passes `SUN_LEN`, and the
    failure surfaces as "agentd-fake exited before it bound its sockets", which is true and
    useless. The fake gets a short path when the caller's is too long.
    """
    if len(str(directory)) <= _SOCKET_ROOM:
        directory.mkdir(parents=True, exist_ok=True)
        return directory
    return Path(tempfile.mkdtemp(prefix="rua-env-", dir="/tmp"))


class FakeFarm:
    """One `agentd-fake` process with a single instance.

    A process per episode is the honest reset: jobs, pose, map and seat all live behind the
    socket, so killing the process is the only reset that cannot leave a half-state behind. A
    fake duck costs about a hundred milliseconds to start, which is why this is affordable.
    """

    def __init__(self, process: anyio.abc.Process, directory: Path) -> None:
        self._process = process
        self.directory = directory
        self.duck_socket = directory / "0" / "duck.sock"
        self.map_socket = directory / "0" / "map.sock"

    @classmethod
    async def start(
        cls,
        binary: Path,
        directory: Path,
        *,
        speed: float = 5.0,
        sitting: bool = False,
        fallen: bool = False,
        patience: float = 10.0,
    ) -> FakeFarm:
        directory = _workdir(directory)
        shutil.rmtree(directory, ignore_errors=True)
        directory.mkdir(parents=True, exist_ok=True)
        command = [
            str(binary),
            "--dir",
            str(directory),
            "--instances",
            "1",
            "--speed",
            str(speed),
        ]
        if sitting:
            command.append("--sitting")
        if fallen:
            command.append("--fallen")
        process = await anyio.open_process(command, stdout=-1, stderr=-1)
        farm = cls(process, directory)
        with anyio.fail_after(patience):
            while True:
                if farm.duck_socket.exists() and farm.map_socket.exists():
                    return farm
                if process.returncode is not None:
                    raise RuntimeError(
                        "agentd-fake exited before it bound its sockets: "
                        f"{(await farm._stderr_tail()).strip()}"
                    )
                await anyio.sleep(0.01)

    async def stop(self) -> None:
        if self._process.returncode is None:
            self._process.terminate()
            with anyio.move_on_after(5):
                await self._process.wait()

    async def _stderr_tail(self) -> str:
        if self._process.stderr is None:
            return ""
        try:
            return (await self._process.stderr.receive()).decode(errors="replace")
        except (anyio.EndOfStream, anyio.BrokenResourceError):
            return ""

    async def __aenter__(self) -> FakeFarm:
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.stop()
