//! Closed-loop motion, at the rate the robot's deadman actually allows.
//!
//! `robotd` clamps a velocity it has not seen refreshed in 500 ms. A language model answers in
//! hundreds of milliseconds to seconds, so the model can never be the thing on the wire — this
//! is. Everything here runs at 20 Hz (ten times the deadman budget), re-sends the twist every
//! tick, and returns a *result*, not a promise.
//!
//! Two rules the rest of the code depends on:
//!
//! - every loop ends with `robot.stop`, on every path, including the cancelled one;
//! - the gate is checked before each send, so a duck that falls over mid-walk stops being
//!   commanded on the next tick rather than on the next tool call.

mod run;
mod track;

use std::time::Duration;

use duck_ipc_proto::MoveParams;
use serde::{Deserialize, Serialize};

use crate::guard::Stop;

pub use self::run::{drive_schedule, goto, move_for, run, step};

/// The skills loop period. 50 ms against a 500 ms deadman is a ten-times margin; going faster
/// buys nothing the policy can use and costs a process wake per tick.
pub const TICK: Duration = Duration::from_millis(50);

/// How long a commanded motion may make no progress before it is called [`Stop::Stalled`].
///
/// Six ticks is 300 ms: long enough that the crawl of the last 20 cm — the slowest the loop ever
/// asks for — still counts as progress, short enough that a command below the dead band is
/// called what it is instead of being waited out.
/// How many consecutive observed ticks without progress before [`Stop::Stalled`].
///
/// Counted per *observation*, not per command: a 25 Hz state stream gives one fresh frame every
/// other 50 ms tick, and on a real wire the frame is tens of milliseconds old when it arrives.
/// Six ticks was three frames of evidence, which is how a duck that was still lifting its legs got
/// accused of stalling.
/// How long a fixed twist gets before it is judged, and why it gets anything at all.
///
/// A gait takes about a second to establish after a stop or a big turn — the first frames after
/// `scan` ends are the legs finding the floor again, and a `drive` that starts there covers 1.5 cm
/// while it does. Judging from the first tick accuses every such drive of stalling.
const WARMUP: Duration = Duration::from_millis(1_000);
const STALL_TICKS: u32 = 10;
/// A tick counts as progress when the distance improves by at least this much, metres.
///
/// 2 mm per 50 ms is 4 cm/s, which is slower than any gait this duck has and faster than none.
const STALL_STEP_M: f64 = 0.002;
/// How many consecutive worsening ticks before [`Stop::Diverging`].
const DIVERGE_STEPS: u32 = 3;
/// A worsening tick grows the distance by at least this much, metres.
const DIVERGE_STEP_M: f64 = 0.02;

/// Where to go. `x`/`y` absent means "align in place"; `yaw` absent means "arrive however you
/// arrive", which is what a walk to a point should do when nobody said otherwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub yaw: Option<f64>,
}

impl Target {
    pub fn point(x: f64, y: f64) -> Self {
        Self {
            x: Some(x),
            y: Some(y),
            yaw: None,
        }
    }

    pub fn heading(yaw: f64) -> Self {
        Self {
            x: None,
            y: None,
            yaw: Some(yaw),
        }
    }
}

/// Gains and limits. Defaults are deliberately timid: the duck is 300 g of plastic with a tall
/// centre of mass, and a target that takes four seconds is better than one that takes two and
/// falls over.
#[derive(Debug, Clone, Copy)]
pub struct Law {
    /// Metres per second per metre of error, before shaping.
    pub k_linear: f64,
    /// Radians per second per radian of heading error.
    pub k_yaw: f64,
    pub max_vx: f64,
    /// The slowest forward request worth sending, metres per second.
    ///
    /// **Measured, not guessed.** On the shipped `velstand` gait a forward command below about
    /// 0.15 m/s is not a slow walk, it is a duck standing still and thinking about it: at 0.10 it
    /// covered 5 mm in four seconds, while 0.20 covered 461 mm and 0.40 covered 928 mm. A law
    /// that shaped its way down to 0.06 m/s near the target (which `tanh` does, gently) spent the
    /// whole timeout in that dead band — twenty seconds and 25 mm of a 400 mm goal.
    ///
    /// So a request that means "move forward" is never sent below this. The gate on it is the
    /// tolerance, not the shaping: inside the tolerance the loop stops, outside it this is the
    /// floor.
    ///
    /// 0.22, not 0.18: the sweep that found the band bracketed it between 0.15 (no movement at
    /// all) and 0.20 (walked), and a plant built to stand still below 0.20 caught 0.18 still
    /// inside it — the approach stalled at 159 mm of a 300 mm target. The floor has to clear the
    /// band, not touch it.
    pub min_vx: f64,
    pub max_vy: f64,
    pub max_vyaw: f64,
    /// The slowest turn worth asking for, radians per second.
    ///
    /// **Measured, not guessed**, and it was the reason every `scan` step timed out. Turning in
    /// place has its own dead band, higher than the walking one: on the shipped `velstand` gait a
    /// 1.2 s command turned 0.002 rad/s at 0.8, 0.018 at 1.1, then 0.243 at 1.2, 0.316 at 1.3 and
    /// 0.888 at 1.6. A law capped at 0.9 rad/s was therefore commanding a duck to stand still and
    /// calling the result a turn.
    pub min_vyaw: f64,
    /// Turn first when the heading error is this large, rather than walking a curve.
    pub rotate_first_rad: f64,
}

