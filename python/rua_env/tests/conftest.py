import pytest


@pytest.fixture
def anyio_backend() -> str:
    # One backend on purpose: the daemons are processes, not trio portals, and a second backend
    # would test anyio rather than the environment.
    return "asyncio"
