use super::{DIVERGE_STEP_M, DIVERGE_STEPS, Executed, Report, STALL_STEP_M, STALL_TICKS};
use crate::duck::Duck;
use crate::guard::Stop;
use duck_ipc_proto::{MoveParams, RobotState};
use std::time::{Duration, Instant};
pub(super) struct Track {
    began: Instant,
    pub(super) started: Instant,
    samples: u32,
    pub(super) travelled: f64,
    previous: Option<(f64, f64)>,
    last_frame_t: Option<f64>,
    last_frame_at: Instant,
    best_err: Option<f64>,
    idle_ticks: u32,
    worse_ticks: u32,
    pub(super) commanded: u32,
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
    pub(super) fn yardstick(&self) -> f64 {
        -self.travelled
    }
    pub(super) fn fresh(&mut self, t_ns: u64) -> bool {
        if self.seen_ns == Some(t_ns) {
            return false;
        }
        self.seen_ns = Some(t_ns);
        true
    }
    pub(super) fn progress(&mut self, err_m: Option<f64>, moving: bool, fresh: bool) -> Option<Stop> {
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
        self.worse_ticks = if err > best + DIVERGE_STEP_M { self.worse_ticks + 1 } else { 0 };
        if self.worse_ticks >= DIVERGE_STEPS {
            return Some(Stop::Diverging);
        }
        self.idle_ticks += 1;
        if self.idle_ticks >= STALL_TICKS {
            return Some(Stop::Stalled);
        }
        None
    }
    pub(super) fn postpone(&mut self, by: Duration) {
        self.started += by;
    }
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
    pub(super) fn finish(&self, stop: Stop, err_m: f64, err_yaw_rad: f64, stop_confirmed: bool) -> Report {
        let executed = if self.commanded == 0 {
            Executed::None
        } else if stop_confirmed {
            Executed::Some
        } else {
            Executed::Unknown
        };
        let report = Report {
            stop,
            executed,
            err_m,
            err_yaw_rad,
            elapsed_ms: self.began.elapsed().as_millis() as u64,
            samples: self.samples,
            travelled_m: self.travelled,
            stop_confirmed,
        };
        tracing::debug!(
            ?stop,
            ?executed,
            err_m,
            err_yaw_rad,
            elapsed_ms = report.elapsed_ms,
            travelled_m = report.travelled_m,
            "motion finished"
        );
        report
    }
}
pub(super) fn translating(cmd: &MoveParams) -> bool {
    cmd.vx != 0.0 || cmd.vy != 0.0
}
pub(super) fn halt(duck: &Duck) -> bool {
    duck.stop().is_ok()
}
pub(super) fn park(duck: &Duck, reason: Stop) -> bool {
    if matches!(reason, Stop::Yielded | Stop::Taken) {
        duck.forget();
        false
    } else {
        duck.stop().is_ok()
    }
}
#[cfg(test)]
mod track_tests {
    use super::*;
    #[test]
    fn a_pivot_that_drifts_is_not_a_walk_away() {
        let mut track = Track::new();
        for step in 0..10 {
            assert!(
                track.progress(Some(1.0 + f64::from(step) * 0.05), false, true).is_none(),
                "a turn is not a divergence"
            );
        }
        assert!(track.progress(Some(1.40), true, true).is_none());
        assert!(track.progress(Some(1.30), true, true).is_none());
    }
    #[test]
    fn walking_away_is_diverging_after_three_ticks() {
        let mut track = Track::new();
        assert!(track.progress(Some(0.50), true, true).is_none());
        assert!(track.progress(Some(0.60), true, true).is_none());
        assert!(track.progress(Some(0.60), true, true).is_none());
        assert_eq!(track.progress(Some(0.60), true, true), Some(Stop::Diverging));
    }
    #[test]
    fn a_command_that_never_moves_the_error_is_stalled() {
        let mut track = Track::new();
        let mut verdict = None;
        for _ in 0..STALL_TICKS + 1 {
            verdict = track.progress(Some(0.50), true, true);
        }
        assert_eq!(verdict, Some(Stop::Stalled));
    }
}