impl Default for Law {
    fn default() -> Self {
        Self {
            k_linear: 1.6,
            k_yaw: 2.2,
            // 0.35 commanded is about 0.2 m/s walked, which is the speed this duck actually has.
            max_vx: 0.35,
            min_vx: 0.22,
            max_vy: 0.12,
            // 1.8 commanded is about 1.0 rad/s turned; the loop closes the rest.
            max_vyaw: 1.8,
            min_vyaw: 1.25,
            rotate_first_rad: 0.7,
        }
    }
}

impl Law {
    /// The law for the duck's current drive mode.
    ///
    /// `walk` is [`Law::default`], the measured gait. `roller` is the same idea on wheels, and the
    /// numbers there are **provisional**: a two-wheel balance has no gait dead band, so the floor
    /// can be far lower and starts from zero rather than from 0.22; and it cannot slide sideways,
    /// so `max_vy` is zero instead of small. Nothing here has been measured on the real robot in
    /// roller mode — the shape is right and the values are a starting point, not a fact.
    ///
    /// Turning is the one axis left at the walking cap on purpose: the first local run of this
    /// law asked for 2.4 rad/s and the duck fell over mid-turn inside a second. Rolling faster is
    /// a question about the wheel base; turning hard is a question about falling, and nothing here
    /// has answered the second one.
    pub fn for_mode(mode: &str) -> Self {
        match mode {
            "roller" => Self {
                k_linear: 1.8,
                k_yaw: 2.2,
                // Not faster than the walking cap. Measured in the simulator: a duck switched to
                // this law with `max_vx 0.45` fell over 0.85 s into a 0.3 m step, because a duck
                // that merely *says* roller is still standing on its legs. Wheels may be quicker;
                // nothing here has run on wheels, so this does not claim it.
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

    /// Trunk-frame twist that reduces the error. `yaw` is the robot's current heading in the
    /// same frame as the target; `tolerance_m` is how close counts as arrived, and only decides
    /// whether the drift floor below applies.
    fn twist(
        &self,
        dx: f64,
        dy: f64,
        heading_error: f64,
        yaw: f64,
        tolerance_m: f64,
    ) -> MoveParams {
        let (sin, cos) = yaw.sin_cos();
        // World error rotated into the trunk frame (x forward, y left): rotate by -yaw.
        let forward = cos * dx + sin * dy;
        let left = -sin * dx + cos * dy;

        let shape = |k: f64, error: f64, cap: f64| cap * (k * error / cap).tanh();

        if heading_error.abs() > self.rotate_first_rad {
            // Walking a curve with a large heading error is how a duck ends up sideways
            // against a wall. Turn on the spot, then go.
            return MoveParams {
                vx: 0.0,
                vy: 0.0,
                vyaw: turn_floor(
                    shape(self.k_yaw, heading_error, self.max_vyaw),
                    self.min_vyaw,
                ),
            };
        }

        MoveParams {
            vx: floor(
                shape(self.k_linear, forward, self.max_vx),
                forward,
                self.min_vx,
                tolerance_m,
            ),
            vy: shape(self.k_linear * 0.5, left, self.max_vy),
            vyaw: turn_floor(
                shape(self.k_yaw, heading_error, self.max_vyaw),
                self.min_vyaw,
            ),
        }
    }
}

/// The same rule as [`floor`], for a turn: a request that means "turn" is never below the band
/// where the gait ignores it. Unlike the walking floor there is no tolerance to exempt, because a
/// call that wants no turn asks for zero and `floor` leaves zero alone.
fn turn_floor(shaped: f64, min: f64) -> f64 {
    if shaped == 0.0 {
        return shaped;
    }
    shaped.signum() * shaped.abs().max(min)
}

/// Lift a forward request out of the gait's dead band when it is asking for something.
///
/// Asking for 0.06 m/s does not make the duck walk slowly, it makes it stand (see
/// [`Law::min_vx`]). So while the error is bigger than the tolerance, a request that is not zero
/// is at least `min`; inside the tolerance the loop is about to stop, and shaping is left alone.
fn floor(shaped: f64, error: f64, min: f64, tolerance_m: f64) -> f64 {
    if shaped == 0.0 || error.abs() <= tolerance_m {
        return shaped;
    }
    shaped.signum() * shaped.abs().max(min)
}

/// Whether the robot did anything at all, as opposed to whether the plan worked.
///
/// The two questions are different, and a harness that answers only the second one teaches its
/// model to read a refusal as a failure and a failure as a refusal. `Unknown` is the honest answer
/// when we were stopped without confirmation: the duck may still be coasting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Executed {
    /// Nothing was ever sent to the duck.
    None,
    /// At least one non-zero twist was accepted by the daemon.
    Some,
    /// We cannot tell — the last `robot.stop` was not acknowledged.
    Unknown,
}

/// How a motion ended, and how close it got.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Report {
    pub stop: Stop,
    /// What the duck actually did, which is not the same as whether it worked.
    pub executed: Executed,
    /// Final distance to the target, metres. `0.0` for an alignment-only target.
    pub err_m: f64,
    /// Final heading error, radians, wrapped to ±π.
    pub err_yaw_rad: f64,
    pub elapsed_ms: u64,
    /// How many distinct `robot.state` frames the loop acted on — a stalled telemetry link
    /// shows up here as a small number over a long `elapsed_ms`.
    pub samples: u32,
    /// Odometer distance actually covered, metres.
    pub travelled_m: f64,
    /// Whether the final `robot.stop` was acknowledged by the daemon.
    ///
    /// A motion that ends without this is reported as `executed: unknown`: a stop that was not
    /// answered is not a duck that has stopped.
    pub stop_confirmed: bool,
}

impl Report {
    pub fn reached(&self) -> bool {
        self.stop == Stop::Reached
    }

