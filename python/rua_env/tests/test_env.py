"""The environment contract: one episode, a fresh world, eight of them at once."""

import time

import anyio
import msgspec
import pytest

from rua_env import (
    CHECKS,
    Duck,
    DuckEnv,
    EnvPool,
    Episode,
    Step,
    Task,
    ToolResult,
    chat_tools,
    episode_messages,
    load_task,
    register_check,
)

pytestmark = pytest.mark.anyio


async def test_one_episode_moves_and_resets(tmp_path):
    async with DuckEnv() as env:
        before = await env.observe()
        assert "pose" in before.text

        moved = await env.step(forward=0.2)
        assert moved.reached, moved.text

    async with DuckEnv() as env:
        # A reset is a new world: the pose goes back to the origin, not to where the last
        # episode parked it.
        assert "x=+0.000" in (await env.observe()).text


async def test_speed_compresses_an_episode(tmp_path):
    async with DuckEnv(speed=5.0) as env:
        started = time.perf_counter()
        result = await env.step(forward=0.2)
        elapsed = time.perf_counter() - started
        assert result.reached, result.text
        # 0.2 m at 0.2 m/s is a second of simulated time; five times faster is a fifth.
        assert elapsed < 1.0, f"{elapsed:.2f}s"


async def test_a_pool_runs_episodes_concurrently(tmp_path):
    async with EnvPool(8) as pool:
        started = time.perf_counter()
        results = await pool.step(forward=0.2)
        elapsed = time.perf_counter() - started

        assert all(result.reached for result in results), [r.text for r in results]
        assert elapsed < 4.0, f"8 episodes took {elapsed:.2f}s"

        rewards = await pool.rewards()
        assert len(rewards) == 8
        assert all(0.0 <= reward <= 1.0 for reward in rewards)


async def test_one_slot_timing_out_does_not_fail_the_batch(tmp_path):
    async with EnvPool(4, speed=20, task=Task(goal="walk", success=lambda _: False)) as pool:
        # One slot's clock runs out; the other three are healthy.
        pool._envs[1]._deadline = time.monotonic() - 1.0

        steps = await pool.step_tool("observe")
        assert [step.info["reason"] for step in steps] == ["running", "timeout", "running", "running"]

        rewards = await pool.rewards()
        assert len(rewards) == 4
        assert all(isinstance(reward, float) for reward in rewards)

        await pool.reset()
        assert not any(env.done for env in pool._envs)


async def test_observe_json_is_the_same_facts(tmp_path):
    async with DuckEnv() as env:
        observation = await env.observe_json()
        assert observation["pose"]["x"] == pytest.approx(0.0, abs=1e-6)
        assert "gate" in observation and "volts" in observation


async def test_tools_are_the_daemons_schemas(tmp_path):
    async with DuckEnv() as env:
        tools = await env.tools()
        names = {tool["name"] for tool in tools}
        assert len(names) == len(tools) == 27
        assert {"skills", "policy_list", "policy_load", "skill_add", "skill_remove"} <= names
        assert {"observe", "step", "goto", "wait", "cancel"} <= names
        assert all("inputSchema" in tool for tool in tools)


async def test_episode_budget_charges_actions_not_looks(tmp_path):
    task = Task(goal="one step", max_steps=1)
    async with DuckEnv(task=task) as env:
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
    async with DuckEnv(task=task) as env:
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
    async with DuckEnv(task=task) as env:
        assert await env.reward() == pytest.approx(1.0)


async def test_cancel_stops_a_running_job(tmp_path):
    async with DuckEnv() as env:
        receipt = await env.step(forward=2.0, wait=False)
        assert receipt.job is not None
        cancelled = await env.cancel(receipt.job)
        assert not cancelled.failed


async def test_close_is_idempotent(tmp_path):
    env = DuckEnv()
    await env.reset()
    await env.close()
    await env.close()


def test_builtin_checks_exist():
    assert {"gate_clear", "pose_within", "reached"} <= set(CHECKS)


