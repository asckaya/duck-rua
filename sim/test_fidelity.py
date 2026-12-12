"""What the fidelity wire does to a state frame, without any sockets in the way."""

import math
import unittest

from fidelity import Drift, Fidelity


def state(t, vx=0.0, vy=0.0, vyaw=0.0, z=0.116):
    return {
        "t": t,
        "move": {"applied": [vx, vy, vyaw], "requested": [vx, vy, vyaw], "limited_by": []},
        "odom": {"position": [99.0, 99.0, z], "yaw": 99.0},
    }


class DriftTest(unittest.TestCase):
    def test_a_duck_that_does_not_move_does_not_drift(self):
        drift = Drift(scale=0.94, yaw_bias=0.012, noise=0.0008, seed=3)
        drift.advance(0.0, 0.0, 0.0)
        for _ in range(200):
            x, y, yaw = drift.advance(0.0, 0.0, 0.0)
        self.assertAlmostEqual(x, 0.0)
        self.assertAlmostEqual(y, 0.0)
        self.assertAlmostEqual(yaw, 0.0)

    def test_a_metre_of_truth_becomes_less_on_the_wire(self):
        # Odometry upstream walks one metre along x; the wire should believe it walked less.
        drift = Drift(scale=0.94, yaw_bias=0.012, noise=0.0, seed=3)
        drift.advance(0.0, 0.0, 0.0)
        for step in range(1, 51):
            x, y, _ = drift.advance(step * 0.02, 0.0, 0.0)
        self.assertLess(x, 1.0)
        self.assertGreater(x, 0.9)

    def test_the_heading_creeps_with_distance_not_with_time(self):
        standing = Drift(scale=1.0, yaw_bias=0.05, noise=0.0, seed=3)
        standing.advance(0.0, 0.0, 0.0)
        for _ in range(100):
            standing.advance(0.0, 0.0, 0.0)
        walking = Drift(scale=1.0, yaw_bias=0.05, noise=0.0, seed=3)
        walking.advance(0.0, 0.0, 0.0)
        for step in range(1, 101):
            walking.advance(step * 0.02, 0.0, 0.0)
        self.assertAlmostEqual(standing.yaw, 0.0)
        self.assertGreater(walking.yaw + walking.heading, 0.0)


class FidelityTest(unittest.TestCase):
    def test_the_pose_is_ours_and_the_height_is_the_ducks(self):
        wire = Fidelity(scale=1.0, yaw_bias=0.0, noise=0.0, latency_ms=0.0, seed=3)
        first = state(0.0)
        first["odom"] = {"position": [0.0, 0.0, 0.116], "yaw": 0.0}
        wire.state(first)
        moving = state(0.02)
        moving["odom"] = {"position": [0.5, 0.0, 0.116], "yaw": 0.0}
        frame = wire.state(moving)
        pose = frame["odom"]
        self.assertAlmostEqual(pose["position"][0], 0.5, places=4)
        # The taller number in the frame is the trunk height, which a real duck does report.
        self.assertAlmostEqual(pose["position"][2], 0.116)

    def test_subnormal_dust_from_an_expired_deadman_is_zero(self):
        wire = Fidelity(scale=1.0, yaw_bias=0.0, noise=0.0, latency_ms=0.0, seed=3)
        wire.state(state(0.0))
        for tick in range(1, 50):
            frame = wire.state(state(tick * 0.02, vx=1e-323, vy=1e-323, vyaw=1e-323))
        self.assertTrue(math.isfinite(frame["odom"]["position"][0]))
        self.assertAlmostEqual(frame["odom"]["position"][0], 0.0)

    def test_every_nth_frame_is_lost(self):
        wire = Fidelity(latency_ms=0.0, drop_every=5, seed=3)
        kept = [wire.state(state(tick * 0.02)) for tick in range(1, 11)]
        self.assertEqual(sum(1 for frame in kept if frame is None), 2)

    def test_the_pack_sags_while_the_legs_work(self):
        wire = Fidelity(battery_v=7.4, sag_v=0.22, seed=3)
        resting = wire.health({"battery": {"volts": 7.4, "percent": 50.0}}, moving=False)
        walking = wire.health({"battery": {"volts": 7.4, "percent": 50.0}}, moving=True)
        self.assertAlmostEqual(resting["battery"]["volts"], 7.4)
        self.assertAlmostEqual(walking["battery"]["volts"], 7.18)
        self.assertLess(walking["battery"]["percent"], resting["battery"]["percent"])

    def test_latency_is_jittered_but_never_negative(self):
        wire = Fidelity(latency_ms=45.0, jitter=0.4, seed=3)
        samples = [wire.delay() for _ in range(200)]
        self.assertGreaterEqual(min(samples), 0.0)
        self.assertGreater(max(samples) - min(samples), 0.005)


if __name__ == "__main__":
    unittest.main()