    /// A report for a motion that never ran, because it was cancelled before it could.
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
        Self {
            tolerance_m: 0.05,
            tolerance_yaw_rad: 0.12,
            timeout: Duration::from_secs(20),
        }
    }
}

/// Shortest signed angle, in (−π, π].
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

/// Turn a request phrased from the duck's own body into a displacement in the odometry frame.
///
/// `heading` is the way the duck will be facing when it walks — for "turn left then go", the
/// heading after the turn, because that is what a person means by it. `forward` is metres along
/// that heading, `left` is metres to its own left (so negative is to its right).
///
/// The odometry frame's origin is where the duck woke up and its x axis is the heading at
/// power-on, which is why this rotation is needed at all: "half a metre forward" and "x + 0.5"
/// are the same sentence only while the duck still faces where it started.
pub fn body_offset(heading: f64, forward: f64, left: f64) -> (f64, f64) {
    let (sin, cos) = heading.sin_cos();
    (forward * cos - left * sin, forward * sin + left * cos)
}

/// The fastest a steering command may ask for, in each axis.
///
/// Not a physical limit — the gait saturates around these — but the point where "the model asked
/// for 2 m/s" stops being a sentence about the duck. `drive` is the one tool that takes a raw
/// twist, and a raw twist with no ceiling is the only unbounded speed input in the whole surface.
pub const MAX_VX: f64 = 0.35;
pub const MAX_VY: f64 = 0.25;
pub const MAX_VYAW: f64 = 1.0;

/// Clamp a raw twist to what the duck can actually be asked for, and say whether it was needed.
pub fn cap(cmd: MoveParams) -> (MoveParams, bool) {
    let capped = MoveParams {
        vx: cmd.vx.clamp(-MAX_VX, MAX_VX),
        vy: cmd.vy.clamp(-MAX_VY, MAX_VY),
        vyaw: cmd.vyaw.clamp(-MAX_VYAW, MAX_VYAW),
    };
    let changed = capped.vx != cmd.vx || capped.vy != cmd.vy || capped.vyaw != cmd.vyaw;
    (capped, changed)
}