async def test_a_step_carries_the_next_observation_and_done(tmp_path):
    env = DuckEnv(task=Task(max_steps=1, success=lambda _: False))
    first = await env.reset()
    assert "pose" in first
    free = await env.step_tool("observe")
    assert not free.done and free.reward == 0.0
    moved = await env.step_tool("step", forward=0.05)
    assert moved.done and moved.truncated
    assert moved.info["reason"] == "max_steps"
    assert "pose" in moved.observation
    assert moved.result.code == "ok"
    await env.close()


async def test_shaping_is_the_step_reward(tmp_path):
    env = DuckEnv(task=Task(max_steps=4, shaping=lambda step, _: -0.1 if step.failed else 0.0))
    await env.reset()
    step = await env.step_tool("observe")
    assert step.reward == 0.0
    await env.close()


async def test_a_deadline_truncates_the_episode(tmp_path):
    env = DuckEnv(timeout_s=0.05)
    await env.reset()
    await anyio.sleep(0.08)
    step = await env.step_tool("observe")
    assert step.done and step.truncated and step.info["reason"] == "timeout"
    assert step.result.code == "timeout"
    await env.close()


async def test_a_timed_out_episode_still_winds_down(tmp_path):
    task = Task(goal="walk", max_steps=8, success=lambda _: False, reward=lambda _: 0.25)
    env = DuckEnv(task=task, timeout_s=0.25, speed=20)
    try:
        await env.reset()
        await anyio.sleep(0.3)
        step = await env.step_tool("observe")
        assert step.done and step.truncated and step.info["reason"] == "timeout"

        # The episode is over, but it is still collectable: reading it back is not a new timeout.
        episode = await env.finished()
        assert episode.reason == "timeout"
        assert "pose" in (episode.observation or {})
        assert episode.text.startswith("{")
        assert await env.reward() == pytest.approx(0.25)
    finally:
        await env.close()


async def test_a_reset_after_a_timeout_starts_a_fresh_clock(tmp_path):
    env = DuckEnv(timeout_s=0.25, speed=20)
    try:
        await env.reset()
        await anyio.sleep(0.3)
        assert (await env.step_tool("observe")).info["reason"] == "timeout"

        # The old deadline is in the past; the new episode must not inherit it.
        observation = await env.reset()
        assert "pose" in observation
        assert not env.done and not env.truncated
        assert (await env.observe()).code == "ok"
        assert not env.done
    finally:
        await env.close()


async def test_a_silent_backend_falls_back_to_the_last_observation(monkeypatch):
    class Mute:
        """Answers the first look, then goes quiet."""

        def __init__(self):
            self.answers = 1

        async def call(self, tool, *, timeout=None, **arguments):  # noqa: ASYNC109
            if not self.answers:
                raise TimeoutError(f"{tool} timed out after {timeout} s")
            self.answers -= 1
            return ToolResult(text='{"pose": {"x": 0.0}, "gate": {"ok": true}}')

        async def close(self):
            return None

    async def boot():
        return Mute(), (0.0, 0.0, 0.0)

    monkeypatch.setattr(DuckEnv, "WIND_DOWN_S", 0.02)
    env = DuckEnv(timeout_s=0.25)
    env._boot = boot
    try:
        await env.reset()
        await anyio.sleep(0.3)
        step = await env.step_tool("observe")
        assert step.info["reason"] == "timeout"
        assert step.observation == {"pose": {"x": 0.0}, "gate": {"ok": True}}

        # The backend will not answer again; the episode is whatever was last seen.
        episode = await env.finished()
        assert episode.reason == "timeout"
        assert episode.observation == {"pose": {"x": 0.0}, "gate": {"ok": True}}
    finally:
        await env.close()


async def test_tool_classes_are_selectable(tmp_path):
    async with DuckEnv(tools="always,locomotion") as env:
        names = {tool["name"] for tool in await env.tools()}
        assert {"observe", "step", "goto"} <= names
        assert "see" not in names and "speak" not in names


