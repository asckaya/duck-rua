"""The environment contract: one episode, a fresh world, eight of them at once."""

import time

import pytest

from rua_env import (
    CHECKS,
    DuckEnv,
    EnvPool,
    Task,
    load_task,
    register_check,
)

pytestmark = pytest.mark.anyio


async def test_one_episode_moves_and_resets(tmp_path):
    async with DuckEnv(tmp_path / "one") as env:
        before = await env.observe()
        assert "pose" in before.text

        moved = await env.step(forward=0.2)
        assert moved.reached, moved.text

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
        assert all(0.0 <= reward <= 1.0 for reward in rewards)


async def test_observe_json_is_the_same_facts(tmp_path):
    async with DuckEnv(tmp_path / "json") as env:
        observation = await env.observe_json()
        assert observation["pose"]["x"] == pytest.approx(0.0, abs=1e-6)
        assert "gate" in observation and "volts" in observation


async def test_tools_are_the_daemons_schemas(tmp_path):
    async with DuckEnv(tmp_path / "tools") as env:
        tools = await env.tools()
        names = {tool["name"] for tool in tools}
        assert len(names) == 22
        assert {"observe", "step", "goto", "wait", "cancel"} <= names
        assert all("inputSchema" in tool for tool in tools)


async def test_episode_budget_charges_actions_not_looks(tmp_path):
    task = Task(goal="one step", max_steps=1)
    async with DuckEnv(tmp_path / "budget", task=task) as env:
        assert (await env.step(forward=0.05)).reached
        refused = await env.step(forward=0.05)
        assert refused.failed and "budget" in refused.text
        # Looking is free: the budget is on motions, not on the policy's eyes.
        assert not (await env.observe()).failed


async def test_a_reward_is_a_function_of_the_episode(tmp_path):
    task = Task(
        goal="walk",
        success=lambda episode: episode.observation is not None,
        reward=lambda episode: 0.5 + 0.1 * len(episode.calls("step")),
    )
    async with DuckEnv(tmp_path / "reward", task=task) as env:
        await env.step(forward=0.05)
        assert await env.reward() == pytest.approx(0.6)


async def test_tasks_load_from_toml_and_checks_are_registrable(tmp_path):
    register_check("has_pose", lambda episode, _: "pose" in (episode.observation or {}))
    path = tmp_path / "task.toml"
    path.write_text(
        """
        goal = "walk to the corner"
        max_steps = 4

        [success]
        check = "has_pose"
        """,
    )
    task = load_task(path)
    assert task.max_steps == 4
    async with DuckEnv(tmp_path / "loaded", task=task) as env:
        assert await env.reward() == pytest.approx(1.0)


async def test_cancel_stops_a_running_job(tmp_path):
    async with DuckEnv(tmp_path / "cancel") as env:
        receipt = await env.step(forward=2.0, wait=False)
        assert receipt.job is not None
        cancelled = await env.cancel(receipt.job)
        assert not cancelled.failed


async def test_close_is_idempotent(tmp_path):
    env = DuckEnv(tmp_path / "close")
    await env.reset()
    await env.close()
    await env.close()


def test_builtin_checks_exist():
    assert {"gate_clear", "pose_within", "reached"} <= set(CHECKS)