/// A caller's timeout, brought into the range the skills actually honour.
///
/// The tool, the CLI and `walk` all ask "how long may a move take", so it is answered here: 1 s
/// to 120 s. A budget of zero is a bug in the caller, not a request to try once; 120 s is where
/// waiting longer is worse than telling the model no.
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
        // A duck that woke up facing x and then turned a quarter turn left walks towards +y.
        let offset = body_offset(std::f64::consts::FRAC_PI_2, 0.5, 0.0);
        assert!(offset.0.abs() < 1e-9, "{offset:?}");
        assert!((offset.1 - 0.5).abs() < 1e-9, "{offset:?}");
    }

    #[test]
    fn stepping_left_is_the_ducks_own_left() {
        // Facing +x: its left is +y. Facing +y (yaw = pi/2): its left is -x.
        let ahead = body_offset(0.0, 0.0, 0.5);
        assert!((ahead.1 - 0.5).abs() < 1e-9, "{ahead:?}");
        let sideways = body_offset(std::f64::consts::FRAC_PI_2, 0.0, 0.5);
        assert!((sideways.0 + 0.5).abs() < 1e-9, "{sideways:?}");
    }

    #[test]
    fn a_body_offset_is_the_same_length_as_what_was_asked_for() {
        // Whatever the yaw, rotating a request must not stretch it: that would make "walk half
        // a metre" mean different distances depending on which way the duck happens to face.
        for yaw in [-2.5, -1.0, 0.0, 0.7, 3.0] {
            let (dx, dy) = body_offset(yaw, 0.42, -0.11);
            let length = (dx * dx + dy * dy).sqrt();
            let asked = (0.42f64.powi(2) + 0.11f64.powi(2)).sqrt();
            assert!(
                (length - asked).abs() < 1e-9,
                "yaw {yaw}: {length} vs {asked}"
            );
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
        // Under 0.15 m/s the shipped gait stands still and thinks about it; the floor has to
        // clear the band rather than touch it.
        assert!(walk.min_vx >= 0.2, "{}", walk.min_vx);
        assert!(walk.max_vy > 0.0, "a walking duck can side-step");
        // A name this build has never heard of is the walking law, not a silent empty one.
        assert_eq!(Law::for_mode("hopper").min_vx, walk.min_vx);
    }

    #[test]
    fn the_roller_law_has_no_floor_and_no_sideways() {
        let roller = Law::for_mode("roller");
        assert_eq!(roller.min_vx, 0.0, "wheels have no gait dead band");
        assert_eq!(
            roller.max_vy, 0.0,
            "a two-wheel balance cannot slide sideways"
        );
        assert_eq!(roller.min_vyaw, 0.0);
        // Roller mode is a claim about the body, and the body may still be legs: the ceiling
        // stays under the walking one until something has driven on wheels.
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
        // Target 1 m ahead on +x, duck already facing +x: all of the error is forward.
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
        // 75 mm out: shaping alone would ask for ~0.11 m/s, which this gait treats as "stand".
        let law = Law::default();
        let cmd = law.twist(0.075, 0.0, 0.0, 0.0, 0.05);
        assert!(cmd.vx >= law.min_vx - 1e-9, "{} below the floor", cmd.vx);
        assert!(cmd.vx <= law.max_vx + 1e-9);
    }

    #[test]
    fn a_turn_is_not_asked_for_at_a_standing_pace() {
        // The turn dead band sits between 1.1 and 1.2 rad/s on the shipped gait; a law capped
        // below it turns nothing, which is exactly how every `scan` step timed out.
        let law = Law::default();
        assert!(
            law.min_vyaw > 1.1,
            "a turn below ~1.2 rad/s is a duck standing still: {}",
            law.min_vyaw
        );

        // A small heading error still asks for a real turn.
        let cmd = law.twist(0.0, 0.0, 0.05, 0.0, 0.05);
        assert!(
            cmd.vyaw >= law.min_vyaw - 1e-9,
            "0.05 rad of error must still turn at the floor, not at {}",
            cmd.vyaw
        );

        // And a walk with a heading error to fix keeps the floor too.
        let cmd = law.twist(1.0, 0.0, 0.02, 0.0, 0.05);
        assert!(cmd.vyaw.abs() >= law.min_vyaw - 1e-9, "{}", cmd.vyaw);

        // No error, no turn: the floor must not invent one.
        let cmd = law.twist(1.0, 0.0, 0.0, 0.0, 0.05);
        assert_eq!(cmd.vyaw, 0.0);
    }

    #[test]
    fn inside_the_tolerance_nothing_is_forced() {
        let law = Law::default();
        let cmd = law.twist(0.02, 0.0, 0.0, 0.0, 0.05);
        assert!(
            cmd.vx < law.min_vx,
            "the last centimetre is shaped, not floored"
        );
    }

    #[test]
    fn the_floor_keeps_the_sign_of_a_reverse_request() {
        let law = Law::default();
        let cmd = law.twist(-0.075, 0.0, 0.0, 0.0, 0.05);
        assert!(
            cmd.vx <= -law.min_vx + 1e-9,
            "backwards means backwards: {}",
            cmd.vx
        );
    }
}