async def test_a_seeded_start_pose_is_reproducible(tmp_path):
    def env(path):
        return DuckEnv(seed=7, start=(0.5, 0.0, 0.0), spread=(0.2, 0.0, 0.0))

    first, second = env(tmp_path / "a"), env(tmp_path / "b")
    try:
        one = await first.reset()
        two = await second.reset()
        assert 0.3 <= one["pose"]["x"] <= 0.7
        assert one["pose"]["x"] == pytest.approx(two["pose"]["x"])
    finally:
        await first.close()
        await second.close()


async def test_an_image_survives_the_wrapper():
    class Picture:
        async def call(self, tool, args):
            return msgspec.json.encode(
                {
                    "text": "a picture",
                    "images": [{"mime": "image/png", "data_base64": b"png"}],
                    "code": "ok",
                    "failed": False,
                    "job": 73,
                }
            ).decode()

    result = await Duck(Picture()).call("see")
    assert result.code == "ok"
    assert result.text == "a picture"
    assert result.job == 73
    assert result.image_count == 1 and result.images[0].data == b"png"


def test_messages_are_a_chat_transcript():
    episode = Episode(
        task="walk",
        steps=[Step(tool="step", arguments={"forward": 0.1}, text="job 1")],
        observation={"pose": {"x": 0.0}},
    )
    messages = episode_messages(episode)
    assert messages[1] == {"role": "user", "content": "walk"}
    assert messages[2]["tool_calls"][0]["function"]["name"] == "step"
    assert messages[3]["role"] == "tool" and messages[3]["tool_call_id"] == "call_0"
    assert messages[-1]["content"].startswith("observation:")
    tools = chat_tools([{"name": "observe", "description": "look", "inputSchema": {"type": "object"}}])
    assert tools[0]["function"]["parameters"]["type"] == "object"


async def test_an_episode_runs_without_a_process(tmp_path):
    async with DuckEnv(speed=20, tools="always") as env:
        first = await env.observe()
        assert first.code == "ok" and "pose" in first.text
        await env.reset()
        assert (await env.observe()).code == "ok"


async def test_a_hidden_tool_is_refused(tmp_path):
    async with DuckEnv(tools="always", speed=20) as env:
        assert (await env.call("step", forward=0.1)).code == "invalid"
        await env.reset()
        assert (await env.observe()).code == "ok"


async def test_native_is_available_without_the_module_path(tmp_path):
    from rua_env import Native

    assert Native.__name__ == "Native"
    native = Native("always", False, 20.0, 0.0, 0.0, 0.0)
    try:
        assert '"observe"' in native.tools_json()
    finally:
        native.close()


async def test_the_fake_has_a_map():
    async with DuckEnv(speed=20) as env:
        assert (await env.call("place", action="remember", name="home")).code == "ok"
        assert (await env.call("place", action="goto", name="home")).code == "ok"


async def test_pool_releases_every_slot_if_one_reset_fails(monkeypatch):
    pool = EnvPool(3)

    async def fail():
        raise RuntimeError("boot failed")

    monkeypatch.setattr(pool._envs[1], "reset", fail)
    with pytest.raises(ExceptionGroup, match="TaskGroup"):
        await pool.reset()
    assert all(env._duck is None for env in pool._envs)


async def test_auto_wait_scores_the_completed_action_once():
    class Fake:
        async def call(self, tool, **arguments):
            if tool == "step":
                return ToolResult(text="accepted", job=12)
            if tool == "wait":
                return ToolResult(text="blocked", failed=True, code="refused")
            return ToolResult(text="{}")

    env = DuckEnv(task=Task(shaping=lambda step, _: -1 if step.failed else 0))
    env._duck = Fake()
    result = await env.step_tool("step", forward=0.1)
    assert result.reward == -1
    assert not env.episode().calls("wait")
    (action,) = env.episode().calls("step")
    assert action.job == 12 and action.code == "refused"
