"""An episode as chat messages: the shape a trainer feeds a model."""

from __future__ import annotations

import json
from typing import Any

from .models import Episode, Task

SYSTEM = (
    "You control a small four-legged robot duck through tools. Read the observation before acting, "
    "prefer `goto` when there is a destination, and wait on the job id a motion returns. Motions "
    "are charged against a budget; observation, where, wait, cancel and stop are free."
)


def chat_tools(schemas: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [
        {
            "type": "function",
            "function": {
                "name": tool["name"],
                "description": tool.get("description", ""),
                "parameters": tool.get("inputSchema") or {"type": "object", "properties": {}},
            },
        }
        for tool in schemas
    ]


def _opening(goal: str) -> list[dict[str, Any]]:
    return [
        {"role": "system", "content": SYSTEM},
        {"role": "user", "content": goal or "Act."},
    ]


def initial_messages(task: Task) -> list[dict[str, Any]]:
    return _opening(task.goal)


def episode_messages(episode: Episode) -> list[dict[str, Any]]:
    messages = _opening(episode.task)
    for index, step in enumerate(episode.steps):
        call_id = f"call_{index}"
        messages.append(
            {
                "role": "assistant",
                "content": "",
                "tool_calls": [
                    {
                        "id": call_id,
                        "type": "function",
                        "function": {"name": step.tool, "arguments": json.dumps(step.arguments, ensure_ascii=False)},
                    }
                ],
            }
        )
        messages.append({"role": "tool", "tool_call_id": call_id, "content": step.text})
    if episode.observation is not None:
        messages.append(
            {"role": "user", "content": "observation: " + json.dumps(episode.observation, ensure_ascii=False)}
        )
    return messages
