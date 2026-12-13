mod run;
mod track;

use std::time::Duration;

use duck_ipc_proto::MoveParams;
use serde::{Deserialize, Serialize};

use crate::guard::Stop;

pub use self::run::{drive_schedule, goto, move_for, run, step};

pub const TICK: Duration = Duration::from_millis(50);

const WARMUP: Duration = Duration::from_millis(1_000);
const STALL_TICKS: u32 = 10;
const STALL_STEP_M: f64 = 0.002;
const DIVERGE_STEPS: u32 = 3;
const DIVERGE_STEP_M: f64 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub yaw: Option<f64>,
}

impl Target {
    pub fn point(x: f64, y: f64) -> Self {
        Self { x: Some(x), y: Some(y), yaw: None }
    }

    pub fn heading(yaw: f64) -> Self {
        Self { x: None, y: None, yaw: Some(yaw) }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Law {
    pub k_linear: f64,
    pub k_yaw: f64,
    pub max_vx: f64,
    pub min_vx: f64,
    pub max_vy: f64,
    pub max_vyaw: f64,
    pub min_vyaw: f64,
    pub rotate_first_rad: f64,
}

impl Default for Law {
    fn default() -> Self {
        Self {
            k_linear: 1.6,
            k_yaw: 2.2,
            max_vx: 0.35,
            min_vx: 0.22,
            max_vy: 0.12,
            max_vyaw: 1.8,
            min_vyaw: 1.25,
            rotate_first_rad: 0.7,
        }
    }
}

impl Law {
    pub fn for_mode(mode: &str) -> Self {
        match mode {
            "roller" => Self {
                k_linear: 1.8,
                k_yaw: 2.2,
                max_vx: 0.30,
                min_vx: 0.0,
                max_vy: 0.0,
                max_vyaw: 1.6,
                min_vyaw: 0.0,
                rotate_first_rad: 0.5,
            },
            _ => Self::default(),
        }
    }

    fn twist(&self, dx: f64, dy: f64, heading_error: f64, yaw: f64, tolerance_m: f64) -> MoveParams {
        let (sin, cos) = yaw.sin_cos();
        let forward = cos * dx + sin * dy;
        let left = -sin * dx + cos * dy;

        let shape = |k: f64, error: f64, cap: f64| cap * (k * error / cap).tanh();

        if heading_error.abs() > self.rotate_first_rad {
            return MoveParams {
                vx: 0.0,
                vy: 0.0,
                vyaw: turn_floor(shape(self.k_yaw, heading_error, self.max_vyaw), self.min_vyaw),
            };
        }

        MoveParams {
            vx: floor(shape(self.k_linear, forward, self.max_vx), forward, self.min_vx, tolerance_m),
            vy: shape(self.k_linear * 0.5, left, self.max_vy),
            vyaw: turn_floor(shape(self.k_yaw, heading_error, self.max_vyaw), self.min_vyaw),
        }
    }
}

fn turn_floor(shaped: f64, min: f64) -> f64 {
    if shaped == 0.0 {
        return shaped;
    }
    shaped.signum() * shaped.abs().max(min)
}

fn floor(shaped: f64, error: f64, min: f64, tolerance_m: f64) -> f64 {
    if shaped == 0.0 || error.abs() <= tolerance_m {
        return shaped;
    }
    shaped.signum() * shaped.abs().max(min)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Executed {
    None,
    Some,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Report {
    pub stop: Stop,
    pub executed: Executed,
    pub err_m: f64,
    pub err_yaw_rad: f64,
    pub elapsed_ms: u64,
    pub samples: u32,
    pub travelled_m: f64,
    pub stop_confirmed: bool,
}

impl Report {
    pub fn reached(&self) -> bool {
        self.stop == Stop::Reached
    }

    pub fn idle(stop: Stop) -> Self {
        Self {
            stop,
            executed: Executed::None,
            err_m: 0.0,
            err_yaw_rad: 0.0,
            elapsed_ms: 0,
            samples: 0,
            travelled_m: 0.0,
            stop_confirmed: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub tolerance_m: f64,
    pub tolerance_yaw_rad: f64,
    pub timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { tolerance_m: 0.05, tolerance_yaw_rad: 0.12, timeout: Duration::from_secs(20) }
    }
}

pub fn wrap(mut angle: f64) -> f64 {
    const TAU: f64 = std::f64::consts::TAU;
    angle %= TAU;
    if angle > std::f64::consts::PI {
        angle -= TAU;
    } else if angle <= -std::f64::consts::PI {
        angle += TAU;
    }
    angle
}

pub fn body_offset(heading: f64, forward: f64, left: f64) -> (f64, f64) {
    let (sin, cos) = heading.sin_cos();
    (forward * cos - left * sin, forward * sin + left * cos)
}

pub const MAX_VX: f64 = 0.35;
pub const MAX_VY: f64 = 0.25;
pub const MAX_VYAW: f64 = 1.0;

pub fn cap(cmd: MoveParams) -> (MoveParams, bool) {
    let capped = MoveParams {
        vx: cmd.vx.clamp(-MAX_VX, MAX_VX),
        vy: cmd.vy.clamp(-MAX_VY, MAX_VY),
        vyaw: cmd.vyaw.clamp(-MAX_VYAW, MAX_VYAW),
    };
    let changed = capped.vx != cmd.vx || capped.vy != cmd.vy || capped.vyaw != cmd.vyaw;
    (capped, changed)
}

pub fn budget(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds.clamp(1.0, 120.0))
}

#[cfg(test)]
mod body_offset_tests {
    use super::*;

    #[test]
    fn facing_forward_is_just_x() {
        let offset = body_offset(0.0, 0.5, 0.0);
        assert!((offset.0 - 0.5).abs() < 1e-9, "{offset:?}");
        assert!(offset.1.abs() < 1e-9, "{offset:?}");
    }

    #[test]
    fn facing_left_of_x_turns_forward_into_y() {
        let offset = body_offset(std::f64::consts::FRAC_PI_2, 0.5, 0.0);
        assert!(offset.0.abs() < 1e-9, "{offset:?}");
        assert!((offset.1 - 0.5).abs() < 1e-9, "{offset:?}");
    }

    #[test]
    fn stepping_left_is_the_ducks_own_left() {
        let ahead = body_offset(0.0, 0.0, 0.5);
        assert!((ahead.1 - 0.5).abs() < 1e-9, "{ahead:?}");
        let sideways = body_offset(std::f64::consts::FRAC_PI_2, 0.0, 0.5);
        assert!((sideways.0 + 0.5).abs() < 1e-9, "{sideways:?}");
    }

    #[test]
    fn a_body_offset_is_the_same_length_as_what_was_asked_for() {
        for yaw in [-2.5, -1.0, 0.0, 0.7, 3.0] {
            let (dx, dy) = body_offset(yaw, 0.42, -0.11);
            let length = (dx * dx + dy * dy).sqrt();
            let asked = (0.42f64.powi(2) + 0.11f64.powi(2)).sqrt();
            assert!((length - asked).abs() < 1e-9, "yaw {yaw}: {length} vs {asked}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_is_shortest_path() {
        assert!((wrap(0.1) - 0.1).abs() < 1e-12);
        assert!((wrap(3.0 * std::f64::consts::PI) - std::f64::consts::PI).abs() < 1e-12);
        assert!((wrap(-3.0 * std::f64::consts::PI) - std::f64::consts::PI).abs() < 1e-12);
        assert!(wrap(2.0 * std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn the_walking_floor_stays_above_the_gait_dead_band() {
        let walk = Law::for_mode("walk");
        assert!(walk.min_vx >= 0.2, "{}", walk.min_vx);
        assert!(walk.max_vy > 0.0, "a walking duck can side-step");
        assert_eq!(Law::for_mode("hopper").min_vx, walk.min_vx);
    }

    #[test]
    fn the_roller_law_has_no_floor_and_no_sideways() {
        let roller = Law::for_mode("roller");
        assert_eq!(roller.min_vx, 0.0, "wheels have no gait dead band");
        assert_eq!(roller.max_vy, 0.0, "a two-wheel balance cannot slide sideways");
        assert_eq!(roller.min_vyaw, 0.0);
        assert!(roller.max_vx <= Law::default().max_vx);
        assert!(roller.max_vyaw <= Law::default().max_vyaw);
    }

    #[test]
    fn the_law_stops_short_of_the_cap() {
        let law = Law::default();
        let cmd = law.twist(10.0, 0.0, 0.0, 0.0, 0.05);
        assert!(cmd.vx <= law.max_vx + 1e-9, "{}", cmd.vx);
        assert!(cmd.vx > 0.9 * law.max_vx, "far target should saturate");
    }

    #[test]
    fn a_large_heading_error_turns_before_it_walks() {
        let law = Law::default();
        let cmd = law.twist(1.0, 0.0, 1.2, 0.0, 0.05);
        assert_eq!(cmd.vx, 0.0);
        assert_eq!(cmd.vy, 0.0);
        assert!(cmd.vyaw > 0.0, "positive error turns left");
    }

    #[test]
    fn flying_forward_is_forward_in_the_trunk_frame() {
        let law = Law::default();
        let cmd = law.twist(1.0, 0.0, 0.0, 0.0, 0.05);
        assert!(cmd.vx > 0.0);
        assert!(cmd.vy.abs() < 1e-9);
    }

    #[test]
    fn a_target_to_the_left_maps_to_positive_vy() {
        let law = Law::default();
        let cmd = law.twist(0.0, 1.0, 0.0, 0.0, 0.05);
        assert!(cmd.vy > 0.0, "vy is left-positive");
        assert!(cmd.vx.abs() < 1e-9);
    }

    #[test]
    fn a_short_hop_is_not_asked_for_at_a_standing_pace() {
        let law = Law::default();
        let cmd = law.twist(0.075, 0.0, 0.0, 0.0, 0.05);
        assert!(cmd.vx >= law.min_vx - 1e-9, "{} below the floor", cmd.vx);
        assert!(cmd.vx <= law.max_vx + 1e-9);
    }

    #[test]
    fn a_turn_is_not_asked_for_at_a_standing_pace() {
        let law = Law::default();
        assert!(law.min_vyaw > 1.1, "a turn below ~1.2 rad/s is a duck standing still: {}", law.min_vyaw);

        let cmd = law.twist(0.0, 0.0, 0.05, 0.0, 0.05);
        assert!(cmd.vyaw >= law.min_vyaw - 1e-9, "0.05 rad of error must still turn at the floor, not at {}", cmd.vyaw);

        let cmd = law.twist(1.0, 0.0, 0.02, 0.0, 0.05);
        assert!(cmd.vyaw.abs() >= law.min_vyaw - 1e-9, "{}", cmd.vyaw);

        let cmd = law.twist(1.0, 0.0, 0.0, 0.0, 0.05);
        assert_eq!(cmd.vyaw, 0.0);
    }

    #[test]
    fn inside_the_tolerance_nothing_is_forced() {
        let law = Law::default();
        let cmd = law.twist(0.02, 0.0, 0.0, 0.0, 0.05);
        assert!(cmd.vx < law.min_vx, "the last centimetre is shaped, not floored");
    }

    #[test]
    fn the_floor_keeps_the_sign_of_a_reverse_request() {
        let law = Law::default();
        let cmd = law.twist(-0.075, 0.0, 0.0, 0.0, 0.05);
        assert!(cmd.vx <= -law.min_vx + 1e-9, "backwards means backwards: {}", cmd.vx);
    }
}
