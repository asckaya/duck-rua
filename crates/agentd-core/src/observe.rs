//! One cheap read of the whole robot, in the shape a model should see it.
//!
//! The rules this obeys, because an observation is the most frequently called thing an agent
//! does and the easiest one to get subtly wrong:
//!
//! - **It never moves anything.** No commands, no subscriptions beyond the one the connection
//!   already owns, no retries that touch the actuators.
//! - **It answers in one call.** A model that needs three round trips to learn "am I fallen
//!   over" spends a whole turn on bookkeeping.
//! - **It says which frame it is in.** `odom` here is `robotd`'s contact odometry: the origin
//!   is wherever the duck was when it powered on, and it drifts. The SLAM map's origin is a
//!   different place with a different drift. Mixing them silently is how a duck walks into a
//!   wall while reporting success, so the frame is a field, not a footnote.
//! - **It predicts refusal.** `can_move` carries the gate's verdict for a nominal forward
//!   command, so the model learns "not before homing" from the observation instead of from a
//!   failed tool call.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::duck::Duck;
use crate::guard::{Guard, Stop};
use crate::voice::Capability;
use duck_ipc_proto::MoveParams;

/// The frame every coordinate in this crate is in, until map support says otherwise.
pub const FRAME_ODOM: &str = "odom";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub yaw: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Driving {
    /// Who last commanded the base, per `robotd`'s own bookkeeping (`padd`, `agentd`, …).
    pub source: Option<String>,
    /// Whether a person is holding the pad *right now*, as opposed to it merely being paired.
    pub pad: bool,
    /// Everything `robotd` clamped the last command for. Contains `"deadman"` when the last
    /// command aged out, which is the difference between "someone is driving" and "nobody is".
    pub limited_by: Vec<String>,
    /// `RobotState::autonomous`: the duck is obeying its own brain rather than a remote.
    ///
    /// Reported because it changes what a refusal means: with this on, a motion comes back
    /// `taken` and the only honest next move is to say so, not to retry.
    pub autonomous: bool,
}

/// What the trunk's IMU says the body is doing, as opposed to what the wheels claim.
///
/// Contact odometry cannot tell "turning" from "skidding on a rug", and it has no idea whether
/// the robot is being leant on. This can.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Attitude {
    /// Pitch and roll of the trunk, degrees, from the IMU's orientation.
    pub pitch_deg: f64,
    pub roll_deg: f64,
    /// Yaw rate about the body's vertical, rad/s, positive left.
    pub yaw_rate: f64,
}

/// The control loop's health: the one number that explains a duck that answers slowly.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoopHealth {
    pub target_hz: f64,
    pub achieved_hz: Option<f64>,
    pub missed: u64,
    pub last_tick_age_ms: Option<u64>,
}

/// The IMU's own health, separate from what it measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImuHealth {
    pub ready: bool,
    /// Times the fusion has gone stale since boot — non-zero means the readings above are late.
    pub stale_blocks: u64,
}

/// The hottest servo, because a knee holding a squat is the part that complains first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Motors {
    pub max_c: f64,
    pub hottest: String,
}

/// The robot's lifetime book, trimmed to what changes how a walk should be planned.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Life {
    pub boots: u64,
    pub falls: u64,
    /// Lifetime ground distance, metres — contact odometry, so it drifts like the odometry.
    pub distance_m: f64,
    pub powered_s: f64,
}

/// One pad button and what it runs. A button bound to a skill this robot does not have carries
/// `error`: pressing it does nothing, and nothing else on the wire says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadButton {
    pub button: String,
    /// Empty means somebody switched this button off on purpose.
    pub skill: String,
    pub overridden: bool,
    pub error: Option<String>,
}

/// The pad's buttons, in the order the daemon lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pad {
    pub buttons: Vec<PadButton>,
}

/// What the robot has heard lately: the two counts and the one verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hearing {
    pub petting: bool,
    pub noises: u64,
    pub voices: u64,
}

