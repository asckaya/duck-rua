use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::duck::Duck;
use crate::guard::Stop;
use crate::voice::Capability;
use duck_ipc_proto::MoveParams;

pub const FRAME_ODOM: &str = "odom";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub yaw: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Driving {
    pub source: Option<String>,
    pub pad: bool,
    pub limited_by: Vec<String>,
    pub autonomous: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Attitude {
    pub pitch_deg: f64,
    pub roll_deg: f64,
    pub yaw_rate: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoopHealth {
    pub target_hz: f64,
    pub achieved_hz: Option<f64>,
    pub missed: u64,
    pub last_tick_age_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImuHealth {
    pub ready: bool,
    pub stale_blocks: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Motors {
    pub max_c: f64,
    pub hottest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Life {
    pub boots: u64,
    pub falls: u64,
    pub distance_m: f64,
    pub powered_s: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadButton {
    pub button: String,
    pub skill: String,
    pub overridden: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pad {
    pub buttons: Vec<PadButton>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hearing {
    pub petting: bool,
    pub noises: u64,
    pub voices: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Soccer {
    pub phase: String,
    pub camera: String,
    pub target_m: Option<[f64; 2]>,
    pub armed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Theremin {
    pub note_hz: Option<f64>,
    pub hand_m: Option<f64>,
    pub mouth: f64,
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chorale {
    pub listening: bool,
    pub part: Option<String>,
    pub voices: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub ok: bool,
    pub why: Option<String>,
    pub hint: Option<String>,
}

fn flag(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "?",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Observation {
    pub t: f64,
    pub frame_age_ms: Option<u64>,
    pub frame: String,
    pub pose: Pose,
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
    pub change_error: Option<String>,
    pub slot_errors: Vec<String>,
    pub driving: Driving,
    pub skills: Arc<Vec<String>>,
    pub voice: Capability,
    pub gate: Gate,
    pub front_m: Option<f64>,
    pub attitude: Option<Attitude>,
    pub imu: Option<ImuHealth>,
    pub loop_health: LoopHealth,
    pub motors: Option<Motors>,
    pub head: Vec<f64>,
    pub head_joints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_grid: Option<duck_ipc_proto::MapGridResult>,
    pub hearing: Option<Hearing>,
    pub impacts: Vec<String>,
    pub life: Option<Life>,
    pub soccer: Option<Soccer>,
    pub theremin: Option<Theremin>,
    pub chorale: Option<Chorale>,
    pub pad: Option<Pad>,
}

/// The four head angles in `[neck_pitch, head_pitch, head_yaw, head_roll]` order.
///
/// `RobotState::head` is the policy's head *command*: a daemon with no policy driving
/// reports zeros there while the servos are wherever they were left. The measurement is in
/// `joints`, and `joint_names` says which index is which. Falls back to `head` whole when
/// the four joints cannot all be placed, rather than mixing one source into the other.
pub fn head_angles(state: &duck_ipc_proto::RobotState, model: &duck_ipc_proto::ModelResult) -> [f64; 4] {
    measured_head(&state.head, &state.joints, &model.joint_names).unwrap_or(state.head)
}

fn measured_head(head: &[f64; 4], joints: &[f64], joint_names: &[String]) -> Option<[f64; 4]> {
    let mut angles = *head;
    let mut placed = 0;
    for (index, name) in joint_names.iter().enumerate() {
        let Some(slot) = head_slot(name) else { continue };
        angles[slot] = *joints.get(index)?;
        placed += 1;
    }
    (placed == 4).then_some(angles)
}

fn head_slot(name: &str) -> Option<usize> {
    Some(match name {
        "neck_pitch" => 0,
        "head_pitch" => 1,
        "head_yaw" => 2,
        "head_roll" => 3,
        _ => return None,
    })
}

impl Observation {
    pub fn gather(duck: &Duck, voice: Capability) -> Option<Self> {
        let state = duck.state()?;
        let policies = duck.policies();
        let health = duck.health();

        let probe = MoveParams { vx: 0.1, vy: 0.0, vyaw: 0.0 };
        let age = duck.frame_age();
        let stale = duck.is_closed() || age.is_some_and(|age| age > duck.guard().telemetry_stale);
        let model = duck.model();
        let vetbook = duck.vetbook();
        let front_m = if stale { None } else { duck.front_m(&state) };
        let verdict =
            if stale { Some(Stop::NoTelemetry) } else { duck.guard().check(&duck.facts_for(&state, front_m), probe) };
        let attitude = state.imu.as_ref().map(|imu| {
            let [w, x, y, z] = imu.quat;
            let pitch = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
            let roll = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
            Attitude { pitch_deg: pitch.to_degrees(), roll_deg: roll.to_degrees(), yaw_rate: imu.gyro[2] }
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
        let head_joints = model.as_ref().map(|model| model.head_joints.clone()).unwrap_or_default();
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
            pose: Pose { x: state.odom.position[0], y: state.odom.position[1], yaw: state.odom.yaw },
            trunk_height_m: state.odom.position[2],
            volts: health.as_ref().and_then(|h| h.battery.as_ref()).map(|b| b.volts),
            percent: health.as_ref().and_then(|h| h.battery.as_ref()).map(|b| b.percent),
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
                        .filter_map(|slot| slot.error.as_ref().map(|error| format!("{}: {error}", slot.slot)))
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
            imu: health
                .as_ref()
                .and_then(|h| h.imu)
                .map(|imu| ImuHealth { ready: imu.ready, stale_blocks: imu.stale_blocks }),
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
                .map(|motors| Motors { max_c: motors.max_c, hottest: motors.hottest.clone() }),
            head: model.as_ref().map_or_else(|| state.head.to_vec(), |model| head_angles(&state, model).to_vec()),
            head_joints,
            map_grid: duck.map().and_then(|map| map.grid()).map(|grid| (*grid).clone()),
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

    pub fn where_line(&self) -> String {
        format!(
            "frame {}  x={:+.3} y={:+.3} yaw={:+.2} rad  (>0 yaw turns left)",
            self.frame, self.pose.x, self.pose.y, self.pose.yaw
        )
    }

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
            let achieved = loop_health.achieved_hz.map(|hz| format!("{hz:.1}")).unwrap_or_else(|| "?".to_owned());
            let age = loop_health.last_tick_age_ms.map(|ms| format!(", last tick {ms} ms ago")).unwrap_or_default();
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
                self.head.iter().map(|angle| format!("{angle:+.2}")).collect::<Vec<_>>().join(" ")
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
                if changed > 0 { format!("  ({changed} changed)") } else { String::new() }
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
        let clamped =
            if self.driving.limited_by.is_empty() { "nothing".to_owned() } else { self.driving.limited_by.join(",") };
        let _ = writeln!(
            out,
            "state  homed={} sitting={} mode={} enabled={}",
            flag(self.homed),
            flag(self.sitting),
            self.mode.as_deref().unwrap_or("?"),
            flag(self.enabled)
        );
        let _ = writeln!(
            out,
            "drive  source={} pad_held={} autonomous={} clamped_by={}",
            self.driving.source.as_deref().unwrap_or("-"),
            self.driving.pad,
            self.driving.autonomous,
            clamped
        );
        let voice = if self.voice.tts || self.voice.asr {
            format!("asr={} tts={}", self.voice.asr_backend, self.voice.tts_backend)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_measured_head_wins_over_the_policy_command() {
        let names: Vec<String> = ["left_hip_pitch", "neck_pitch", "head_pitch", "head_yaw", "head_roll", "mouth"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let joints = [0.1, 1.2, 0.2, -0.3, 0.4, 0.0];
        assert_eq!(measured_head(&[0.0; 4], &joints, &names), Some([1.2, 0.2, -0.3, 0.4]));
        // A frame that cannot place all four slots reports none, rather than a mix of the
        // measurement and a stale command.
        assert_eq!(measured_head(&[9.0; 4], &joints[..3], &names), None);
        assert_eq!(measured_head(&[9.0; 4], &joints, &[]), None);
    }

    #[test]
    fn the_frame_is_never_implied() {
        assert_eq!(FRAME_ODOM, "odom");
    }
}
