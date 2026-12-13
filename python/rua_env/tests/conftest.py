import pytest


@pytest.fixture
def anyio_backend() -> str:
    # One backend on purpose: the fake is a tokio runtime, not a trio portal, and a second backend
    # would test anyio rather than the environment.
    return "asyncio"