/// Autonomous soccer, as the robot reports it. Present only while the game is switched on.
///
/// `phase` is the daemon's own word for what it is doing (`searching`, `approaching`,
/// `lining up`, `kicking`, `waiting for the policy`). Carried verbatim rather than mapped: a
/// phase this build has never heard of should read as itself, not as "unknown".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Soccer {
    pub phase: String,
    /// The camera's own line — `looking at 3 Hz`, or why it is not. This is the one that
    /// explains a duck that has stopped looking for the ball.
    pub camera: String,
    /// Where the ball is on the floor, in the robot's own heading frame (+x ahead, +y left),
    /// metres. The last sighting, carried by odometry.
    pub target_m: Option<[f64; 2]>,
    pub armed: bool,
}

/// The head's depth sensor played as an instrument.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Theremin {
    /// The note being sounded, hertz. `None` is silence, which is not an error.
    pub note_hz: Option<f64>,
    /// Distance to the hand, metres.
    pub hand_m: Option<f64>,
    /// How open the beak is being driven, 0..1.
    pub mouth: f64,
    /// The note is a held memory of a frame just gone, bridging a dropout.
    pub held: bool,
}

/// Looking for other ducks to sing with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chorale {
    pub listening: bool,
    /// Which part this duck sings, while it is singing.
    pub part: Option<String>,
    pub voices: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub ok: bool,
    /// Why a forward command would be refused, when it would be.
    pub why: Option<String>,
    /// The next thing to do about it, in the words `Stop::hint` already uses.
    pub hint: Option<String>,
}

