#!/usr/bin/env python3
"""A model that is not a model.

The panel's talk box and `agentd think` speak OpenAI's chat-completions dialect, which means the
whole loop — "the model asks for a tool, the tool moves a duck, the answer comes back" — can be
exercised with nothing but this file. It exists so that a conversation can be tested without a
key, without a network and without spending anyone's tokens, and so that a failure in that loop
is *ours* rather than the provider's.

It is deliberately dumb: it reads the last user sentence for a few keywords and calls the matching
tool once. After it has seen a tool result it answers in words, which is also what a real model
does — a second tool call would only be a longer conversation, and `agentd think` already covers
that path.

    python3 scripts/fake-llm.py --port 8899
    # with [llm] base = "http://127.0.0.1:8899/v1" and model = "fake" in a settings file:
    ./target/debug/agentd --config /tmp/fake.toml think "往前走半米"
"""

from __future__ import annotations

import argparse
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

# Keyword → tool call. Order matters: the first match wins, so the specific verbs come first.
RULES: list[tuple[tuple[str, ...], str, dict]] = [
    (("停", "别动", "stop", "halt"), "stop", {}),
    (("看", "look", "see", "前面有"), "see", {}),
    (("站起", "起来", "stand"), "act", {"skill": "standup"}),
    (("坐下", "sit"), "act", {"skill": "sitstand"}),
    (("转一圈", "四周", "scan", "surroundings"), "scan", {"steps": 3, "step_deg": 60}),
    (("往前", "向前", "forward", "前进"), "drive", {"vx": 0.25, "vy": 0.0, "vyaw": 0.0, "seconds": 2.0}),
    (("走", "去", "到", "go", "walk"), "goto", {"x": 0.4, "y": 0.0, "timeout_s": 25}),
    (("哪", "位置", "where", "pose"), "where", {}),
]


# A reply long enough to be split into several clauses, for exercising the streaming mouth. It
# has to be spoken, not just returned, or the test says nothing about the speech path.
LONG = (
    "我从左边那扇门进去，先绕过中间的箱子，再沿着墙根往前走一段，"
    "到桌子旁边停一下看看有没有人。如果没有，我就退回来告诉你。"
)


def pick(text: str) -> tuple[str, dict]:
    lowered = text.lower()
    for words, name, args in RULES:
        if any(word in lowered for word in words):
            return name, args
    return "observe", {}


def completion(messages: list[dict]) -> dict:
    """One assistant turn: a tool call until a tool has answered, then a sentence."""
    last_user = ""
    for message in reversed(messages):
        if message.get("role") == "user":
            last_user = str(message.get("content") or "")
            break
    answered = any(message.get("role") == "tool" for message in messages)

    if not answered and ("朗读" in last_user or "long" in last_user.lower()):
        return {"role": "assistant", "content": LONG}

    if answered:
        result = next(
            (m for m in reversed(messages) if m.get("role") == "tool"),
            {"content": ""},
        )
        first = str(result.get("content") or "").strip().splitlines()
        said = f"做完了。{first[0]}" if first else "做完了。"
        return {"role": "assistant", "content": said}

    name, args = pick(last_user)
    return {
        "role": "assistant",
        "content": None,
        "tool_calls": [
            {
                "id": "call_fake_1",
                "type": "function",
                # A string, not an object: that is the shape half the providers send, and the
                # parser has to accept both or it only works on one of them.
                "function": {"name": name, "arguments": json.dumps(args)},
            }
        ],
    }


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt: str, *args) -> None:  # quieter than the default
        print(f"fake-llm {fmt % args}", flush=True)

    def do_POST(self) -> None:  # noqa: N802 (http.server's name)
        length = int(self.headers.get("content-length") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        messages = body.get("messages") or []

        if not body.get("tools"):
            # `ping()` sends a tiny request with no tools; answering it proves the base and model
            # without pretending to know anything about ducks.
            message = {"role": "assistant", "content": "ok"}
        else:
            message = completion(messages)

        payload = json.dumps(
            {
                "id": "chatcmpl-fake",
                "object": "chat.completion",
                "model": body.get("model", "fake"),
                "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0},
            }
        ).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8899)
    parser.add_argument("--host", default="127.0.0.1")
    args = parser.parse_args()
    server = ThreadingHTTPServer((args.host, args.port), Handler)
    print(f"fake-llm on http://{args.host}:{args.port}/v1 — no key, no network", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
