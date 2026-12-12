#!/usr/bin/env python3
"""Every tool, against a live stack: the contract each one promises, not just the happy path.

The stack is `cargo xtask sim up` (or `cargo xtask sim e2e`, which brings a fresh map and runs
this). Checks that need hardware the simulator does not have — a camera that captures, a speaker,
a mixer — assert the *honest answer* instead: an image or the sentence that says why there is none.
When a machine does deliver frames, the same assertions tighten without changing.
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
parser.add_argument("--camera-url", default="http://127.0.0.1:8080/frame")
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
    """The tool's text, whether it carried pictures, and the structured result."""
    reply = send("tools/call", {"name": tool, "arguments": arguments})
    result = reply.get("result", {})
    text = "\n".join(
        part.get("text", "") for part in result.get("content", []) if part.get("type") == "text"
    )
    pictures = sum(1 for part in result.get("content", []) if part.get("type") == "image")
    refused = bool(result.get("isError")) or text.startswith("refused") or "\nrefused" in text
    return text, pictures, refused


def job_of(receipt):
    match = re.search(r"job (\d+)", receipt)
    return int(match.group(1)) if match else None


failures = []


def check(label, condition, detail=""):
    mark = "ok  " if condition else "FAIL"
    print(f"{mark} {label}")
    if not condition:
        if detail:
            print(f"     {detail.strip()[:600]}")
        failures.append(label)


def observe():
    return call("observe")[0]


def camera_ready(timeout=45.0):
    """Wait for the head camera's snapshot route, and say whether it ever answered.

    mediad starts beside the body and the first frames take a moment to arrive; a `see` that runs
    before that is a race, not a missing camera. Once the route answers, every picture assertion
    below is strict.
    """
    import urllib.request

    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(args.camera_url, timeout=2) as reply:
                if reply.status == 200 and reply.headers.get("Content-Type") == "image/png":
                    return True
        except Exception:
            pass
        time.sleep(0.5)
    return False


send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "sim-e2e", "version": "1"}})
send("notifications/initialized", None, notify=True)

listed = send("tools/list", {})["result"]["tools"]
names = {tool["name"] for tool in listed}
check("22 tools listed", len(names) == 22, sorted(names))

# ── standing, and the map ───────────────────────────────────────────────────
text = observe()
check("standing at boot", "homed=yes" in text and "gate   clear" in text, text)
check("map line present", re.search(r"^map\s", text, re.M) is not None, text)
check("every observation field is named", "pose" in text and "pack" in text and "body" in text, text)

time.sleep(14)
text, _, refused = call("where", frame="map")
check("map frame answers at boot", not refused and text.startswith("frame map"), text)
check("odom frame still answers", call("where")[0].startswith("frame odom"), "")

# ── head, eyes ──────────────────────────────────────────────────────────────
text, _, refused = call("head", head_yaw=0.3)
check("head takes joint angles", not refused and "head_yaw +0.30" in text, text)

camera = camera_ready()
print(("ok  " if camera else "skip") + " head camera answers" + ("" if camera else " (no frames on this machine)"))

text, pictures, refused = call("see", x=0.6, y=0.0, z=0.05)
check("see aims before the shutter", "aimed at" in text, text)
if camera:
    check("see returns a picture", pictures > 0, text)
else:
    check("see names why there is no picture", "camera" in text or "no camera" in text, text)

text, _, refused = call("scan", steps=2, images=1)
text, pictures, refused = call("wait", job=job_of(text), timeout_s=60)
check("scan sweeps its headings", "swept 2 headings" in text, text)
check("scan says where it started", "at robot t" in text, text)
if camera:
    check("scan returns its pictures", pictures > 0, text)
else:
    check("scan names why there are no pictures", "no pictures" in text, text)

# ── motion ──────────────────────────────────────────────────────────────────
text, _, refused = call("step", forward=0.2)
text, _, refused = call("wait", job=job_of(text), timeout_s=30)
check("step reaches", not refused and "reached" in text, text)

time.sleep(6)
text, _, refused = call("where", frame="map")
check("map frame answers after a walk", not refused and text.startswith("frame map"), text)

