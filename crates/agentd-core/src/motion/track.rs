use std::time::{Duration, Instant};

use duck_ipc_proto::{MoveParams, RobotState};

use super::{DIVERGE_STEP_M, DIVERGE_STEPS, Executed, Report, STALL_STEP_M, STALL_TICKS};
use crate::duck::Duck;
use crate::guard::Stop;

/// What the loop accumulates while it runs, and what it can report when it stops.
///
/// A struct rather than a closure: a `finish` closure capturing the accumulators borrows them
/// for the whole loop, which the compiler correctly refuses to let anybody then update.
pub(super) struct Track {
    /// When the call began. Never moves: it is what the report's `elapsed_ms` means.
    began: Instant,
    /// When the duck's own clock started. Moves when a rise is waited out, so that `--seconds 2`
    /// stays two seconds of walking instead of two seconds of waiting for permission.
    pub(super) started: Instant,
    samples: u32,
    pub(super) travelled: f64,
    previous: Option<(f64, f64)>,
    last_frame_t: Option<f64>,
    last_frame_at: Instant,
    /// Best distance seen so far, and how many ticks have failed to improve on it.
    best_err: Option<f64>,
    idle_ticks: u32,
    /// How many consecutive ticks the error has grown.
    worse_ticks: u32,
    /// How many non-zero twists the daemon accepted.
    pub(super) commanded: u32,
    /// The frame this loop last judged, so a slow wire is not counted as a still duck.
    seen_ns: Option<u64>,
}

impl Track {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        Self {
            began: now,
            started: now,
            samples: 0,
            travelled: 0.0,
            previous: None,
            last_frame_t: None,
            last_frame_at: now,
            best_err: None,
            idle_ticks: 0,
            worse_ticks: 0,
            commanded: 0,
            seen_ns: None,
        }
    }

    /// A distance-like yardstick for a drive with no target: minus the distance covered.
    ///
    /// `progress` only needs a number that shrinks while the duck is working. Negating the
    /// odometer keeps the same detector for both kinds of motion — and keeps it out of the range
    /// where adding two millimetres to a huge number changes nothing.
    pub(super) fn yardstick(&self) -> f64 {
        -self.travelled
    }

    /// Has the world moved since the last judgement? A tick that sees the same `t_ns` saw the same
    /// frame, and repeating an opinion about identical evidence is how a slow wire becomes a stall.
    pub(super) fn fresh(&mut self, t_ns: u64) -> bool {
        if self.seen_ns == Some(t_ns) {
            return false;
        }
        self.seen_ns = Some(t_ns);
        true
    }

    /// Watch the error for signs that the duck is not doing what it was told.
    ///
    /// `moving` says a non-zero forward twist was actually sent this tick. Only a forward command
    /// is watched at all: pivoting on the spot moves the trunk several centimetres (measured: a
    /// 4 s turn at 0.8 rad/s covers 0.49 m of path), which looks exactly like walking away from
    /// the target. Turning is judged by the timeout instead, and every turn starts a fresh
    /// baseline so the walk that follows is measured from where the turn left it.
    /// `fresh` is false when this tick saw the same state frame as the last one: no new evidence,
    /// so nothing to conclude. The command still went out; only the judgement waits.
    pub(super) fn progress(
        &mut self,
        err_m: Option<f64>,
        moving: bool,
        fresh: bool,
    ) -> Option<Stop> {
        if !fresh {
            return None;
        }
        let err = err_m?;
        if !moving {
            self.best_err = Some(err);
            self.idle_ticks = 0;
            self.worse_ticks = 0;
            return None;
        }
        let best = self.best_err.unwrap_or(f64::INFINITY);

        if err + STALL_STEP_M < best {
            self.best_err = Some(err);
            self.idle_ticks = 0;
            self.worse_ticks = 0;
            return None;
        }
        self.best_err = Some(best.min(err));

        if err > best + DIVERGE_STEP_M {
            self.worse_ticks += 1;
        } else {
            self.worse_ticks = 0;
        }
        if self.worse_ticks >= DIVERGE_STEPS {
            return Some(Stop::Diverging);
        }

        self.idle_ticks += 1;
        if self.idle_ticks >= STALL_TICKS {
            return Some(Stop::Stalled);
        }
        None
    }

    /// Move the deadline forward without moving the report's clock.
    pub(super) fn postpone(&mut self, by: Duration) {
        self.started += by;
    }

    /// Fold one frame in. Returns `false` when the link has gone quiet — the caller turns that
    /// into `NoTelemetry` rather than walking on a stale belief about where it is.
    pub(super) fn observe(&mut self, state: &RobotState, stale_after: Duration) -> bool {
        let now = Instant::now();
        if self.last_frame_t != Some(state.t) {
            self.last_frame_t = Some(state.t);
            self.last_frame_at = now;
            self.samples += 1;
        } else if now.duration_since(self.last_frame_at) > stale_after {
            return false;
        }

        let (x, y) = (state.odom.position[0], state.odom.position[1]);
        if let Some((px, py)) = self.previous {
            self.travelled += (x - px).hypot(y - py);
        }
        self.previous = Some((x, y));
        true
    }

    pub(super) fn finish(
        &self,
        stop: Stop,
        err_m: f64,
        err_yaw_rad: f64,
        stop_confirmed: bool,
    ) -> Report {
        let executed = if self.commanded == 0 {
            Executed::None
        } else if stop_confirmed {
            Executed::Some
        } else {
            Executed::Unknown
        };
        Report {
            stop,
            executed,
            err_m,
            err_yaw_rad,
            elapsed_ms: self.began.elapsed().as_millis() as u64,
            samples: self.samples,
            travelled_m: self.travelled,
            stop_confirmed,
        }
    }
}