/// Three states, because `robot.policies` answers `Option<bool>`: `?` means the daemon did not
/// say, which a reader must not confuse with "no".
fn flag(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "?",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Observation {
    /// Robot time, seconds since `robotd` started.
    pub t: f64,
    /// How old the state frame behind this observation was, in milliseconds.
    ///
    /// Reported because a frozen frame is indistinguishable from a motionless duck by every
    /// other field here, and `gate` will refuse to say `clear` past a certain age.
    pub frame_age_ms: Option<u64>,
    /// The frame `pose` is in. Always present, never implied.
    pub frame: String,
    pub pose: Pose,
    /// Trunk height in metres. This is the third odometry component, not an altitude.
    pub trunk_height_m: f64,
    pub volts: Option<f64>,
    pub percent: Option<f64>,
    pub fallen: bool,
    pub limp: bool,
    pub picked_up: bool,
    pub policy: String,
    pub mode: Option<String>,
    pub enabled: Option<bool>,
    pub homed: Option<bool>,
    pub sitting: Option<bool>,
    /// The last policy change that failed. The robot keeps running what it had, so this is
    /// degraded, never unhealthy.
    pub change_error: Option<String>,
    /// Slots that are not running what was asked of them, as `slot: error`.
    pub slot_errors: Vec<String>,
    pub driving: Driving,
    /// Whatever `robotd` currently answers to. Never a hardcoded list.
    pub skills: Arc<Vec<String>>,
    pub voice: Capability,
    pub gate: Gate,
    /// Nearest thing in front, metres, from the head's depth sensor. `None` is "no sensor, no
    /// frame, or nothing in the band", never "clear".
    pub front_m: Option<f64>,
    pub attitude: Option<Attitude>,
    pub imu: Option<ImuHealth>,
    pub loop_health: LoopHealth,
    pub motors: Option<Motors>,
    /// Head joint angles, in `robot.model`'s `head_joints` order when the model has answered.
    pub head: Vec<f64>,
    pub head_joints: Vec<String>,
    /// The occupancy grid `mapd` last answered, when there is one. The panel draws it; `summary`
    /// turns the same bytes into a sentence for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_grid: Option<duck_ipc_proto::MapGridResult>,
    pub hearing: Option<Hearing>,
    /// Joints whose impact guard tripped on the last frame, as `name(flag)`.
    pub impacts: Vec<String>,
    pub life: Option<Life>,
    /// The three switches whose state changes what the duck *is*, not where it goes. Absent
    /// unless they are on: an off soccer game should not print a line every `observe`.
    pub soccer: Option<Soccer>,
    pub theremin: Option<Theremin>,
    pub chorale: Option<Chorale>,
    /// What the handheld controller's buttons do — the one piece of "who is driving" that the
    /// daemon publishes without being asked to change anything.
    pub pad: Option<Pad>,
}

impl Observation {
    /// Gather, without touching the actuators.
    ///
    /// `state` is required: before the first `robot.state` frame there is nothing honest to
    /// report, and inventing zeros for a robot we have not heard from is how a caller ends up
    /// believing the duck is standing at the origin.
    pub fn gather(duck: &Duck, voice: Capability) -> Option<Self> {
        let state = duck.state()?;
        let policies = duck.policies();
        let health = duck.health();

        // A nominal forward command, purely to ask the gate for its verdict.
        let probe = MoveParams {
            vx: 0.1,
            vy: 0.0,
            vyaw: 0.0,
        };
        // A frame is evidence about *now* only while it is fresh. Without this the gate would
        // happily say `clear` while the daemon has been gone for minutes, and the model would
        // act on a photograph of a duck.
        let age = duck.frame_age();
        let stale = duck.is_closed() || age.is_some_and(|age| age > duck.guard().telemetry_stale);
        let model = duck.model();
        let vetbook = duck.vetbook();
        // Depth is an answer about the duck's surroundings only while the pose it is interpreted
        // in is current: a range ray-cast into a stale trunk pose measures where the duck was.
        // Below `telemetry_stale` the answer is `None`, matching the gate's `NoTelemetry`.
        //
        // Measured once and handed to the gate: a second call returns the same answer at 744 ns
        // and a ray-cast over 64 zones.
        let front_m = if stale { None } else { duck.front_m(&state) };
        let verdict = if stale {
            Some(Stop::NoTelemetry)
        } else {
            duck.guard().check(&duck.facts_for(&state, front_m), probe)
        };
        let attitude = state.imu.as_ref().map(|imu| {
            let [w, x, y, z] = imu.quat;
            // Pitch and roll of the trunk, from its orientation. The formulas are the usual
            // ones for a scalar-first quaternion; at gimbal lock (pitch ±90°) roll is 0 by
            // convention and the pitch carries the whole tilt.
            let pitch = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
            let roll = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
            Attitude {
                pitch_deg: pitch.to_degrees(),
                roll_deg: roll.to_degrees(),
                yaw_rate: imu.gyro[2],
            }
        });
        let impacts = state
            .impact_guard
            .iter()
            .enumerate()
            .filter_map(|(index, flag)| {
                let flag = (*flag)?;
                let name = model
                    .as_ref()
                    .and_then(|model| model.joint_names.get(index).cloned())
                    .unwrap_or_else(|| format!("joint {index}"));
                Some(format!("{name}({flag})"))
            })
            .collect();
        let head_joints = model
            .as_ref()
            .map(|model| model.head_joints.clone())
            .unwrap_or_default();
        // A button bound to a skill that is not in the list is a button that does nothing when
        // pressed, and pressing it is otherwise the only way to find out. The daemon sets `error`
        // when it notices; a daemon that does not is checked here against the list it just gave.
        // One call, not two: the list is needed for the pad check and again below, and each
        // call used to rebuild it from scratch.
        let known = duck.skills();
        let pad = duck.bindings().map(|bindings| Pad {
            buttons: bindings
                .bindings
                .iter()
                .map(|binding| PadButton {
                    button: binding.button.clone(),
                    skill: binding.skill.clone(),
                    overridden: binding.overridden,
                    error: match &binding.error {
                        Some(error) => Some(error.clone()),
                        None if binding.skill.is_empty() || known.contains(&binding.skill) => None,
                        None => Some(format!("no skill named `{}`", binding.skill)),
                    },
                })
                .collect(),
        });
        let life = vetbook.as_ref().map(|book| Life {
            boots: book.life.boots,
            falls: book.life.falls,
            distance_m: book.life.distance_m,
            powered_s: book.life.powered_s,
        });

        Some(Self {
            t: state.t,
            frame_age_ms: age.map(|age| age.as_millis() as u64),
            frame: FRAME_ODOM.to_owned(),
            pose: Pose {
                x: state.odom.position[0],
                y: state.odom.position[1],
                yaw: state.odom.yaw,
            },
            trunk_height_m: state.odom.position[2],
            volts: health
                .as_ref()
                .and_then(|h| h.battery.as_ref())
                .map(|b| b.volts),
            percent: health
                .as_ref()
                .and_then(|h| h.battery.as_ref())
                .map(|b| b.percent),
            fallen: state.safety.fallen,
            limp: state.safety.limp,
            picked_up: state.safety.picked_up,
            policy: state.policy.clone(),
            mode: policies.as_ref().map(|p| p.mode.clone()),
            enabled: policies.as_ref().map(|p| p.enabled),
            homed: policies.as_ref().and_then(|p| p.homed),
            sitting: policies.as_ref().and_then(|p| p.sitting),
            change_error: policies.as_ref().and_then(|p| p.change_error.clone()),
            slot_errors: policies
                .as_ref()
                .map(|p| {
                    p.slots
                        .iter()
                        .filter_map(|slot| {
                            slot.error
                                .as_ref()
                                .map(|error| format!("{}: {error}", slot.slot))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            driving: Driving {
                source: state.movement.source.clone(),
                pad: duck.pad_holding(&state),
                autonomous: state.autonomous,
                limited_by: state.movement.limited_by.clone(),
            },
            skills: Arc::clone(&known),
            voice,
            gate: Gate {
                ok: verdict.is_none(),
                why: verdict.map(|s| s.as_str().to_owned()),
                hint: verdict.map(|s| s.hint().to_owned()),
            },
            front_m,
            attitude,
            imu: health.as_ref().and_then(|h| h.imu).map(|imu| ImuHealth {
                ready: imu.ready,
                stale_blocks: imu.stale_blocks,
            }),
            // `robot.health` says more (how late the last tick was); the state frame says enough
            // on its own, and the state frame is the one that always arrives.
            loop_health: match health.as_ref().and_then(|h| h.control_loop) {
                Some(loop_health) => LoopHealth {
                    target_hz: loop_health.target_hz,
                    achieved_hz: loop_health.achieved_hz,
                    missed: loop_health.missed,
                    last_tick_age_ms: Some(loop_health.last_tick_age_ms),
                },
                None => LoopHealth {
                    target_hz: 50.0,
                    achieved_hz: Some(state.control_loop.hz),
                    missed: state.control_loop.missed,
                    last_tick_age_ms: None,
                },
            },
            motors: health
                .as_ref()
                .and_then(|h| h.motors.as_ref())
                .map(|motors| Motors {
                    max_c: motors.max_c,
                    hottest: motors.hottest.clone(),
                }),
            head: state.head.to_vec(),
            head_joints,
            map_grid: duck
                .map()
                .and_then(|map| map.grid())
                .map(|grid| (*grid).clone()),
            hearing: state.hearing.map(|hearing| Hearing {
                petting: hearing.petting,
                noises: u64::from(hearing.noises),
                voices: u64::from(hearing.voices),
            }),
            impacts,
            life,
            soccer: state.soccer.as_ref().map(|soccer| Soccer {
                phase: soccer.phase.clone(),
                camera: soccer.camera.clone(),
                target_m: soccer.target_m,
                armed: soccer.autonomous,
            }),
            theremin: state.theremin.as_ref().map(|theremin| Theremin {
                note_hz: theremin.note_hz,
                hand_m: theremin.hand_range_m,
                mouth: theremin.mouth,
                held: theremin.held,
            }),
            chorale: state.chorale.as_ref().map(|chorale| Chorale {
                listening: chorale.listening,
                part: chorale.part.clone(),
                voices: chorale.voices,
            }),
            pad,
        })
    }

    /// The pose alone. The frame is part of the answer rather than a footnote: `mapd` and
    /// `robotd` both have one, and they disagree about where the origin is.
    pub fn where_line(&self) -> String {
        format!(
            "frame {}  x={:+.3} y={:+.3} yaw={:+.2} rad  (>0 yaw turns left)",
            self.frame, self.pose.x, self.pose.y, self.pose.yaw
        )
    }

    /// A human line per fact, for the CLI. The JSON is the interface; this is for eyes.
    pub fn summary(&self) -> String {
        use std::fmt::Write;

        let mut out = String::new();
        let _ = writeln!(
            out,
            "pose   x={:+.3} y={:+.3} yaw={:+.2} rad  ({}, origin = power-on)",
            self.pose.x, self.pose.y, self.pose.yaw, self.frame
        );
        match (self.volts, self.percent) {
            (Some(v), Some(p)) => {
                let _ = writeln!(out, "pack   {v:.2} V ({p:.0}%)");
            }
            _ => {
                let _ = writeln!(out, "pack   unknown");
            }
        }
        let _ = writeln!(
            out,
            "body   policy={} fallen={} limp={} picked_up={}",
            self.policy, self.fallen, self.limp, self.picked_up
        );
        if let Some(attitude) = self.attitude {
            let imu = match self.imu {
                Some(imu) if imu.ready && imu.stale_blocks == 0 => "imu ready".to_owned(),
                Some(imu) if !imu.ready => "imu not ready".to_owned(),
                Some(imu) => format!("imu {} stale blocks", imu.stale_blocks),
                None => "imu ?".to_owned(),
            };
            let _ = writeln!(
                out,
                "att    pitch {:+0.1}° roll {:+0.1}° yaw_rate {:+0.2} rad/s  ({imu})",
                attitude.pitch_deg, attitude.roll_deg, attitude.yaw_rate
            );
        }
        {
            let loop_health = self.loop_health;
            let achieved = loop_health
                .achieved_hz
                .map(|hz| format!("{hz:.1}"))
                .unwrap_or_else(|| "?".to_owned());
            let age = loop_health
                .last_tick_age_ms
                .map(|ms| format!(", last tick {ms} ms ago"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "loop   {achieved} of {:.1} Hz, {} missed{age}",
                loop_health.target_hz, loop_health.missed
            );
        }
        if self.change_error.is_some() || !self.slot_errors.is_empty() {
            let mut said = self.slot_errors.join("; ");
            if let Some(error) = &self.change_error {
                if !said.is_empty() {
                    said.push_str("; ");
                }
                said.push_str("last change: ");
                said.push_str(error);
            }
            let _ = writeln!(out, "slots  {said}");
        }
        if !self.head.is_empty() {
            let joints = if self.head_joints.len() == self.head.len() {
                self.head
                    .iter()
                    .zip(&self.head_joints)
                    .map(|(angle, name)| format!("{name} {angle:+.2}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                self.head
                    .iter()
                    .map(|angle| format!("{angle:+.2}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let _ = writeln!(out, "head   {joints} rad");
        }
        if let Some(hearing) = self.hearing {
            let _ = writeln!(
                out,
                "hear   petting={} noises={} voices={}",
                flag(Some(hearing.petting)),
                hearing.noises,
                hearing.voices
            );
        }
        if !self.impacts.is_empty() {
            let _ = writeln!(out, "impact {}", self.impacts.join(" "));
        }
        if let Some(motors) = &self.motors {
            let _ = writeln!(out, "motor  {:.1} °C ({})", motors.max_c, motors.hottest);
        }
        if let Some(pad) = &self.pad {
            // Short on purpose: this line exists to say whether a human's thumb is on the
            // duck, and a full list would bury that.
            let said = pad
                .buttons
                .iter()
                .map(|button| {
                    let what = if button.skill.is_empty() {
                        "-".to_owned()
                    } else if button.error.is_some() {
                        format!("{} (missing)", button.skill)
                    } else {
                        button.skill.clone()
                    };
                    format!("{}={}", button.button, what)
                })
                .collect::<Vec<_>>()
                .join(" ");
            let changed = pad.buttons.iter().filter(|b| b.overridden).count();
            let _ = writeln!(
                out,
                "pad    {said}{}",
                if changed > 0 {
                    format!("  ({changed} changed)")
                } else {
                    String::new()
                }
            );
        }
        if let Some(life) = self.life {
            let _ = writeln!(
                out,
                "life   {} boots, {} falls, {:.1} m walked, {:.1} h on",
                life.boots,
                life.falls,
                life.distance_m,
                life.powered_s / 3600.0
            );
        }
        let clamped = if self.driving.limited_by.is_empty() {
            "nothing".to_owned()
        } else {
            self.driving.limited_by.join(",")
        };
        let _ = writeln!(
            out,
            "state  homed={} sitting={} mode={} enabled={}",
            flag(self.homed),
            flag(self.sitting),
            self.mode.as_deref().unwrap_or("?"),
            flag(self.enabled)
        );
        // `-` rather than `none`: the column stays aligned, and a missing answer is not the
        // same claim as an empty one.
        let _ = writeln!(
            out,
            "drive  source={} pad_held={} autonomous={} clamped_by={}",
            self.driving.source.as_deref().unwrap_or("-"),
            self.driving.pad,
            // A bool, not `flag(...)`: this field is on every frame, so there is nothing to be
            // unsure about — unlike `homed`, which needs a second RPC to answer.
            self.driving.autonomous,
            clamped
        );
        let voice = if self.voice.tts || self.voice.asr {
            format!(
                "asr={} tts={}",
                self.voice.asr_backend, self.voice.tts_backend
            )
        } else {
            "none".to_owned()
        };
        let _ = writeln!(out, "voice  {voice}");
        if self.gate.ok {
            let _ = writeln!(out, "gate   clear");
        } else {
            let _ = writeln!(
                out,
                "gate   blocked: {} — {}",
                self.gate.why.as_deref().unwrap_or("?"),
                self.gate.hint.as_deref().unwrap_or("")
            );
        }
        if let Some(soccer) = &self.soccer {
            let mut line = format!("soccer {}", soccer.phase);
            if let Some([x, y]) = soccer.target_m {
                let _ = write!(line, ", ball at ({x:+.2}, {y:+.2}) m");
            }
            if !soccer.armed {
                let _ = write!(line, " — hand driven");
            }
            let _ = write!(line, " ({})", soccer.camera);
            let _ = writeln!(out, "{line}");
        }
        if let Some(theremin) = self.theremin {
            match (theremin.note_hz, theremin.hand_m) {
                (Some(hz), Some(hand)) => {
                    let _ = writeln!(
                        out,
                        "theremin {hz:.0} Hz, hand {hand:.2} m, mouth {:.2}{}",
                        theremin.mouth,
                        if theremin.held { " (held)" } else { "" }
                    );
                }
                _ => {
                    let _ = writeln!(out, "theremin silent");
                }
            }
        }
        if let Some(chorale) = &self.chorale {
            let part = chorale.part.as_deref().unwrap_or("listening");
            let _ = writeln!(
                out,
                "chorale {part}, {} {} in the choir",
                chorale.voices,
                if chorale.voices == 1 { "duck" } else { "ducks" }
            );
        }
        if !self.skills.is_empty() {
            let _ = writeln!(out, "skills {}", self.skills.join(" "));
        }
        out
    }
}

/// The guard a fresh connection uses. Kept here so the CLI and the MCP server cannot drift
/// apart on what "safe" means.
pub fn default_guard() -> Guard {
    Guard::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_is_never_implied() {
        // A `Pose` on its own is meaningless; the constant exists so callers have to name it.
        assert_eq!(FRAME_ODOM, "odom");
    }
}
