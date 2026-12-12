#!/usr/bin/env python3
"""A wire that is as honest as the real one, which is to say: not very.

A duck in MuJoCo knows exactly where it is. A duck on a table estimates it from leg contacts, and
the estimate wanders: the gait slips a little, the heading creeps, a frame arrives late, the pack
sags when the legs work. A model that only ever sees the simulation's perfect pose learns to trust
numbers a real duck cannot give it.

This sits between `robotd` and whatever is driving it and rewrites the wire:

- `odom` is replaced by an integration of the applied twist with a distance scale, a heading creep
  per metre and a slow random walk, so it starts at the origin and drifts away from the truth.
- `robot.state` frames are delayed by a jittered latency, and one in N is dropped.
- `robot.health` reports a pack that sags while the duck is walking.

Everything else — methods, ids, errors, the whole protocol — is passed through untouched, so this
is a wire, not a mock. `cargo xtask sim` puts it in the path when `mode = "fidelity"`.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import random
import socket
import sys
import threading
import time


class Drift:
    """The pose a duck ends up believing, given the pose its legs measured.

    Not a replacement for odometry: `robotd` already integrates contacts against the simulated
    body, so its estimate is a real estimate, only a suspiciously good one. What this adds is the
    part the simulation cannot have — a gait that covers slightly more or less ground than it
    thinks, and a heading that creeps with distance walked.
    """

    def __init__(self, scale: float, yaw_bias: float, noise: float, seed: int) -> None:
        self.scale = scale
        self.yaw_bias = yaw_bias
        self.noise = noise
        self.random = random.Random(seed)
        self.slip = 0.0
        self.heading = 0.0
        self.x = 0.0
        self.y = 0.0
        self.yaw = 0.0
        self.last: tuple[float, float, float] | None = None

    def advance(self, x: float, y: float, yaw: float) -> tuple[float, float, float]:
        if self.last is None:
            # The wire starts its own odom frame: from here on, the client's origin is wherever the
            # duck was when this process started, which is what a fresh boot looks like to a model.
            self.last = (x, y, yaw)
            return self.x, self.y, self.yaw

        last_x, last_y, last_yaw = self.last
        self.last = (x, y, yaw)

        dx, dy = x - last_x, y - last_y
        dyaw = math.atan2(math.sin(yaw - last_yaw), math.cos(yaw - last_yaw))
        distance = math.hypot(dx, dy)

        # A leg that pushes harder than the others biases every metre the same way, so the slip
        # is a slow random walk rather than white noise around zero.
        self.slip += self.noise * self.random.uniform(-1.0, 1.0)
        self.slip *= 0.999
        scale = self.scale + self.slip

        cos, sin = math.cos(self.heading), math.sin(self.heading)
        self.x += (cos * dx - sin * dy) * scale
        self.y += (sin * dx + cos * dy) * scale
        self.yaw += dyaw * scale
        # Heading creeps with distance walked, not with time: a duck standing still keeps its
        # bearing, a duck crossing the room does not.
        self.heading += self.yaw_bias * distance * self.random.uniform(0.0, 1.0)
        self.yaw += self.yaw_bias * distance * self.random.uniform(-0.2, 0.2)
        self.yaw = math.atan2(math.sin(self.yaw), math.cos(self.yaw))
        return self.x, self.y, self.yaw


class Fidelity:
    """The transforms, kept free of sockets so they can be tested on their own."""

    def __init__(
        self,
        scale: float = 0.94,
        yaw_bias: float = 0.012,
        noise: float = 0.0008,
        latency_ms: float = 45.0,
        jitter: float = 0.4,
        drop_every: int = 0,
        battery_v: float = 7.4,
        sag_v: float = 0.22,
        seed: int = 7,
    ) -> None:
        self.drift = Drift(scale, yaw_bias, noise, seed)
        self.latency_ms = latency_ms
        self.jitter = jitter
        self.drop_every = drop_every
        self.battery_v = battery_v
        self.sag_v = sag_v
        self.random = random.Random(seed + 1)
        self.frames = 0
        self.last_t = None

    def delay(self) -> float:
        spread = self.jitter
        return self.latency_ms / 1000.0 * self.random.uniform(1.0 - spread, 1.0 + spread)

    def state(self, params: dict) -> dict | None:
        """Rewrite one `robot.state` payload. Returns None when this frame is lost."""
        self.frames += 1
        if self.drop_every and self.frames % self.drop_every == 0:
            return None

        upstream = params.get("odom") or {}
        position = upstream.get("position") or [0.0, 0.0, 0.0]
        x = float(position[0]) if abs(float(position[0])) > 1e-9 else 0.0
        y = float(position[1]) if abs(float(position[1])) > 1e-9 else 0.0
        yaw = float(upstream.get("yaw", 0.0))
        if abs(yaw) < 1e-9:
            yaw = 0.0
        self.last_t = float(params.get("t", 0.0))

        mine_x, mine_y, mine_yaw = self.drift.advance(x, y, yaw)
        params["odom"] = {
            "position": [mine_x, mine_y, float(position[2]) if len(position) > 2 else 0.0],
            "yaw": mine_yaw,
        }

        # A late frame is still a frame; the daemon's own counter is what it says it is.
        return params

    def health(self, result: dict, moving: bool) -> dict:
        battery = result.get("battery")
        if not isinstance(battery, dict):
            return result
        volts = self.battery_v - (self.sag_v if moving else 0.0)
        battery["volts"] = round(volts, 2)
        # The pack is treated as a straight line from 6.4 V empty to 8.4 V full, which is what the
        # panel draws anyway; the point is that it moves, not that it is exact.
        battery["percent"] = round(max(0.0, min(100.0, (volts - 6.4) / 2.0 * 100.0)), 1)
        return result


def pump_upstream(upstream: socket.socket, downstream: socket.socket, fidelity: Fidelity,
                  moving: threading.Event) -> None:
    """Daemon → client: the direction where the lying happens."""
    buffer = b""
    while True:
        chunk = upstream.recv(65536)
        if not chunk:
            break
        buffer += chunk
        while b"\n" in buffer:
            line, buffer = buffer.split(b"\n", 1)
            if not line.strip():
                continue
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                downstream.sendall(line + b"\n")
                continue

            method = message.get("method")
            if method == "robot.state" and isinstance(message.get("params"), dict):
                rewritten = fidelity.state(message["params"])
                if rewritten is None:
                    continue
                message["params"] = rewritten
            elif "result" in message and isinstance(message["result"], dict):
                if "battery" in message["result"]:
                    message["result"] = fidelity.health(message["result"], moving.is_set())

            delay = fidelity.delay() if method == "robot.state" else fidelity.latency_ms / 1000.0
            if delay > 0:
                time.sleep(delay)
            downstream.sendall(json.dumps(message).encode() + b"\n")
    try:
        downstream.shutdown(socket.SHUT_WR)
    except OSError:
        pass


def pump_downstream(upstream: socket.socket, downstream: socket.socket,
                    moving: threading.Event) -> None:
    """Client → daemon: untouched, except that we watch for commands to know if it is walking."""
    buffer = b""
    while True:
        chunk = downstream.recv(65536)
        if not chunk:
            break
        buffer += chunk
        while b"\n" in buffer:
            line, buffer = buffer.split(b"\n", 1)
            if not line.strip():
                continue
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                upstream.sendall(line + b"\n")
                continue
            if message.get("method") == "robot.move":
                twist = (message.get("params") or {})
                walking = any(abs(float(twist.get(axis) or 0.0)) > 0.02 for axis in ("vx", "vy", "vyaw"))
                if walking:
                    moving.set()
                else:
                    moving.clear()
            elif message.get("method") == "robot.stop":
                moving.clear()
            upstream.sendall(line + b"\n")
    try:
        upstream.shutdown(socket.SHUT_WR)
    except OSError:
        pass


def serve(upstream_path: str, listen_path: str, fidelity: Fidelity) -> None:
    if os.path.exists(listen_path):
        os.unlink(listen_path)
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    listener.bind(listen_path)
    listener.listen(8)
    print(f"fidelity: {listen_path} -> {upstream_path}", file=sys.stderr, flush=True)
    while True:
        downstream, _ = listener.accept()
        upstream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            upstream.connect(upstream_path)
        except OSError as error:
            print(f"fidelity: cannot reach {upstream_path}: {error}", file=sys.stderr, flush=True)
            downstream.close()
            continue
        # One client, one upstream connection: `hello` names a source per connection, and
        # `robot.state` carries `move.source`, which is how ownership is decided.
        moving = threading.Event()
        threading.Thread(target=pump_upstream, args=(upstream, downstream, fidelity, moving),
                         daemon=True).start()
        threading.Thread(target=pump_downstream, args=(upstream, downstream, moving),
                         daemon=True).start()


def main() -> int:
    parser = argparse.ArgumentParser(description="put a drifting wire in front of robotd")
    parser.add_argument("--from", dest="upstream", required=True, help="robotd's socket")
    parser.add_argument("--to", dest="listen", required=True, help="the socket to listen on")
    parser.add_argument("--scale", type=float, default=0.94, help="distance the gait really covers")
    parser.add_argument("--yaw-bias", type=float, default=0.012, help="radians of creep per metre")
    parser.add_argument("--noise", type=float, default=0.0008, help="per-step slip")
    parser.add_argument("--latency-ms", type=float, default=45.0)
    parser.add_argument("--jitter", type=float, default=0.4)
    parser.add_argument("--drop-every", type=int, default=0, help="drop one state frame in N")
    parser.add_argument("--battery-v", type=float, default=7.4)
    parser.add_argument("--sag-v", type=float, default=0.22)
    parser.add_argument("--seed", type=int, default=7)
    arguments = parser.parse_args()
    fidelity = Fidelity(
        scale=arguments.scale,
        yaw_bias=arguments.yaw_bias,
        noise=arguments.noise,
        latency_ms=arguments.latency_ms,
        jitter=arguments.jitter,
        drop_every=arguments.drop_every,
        battery_v=arguments.battery_v,
        sag_v=arguments.sag_v,
        seed=arguments.seed,
    )
    try:
        serve(arguments.upstream, arguments.listen, fidelity)
    except KeyboardInterrupt:
        return 0
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
