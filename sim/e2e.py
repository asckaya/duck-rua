#!/usr/bin/env python3
"""The stack, exercised end to end: rest, wake, seat, map, head, chunks, places, reboot.

Runs the MCP server against a live `cargo xtask sim up` and asserts on what a model would read.
Exits non-zero at the first failed check, so `cargo xtask sim e2e` is usable from CI.
"""

import argparse
import json
import re
import subprocess
import sys
import time

parser = argparse.ArgumentParser()
parser.add_argument("--agentd", required=True)
parser.add_argument("--socket", required=True)
parser.add_argument("--tof", required=True)
parser.add_argument("--map", required=True)
args = parser.parse_args()

server = subprocess.Popen(
    [args.agentd, "--socket", args.socket, "--tof", args.tof, "--map", args.map,
     "--log", "warn", "serve", "--mcp"],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=sys.stderr,
    text=True, bufsize=1,
)

next_id = 0


def send(method, params=None, notify=False):
    global next_id
    message = {"jsonrpc": "2.0", "method": method}
    if params is not None:
        message["params"] = params
    if notify:
        server.stdin.write(json.dumps(message) + "\n")
        server.stdin.flush()
        return None
    next_id += 1
    message["id"] = next_id
    server.stdin.write(json.dumps(message) + "\n")
    server.stdin.flush()
    while True:
        line = server.stdout.readline()
        if not line:
            raise SystemExit("the MCP server closed")
        try:
            reply = json.loads(line)
        except json.JSONDecodeError:
            continue
        if reply.get("id") == next_id:
            return reply


def call(tool, **arguments):
    reply = send("tools/call", {"name": tool, "arguments": arguments})
    result = reply.get("result", {})
    text = "\n".join(
        part.get("text", "") for part in result.get("content", []) if part.get("type") == "text"
    )
    failed = bool(result.get("isError")) or text.startswith("refused") or "\nrefused" in text
    return text, failed


failures = []


def check(label, condition, detail):
    mark = "ok  " if condition else "FAIL"
    print(f"{mark} {label}")
    if not condition:
        print(f"     {detail.strip()[:400]}")
        failures.append(label)


def observe():
    return call("observe")[0]


def job_of(receipt):
    """The job id in a launch receipt: "job 3: drive started"."""
    match = re.search(r"job (\d+)", receipt)
    return int(match.group(1)) if match else None


send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "sim-e2e", "version": "1"}})
send("notifications/initialized", None, notify=True)

listed = send("tools/list", {})["result"]["tools"]
names = {tool["name"] for tool in listed}
check("22 tools listed", len(names) == 22, sorted(names))

text = observe()
check("standing at boot", "homed=yes" in text and "gate   clear" in text, text)
check("map line present", re.search(r"^map\s", text, re.M) is not None, text)

# A stop is what the mapper collects: the first pose it can vouch for comes after standing still.
time.sleep(14)
text, failed = call("where", frame="map")
check("map frame answers at boot", not failed and text.startswith("frame map"), text)

text, failed = call("head", head_yaw=0.3)
check("head takes joint angles", not failed and "head_yaw +0.30" in text, text)

text, failed = call("see", x=0.6, y=0.0, z=0.05)
check("see aims before the shutter", "aimed at" in text, text)

started, failed = call("step", forward=0.2)
text, failed = call("wait", job=job_of(started), timeout_s=30)
check("step reaches", not failed and "reached" in text, text)

time.sleep(6)
text, failed = call("where", frame="map")
check("map frame answers after a walk", not failed and text.startswith("frame map"), text)

started, failed = call("drive", chunks=[[0.35, 0.0, 0.0, 1.0], [0.0, 0.0, 0.5, 0.4]])
text, failed = call("wait", job=job_of(started), timeout_s=30)
# One job for the whole prefix: reaching is the end of the sequence, not of its first segment.
check("twist chunks reach the end", not failed and "reached" in text, text)

text, failed = call("place", action="remember", name="corner")
check("place remembers in the map frame", not failed, text)
text, failed = call("place", action="list")
check("place lists it", "corner" in text, text)
started, failed = call("place", action="goto", name="corner")
text, failed = call("wait", job=job_of(started), timeout_s=30)
check("place goto runs", "reached" in text, text)
call("place", action="forget", name="corner")

call("settle", state="rest")
time.sleep(16)
text = observe()
check("rest sits it down", "homed=no" in text, text)
check("rest blocks the gate", "not_homed" in text, text)

call("settle", state="wake")
time.sleep(10)
text = observe()
check("wake stands it up", "homed=yes" in text and "enabled=yes" in text, text)
check("wake clears the gate", "gate   clear" in text, text)

call("act", skill="sit_toggle")
time.sleep(7)
text = observe()
check("sit_toggle seats it", "sitting=yes" in text, text)

call("settle", state="wake")
time.sleep(9)
text = observe()
check("wake ends the seat", "sitting=no" in text and "homed=yes" in text, text)

text, failed = call("volume", level=40)
check("volume sets", not failed and "40%" in text, text)

text, failed = call("face", mouth=0.5, color="red")
check("face lights a colour", not failed and "red" in text, text)

call("settle", state="reboot")
time.sleep(3)
text = observe()
check("reboot leaves it unpowered", "homed=no" in text, text)
call("settle", state="wake")
time.sleep(10)
text = observe()
check("wake after reboot", "homed=yes" in text, text)

server.stdin.close()
server.terminate()

if failures:
    print(f"\n{len(failures)} failed: {', '.join(failures)}")
    sys.exit(1)
print("\nall checks passed")