/// Run to `target` in the odometry frame, at [`TICK`], until reached or refused.
///
/// The odometry frame is `robot.state.odom`: origin is wherever the duck was when `robotd` came
/// up, with no magnetometer behind it. That is *not* `mapd`'s frame, whose origin is where the
/// duck first stopped to start building a map. Mixing them silently sends the duck to the right
/// coordinates in the wrong world, so this function takes one frame and says so.
/// Stop, unless stopping would be taking the controller away from a person.
///
/// `robotd` has no arbitration: every intent slot is last-writer-wins, so a `robot.stop` from here
/// would *claim* the twist slot while somebody is driving with the pad. `autod` states the rule
/// plainly — while it yields it "sends nothing at all" (`docs/design/autonomous.md` §3) — and we
/// have exactly the same reason: a refusal must not be a command.
/// Stop the duck, and say whether the daemon acknowledged it.
///
/// The acknowledgement is the difference between "stopped" and "asked to stop": a report that
/// claims the former without it is how a caller ends up believing a duck is parked when it is
/// still coasting.
/// Whether this tick asked for travel, which is the only thing stall and divergence judge.
///
/// A pivot moves the trunk (measured: 0.49 m of path over a 4 s turn), so distance travelled is
/// not evidence of intent. A lateral step is travel even with no forward component.
pub(super) fn translating(cmd: &MoveParams) -> bool {
    cmd.vx != 0.0 || cmd.vy != 0.0
}

pub(super) fn halt(duck: &Duck) -> bool {
    duck.stop().is_ok()
}

pub(super) fn park(duck: &Duck, reason: Stop) -> bool {
    // A duck somebody else is driving is not a duck to park: `robot.stop` takes the slot, so
    // "stopping" a walk that belongs to a person — or to `autod` — is how we would steal it.
    if matches!(reason, Stop::Yielded | Stop::Taken) {
        // Give way silently — and forget that we ever had the wheels, so that dropping this
        // process does not send the very `robot.stop` we are declining to send.
        duck.forget();
        return false;
    }
    duck.stop().is_ok()
}

#[cfg(test)]
mod track_tests {
    use super::*;

    #[test]
    fn a_pivot_that_drifts_is_not_a_walk_away() {
        // Measured on the shipped gait: 4 s of turning at 0.8 rad/s covers 0.49 m of path, so a
        // pivot grows the distance to a target that is behind the duck. It is still a turn.
        let mut track = Track::new();
        for step in 0..10 {
            assert!(
                track
                    .progress(Some(1.0 + f64::from(step) * 0.05), false, true)
                    .is_none(),
                "a turn is not a divergence"
            );
        }
        // The walk that follows is measured from where the turn left it, not from before it.
        assert!(track.progress(Some(1.40), true, true).is_none());
        assert!(track.progress(Some(1.30), true, true).is_none());
    }

    #[test]
    fn walking_away_is_diverging_after_three_ticks() {
        let mut track = Track::new();
        assert!(track.progress(Some(0.50), true, true).is_none());
        assert!(track.progress(Some(0.60), true, true).is_none());
        assert!(track.progress(Some(0.60), true, true).is_none());
        assert_eq!(
            track.progress(Some(0.60), true, true),
            Some(Stop::Diverging)
        );
    }

    #[test]
    fn a_command_that_never_moves_the_error_is_stalled() {
        let mut track = Track::new();
        let mut verdict = None;
        // The first tick sets the baseline; the count starts on the second.
        for _ in 0..STALL_TICKS + 1 {
            verdict = track.progress(Some(0.50), true, true);
        }
        assert_eq!(verdict, Some(Stop::Stalled));
    }
}
