"""The environment contract: one episode, a fresh world, and eight of them at once."""

import time

import pytest

from rua_env import DuckEnv, EnvPool, Task

pytestmark = pytest.mark.anyio


async def test_one_episode_moves_and_resets(tmp_path):
    async with DuckEnv(tmp_path / "one") as env:
        before = await env.observe()
        assert "pose" in before.text

        moved = await env.step(forward=0.2)
        assert moved.reached, moved.text

        walked = await env.observe()
        assert walked.text != before.text

    async with DuckEnv(tmp_path / "one") as env:
        # A reset is a new world: the pose goes back to the origin, not to where the last
        # episode parked it.
        assert "x=+0.000" in (await env.observe()).text


async def test_speed_compresses_an_episode(tmp_path):
    async with DuckEnv(tmp_path / "fast", speed=5.0) as env:
        started = time.perf_counter()
        result = await env.step(forward=0.2)
        elapsed = time.perf_counter() - started
        assert result.reached, result.text
        # 0.2 m at 0.2 m/s is a second of simulated time; five times faster is a fifth.
        assert elapsed < 1.0, f"{elapsed:.2f}s"


async def test_a_pool_runs_episodes_concurrently(tmp_path):
    async with EnvPool(8, tmp_path / "pool") as pool:
        started = time.perf_counter()
        results = await pool.step(forward=0.2)
        elapsed = time.perf_counter() - started

        assert all(result.reached for result in results), [r.text for r in results]
        assert elapsed < 4.0, f"8 episodes took {elapsed:.2f}s"

        rewards = await pool.rewards()
        assert len(rewards) == 8
        assert set(rewards) <= {0.0, 1.0}


async def test_reward_comes_from_the_task(tmp_path):
    task = Task(goal="read the pose", success=lambda text: "pose" in text)
    async with DuckEnv(tmp_path / "graded", task=task) as env:
        assert "pose" in (await env.observe()).text
        assert await env.reward() == 1.0
