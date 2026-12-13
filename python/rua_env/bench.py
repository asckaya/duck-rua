"""Episode latency, for whoever changes the fake, the tools or the bridge next."""

import asyncio
import statistics
import time

from rua_env import DuckEnv, EnvPool


async def one() -> None:
    env = DuckEnv(speed=5.0)
    started = time.perf_counter()
    await env.reset()
    boot = (time.perf_counter() - started) * 1_000
    calls, resets = [], []
    for _ in range(5):
        await env.step(forward=0.2)
        for _ in range(20):
            at = time.perf_counter()
            await env.observe()
            calls.append((time.perf_counter() - at) * 1_000_000)
        at = time.perf_counter()
        await env.reset()
        resets.append((time.perf_counter() - at) * 1_000)
    await env.close()
    print(
        f"boot {boot:5.1f} ms | reset {statistics.median(resets):5.2f} ms | observe {statistics.median(calls):5.1f} us"
    )


async def pool(n: int = 8) -> None:
    started = time.perf_counter()
    async with EnvPool(n) as envs:
        boot = (time.perf_counter() - started) * 1_000
        at = time.perf_counter()
        await envs.step(forward=0.2)
        step = (time.perf_counter() - at) * 1_000
    print(f"pool {n}: boot {boot:.0f} ms | step 0.2 m {step:.0f} ms")


async def main() -> None:
    await one()
    await pool()


if __name__ == "__main__":
    asyncio.run(main())