text, _, refused = call("goto", x=0.3, y=0.0)
text, _, refused = call("wait", job=job_of(text), timeout_s=30)
check("goto closes the loop", not refused and "reached" in text, text)

text, _, refused = call("drive", vx=0.3, seconds=0.6)
text, _, refused = call("wait", job=job_of(text), timeout_s=30)
check("drive holds a twist", not refused and "reached" in text, text)

text, _, refused = call("drive", chunks=[[0.35, 0.0, 0.0, 1.0], [0.0, 0.0, 0.5, 0.4]])
text, _, refused = call("wait", job=job_of(text), timeout_s=30)
check("drive replays a chunked prefix", not refused and "reached" in text, text)

# ── places ──────────────────────────────────────────────────────────────────
text, _, refused = call("place", action="remember", name="corner")
check("place remembers in the map frame", not refused, text)
text, _, refused = call("place", action="list")
check("place lists it", "corner" in text, text)
text, _, refused = call("place", action="goto", name="corner")
text, _, refused = call("wait", job=job_of(text), timeout_s=30)
check("place goto runs", "reached" in text, text)
text, _, refused = call("place", action="forget", name="corner")
check("place forgets", not refused, text)

# ── one hand on the duck ────────────────────────────────────────────────────
text, _, refused = call("step", forward=2.0, timeout_s=30)
long_job = job_of(text)
time.sleep(1)
text, _, refused = call("cancel", job=long_job)
check("cancel stops a running action", not refused and "cancel" in text.lower(), text)
text, _, refused = call("stop")
check("stop does not consult the model", not refused, text)

# ── body: skills, seat, rest ────────────────────────────────────────────────
text, _, refused = call("act", skill="sit_toggle")
check("act runs a skill", not refused, text)
time.sleep(7)
text = observe()
check("sit_toggle seats it", "sitting=yes" in text, text)

text, _, refused = call("act", skill="nope")
check("an unknown skill lists the ones it has", refused and "roulade" in text, text)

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

call("settle", state="limp")
time.sleep(3)
text = observe()
check("limp powers down", "homed=no" in text or "limp=yes" in text, text)
call("settle", state="wake")
time.sleep(10)
text = observe()
check("wake after limp", "homed=yes" in text, text)

# ── games, voice, face, posture, mode, autonomy ─────────────────────────────
text, _, refused = call("play", game="soccer")
check("play soccer starts", not refused and "soccer on" in text, text)
call("stop")

text, _, refused = call("play", game="laser")
check("play laser starts", not refused and "laser" in text, text)
call("stop")

text, _, _ = call("play", game="theremin")
check("theremin answers with a reason either way", "theremin" in text, text)

text, _, _ = call("play", game="chorale")
check("chorale answers with a reason either way", "chorale" in text or "sing" in text, text)

text, _, _ = call("say", tag="greet")
check("say plays a named sound", "greet" in text, text)

text, _, _ = call("speak", text="你好")
check("speak speaks or names the missing speaker", "speaker" in text or "spoke" in text, text)

text, _, _ = call("volume", level=55)
check("volume sets", "55" in text, text)
text, _, _ = call("volume")
check("volume reads", "55" in text, text)

text, _, refused = call("face", mouth=0.3, color="cyan", brightness=0.4)
check("face lights a colour", not refused and "cyan" in text, text)
text, _, refused = call("face", light=False)
check("face turns the lamp off", not refused, text)

text, _, refused = call("posture", z=-0.02)
check("posture holds an offset", not refused and "hold" in text, text)
text, _, refused = call("posture", active=False)
check("posture returns to neutral", not refused, text)

text, _, refused = call("mode", mode="roller")
check("roller is refused without a roller policy", refused and "walk" in text, text)
text, _, refused = call("mode", mode="walk")
check("walk is still there", not refused and "walk" in text, text)

text, _, _ = call("autonomy", on=False)
check("autonomy hands the body back", "mine again" in text or "autod" in text, text)

# ── reboot ──────────────────────────────────────────────────────────────────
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
