use std::time::Duration;

use duck_ipc_proto::{MoveParams, RobotState};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    Reached,
    Timeout,
    NotHomed,
    Disabled,
    Unknown,
    Fallen,
    Yielded,
    Taken,
    LowBattery,
    Blocked,
    Stalled,
    Diverging,
    Preempted,
    NoTelemetry,
}

impl Stop {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reached => "reached",
            Self::Timeout => "timeout",
            Self::NotHomed => "not_homed",
            Self::Disabled => "disabled",
            Self::Unknown => "unknown",
            Self::Fallen => "fallen",
            Self::Yielded => "yielded",
            Self::Taken => "taken",
            Self::LowBattery => "low_battery",
            Self::Blocked => "blocked",
            Self::Stalled => "stalled",
            Self::Diverging => "diverging",
            Self::Preempted => "preempted",
            Self::NoTelemetry => "no_telemetry",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Reached => "Arrived. Continue with the next step.",
            Self::Timeout => "Did not arrive in time. Try a nearer target, or observe first.",
            Self::NotHomed => {
                "The policy is not driving yet: either it is still rising after a load, or nothing \
                 has started it. Wait a second; if it stays not homed, `settle wake` starts it."
            }
            Self::Disabled => {
                "Policies are switched off in this robot's configuration, so nothing will drive it.\
                 `settle wake` powers it and parks it at home, but walking needs `[policy] enabled` \
                 in robotd.toml and a reboot."
            }
            Self::Unknown => "robotd has not answered what policy it is running. Wait a second and observe again.",
            Self::Fallen => "The duck fell over. Do not command motion; wait for it to stand up.",
            Self::Yielded => {
                "A person has the controller. `autod` takes the robot back about a second after the pad goes quiet; until then, observe or talk, and do not retry the motion."
            }
            Self::Taken => {
                "The duck is running its own behaviour, or another program is driving it. Do not fight it: say so, or wait until nobody else has the wheels."
            }
            Self::LowBattery => "Battery is below the floor. Only observe, talk and sounds.",
            Self::Blocked => "Something is right in front. Back up or turn before going forward.",
            Self::Stalled => {
                "The duck was commanded but did not move. Check that the target is reachable and the gait is engaged, that no posture offset is being held (`posture` with `active: false` clears it), then observe before retrying."
            }
            Self::Diverging => "The duck is getting further from the target. Stop, observe, and pick a nearer point.",
            Self::Preempted => {
                "Someone took the wheels while this motion was running: a person on the pad, or a newer request. The duck is not yours right now."
            }
            Self::NoTelemetry => "The robot stopped reporting state. Tell the user; do not retry in a loop.",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Guard {
    pub battery_floor_v: f64,
    pub front_stop_m: Option<f64>,
    pub band: crate::depth::Band,
    pub yield_to_pad: bool,
    pub yield_to_others: bool,
    pub pad_handback: Duration,
    pub homing_grace: Duration,
    pub telemetry_stale: Duration,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            battery_floor_v: 6.9,
            front_stop_m: Some(0.25),
            band: crate::depth::Band::FRONT,
            yield_to_pad: true,
            yield_to_others: true,
            pad_handback: Duration::from_millis(1500),
            homing_grace: Duration::from_secs(6),
            telemetry_stale: Duration::from_millis(500),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    pub state: &'a RobotState,
    pub homed: Option<bool>,
    pub enabled: Option<bool>,
    pub pack_volts: Option<f64>,
    pub front_m: Option<f64>,
    pub pad_holding: bool,
    pub pad_released: Option<Duration>,
    pub autonomous: bool,
    pub other_driver: bool,
}

impl<'a> Facts<'a> {
    pub fn new(state: &'a RobotState) -> Self {
        Self {
            state,
            homed: None,
            enabled: None,
            pack_volts: None,
            front_m: None,
            pad_holding: false,
            pad_released: None,
            autonomous: false,
            other_driver: false,
        }
    }
}

impl Guard {
    pub fn check(&self, facts: &Facts<'_>, cmd: MoveParams) -> Option<Stop> {
        if facts.state.safety.fallen {
            return Some(Stop::Fallen);
        }
        if self.yield_to_pad {
            if facts.pad_holding {
                return Some(Stop::Yielded);
            }
            if let Some(ago) = facts.pad_released
                && ago < self.pad_handback
            {
                return Some(Stop::Yielded);
            }
        }
        if self.yield_to_others && facts.autonomous {
            return Some(Stop::Taken);
        }
        if self.yield_to_others && facts.other_driver {
            return Some(Stop::Taken);
        }
        if facts.enabled == Some(false) {
            return Some(Stop::Disabled);
        }
        match facts.homed {
            Some(true) => {}
            Some(false) => return Some(Stop::NotHomed),
            None => return Some(Stop::Unknown),
        }
        if let Some(volts) = facts.pack_volts
            && volts < self.battery_floor_v
        {
            return Some(Stop::LowBattery);
        }
        if cmd.vx > 0.0
            && let (Some(front), Some(limit)) = (facts.front_m, self.front_stop_m)
            && front < limit
        {
            return Some(Stop::Blocked);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> RobotState {
        serde_json::from_value(serde_json::json!({
            "t": 1.0,
            "move": { "requested": [0.0, 0.0, 0.0], "applied": [0.0, 0.0, 0.0],
                      "source": null, "limited_by": [] },
            "head": [0.0, 0.0, 0.0, 0.0],
            "policy": "walk",
            "safety": { "fallen": false, "limp": false, "gravity": [0.0, 0.0, -1.0],
                        "gain": null, "picked_up": false },
            "loop": { "hz": 50.0, "missed": 0 },
            "joints": [], "targets": [], "velocities": [], "currents_ma": [],
            "impact_guard": [],
            "odom": { "position": [0.0, 0.0, 0.0], "yaw": 0.0 },
            "theremin": null, "laser": null, "soccer": null, "chorale": null,
            "imu": null, "frames": null, "hearing": null,
            "autonomous": false,
            "t_ns": 0,
            "skeleton": []
        }))
        .expect("minimal state")
    }

    fn forward() -> MoveParams {
        MoveParams { vx: 0.15, vy: 0.0, vyaw: 0.0 }
    }

    #[test]
    fn a_clean_robot_passes() {
        let st = state();
        let facts = Facts { homed: Some(true), pack_volts: Some(7.6), ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), None);
    }

    #[test]
    fn fallen_outranks_everything() {
        let mut st = state();
        st.safety.fallen = true;
        let facts =
            Facts { homed: None, pack_volts: Some(5.0), pad_holding: true, front_m: Some(0.05), ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Fallen));
    }

    #[test]
    fn a_pad_in_hand_yields_before_it_complains() {
        let st = state();
        let facts = Facts { homed: Some(true), pad_holding: true, ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Yielded));
    }

    #[test]
    fn the_second_after_the_pad_lets_go_is_still_the_pads() {
        let st = state();
        let guard = Guard::default();
        let just = Facts { homed: Some(true), pad_released: Some(Duration::from_millis(200)), ..Facts::new(&st) };
        assert_eq!(guard.check(&just, forward()), Some(Stop::Yielded));

        let long_ago = Facts { homed: Some(true), pad_released: Some(Duration::from_secs(5)), ..Facts::new(&st) };
        assert_eq!(guard.check(&long_ago, forward()), None);
    }

    #[test]
    fn a_duck_running_its_own_program_is_not_ours_to_steer() {
        let state = state();
        let mut facts = Facts::new(&state);
        facts.homed = Some(true);
        facts.autonomous = true;

        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Taken));
    }

    #[test]
    fn another_clients_live_twist_is_not_ours_to_steer() {
        let state = state();
        let mut facts = Facts::new(&state);
        facts.homed = Some(true);
        facts.other_driver = true;

        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Taken));
    }

    #[test]
    fn a_fallen_duck_outranks_the_question_of_who_owns_the_wheels() {
        let mut state = state();
        state.safety.fallen = true;
        let mut facts = Facts::new(&state);
        facts.homed = Some(true);
        facts.autonomous = true;
        facts.pad_holding = true;

        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Fallen));
    }

    #[test]
    fn ownership_checks_can_be_turned_off_for_a_duck_with_one_driver() {
        let state = state();
        let mut facts = Facts::new(&state);
        facts.homed = Some(true);
        facts.autonomous = true;
        facts.other_driver = true;
        let guard = Guard { yield_to_others: false, ..Default::default() };

        assert_eq!(guard.check(&facts, forward()), None);
    }

    #[test]
    fn a_duck_nobody_has_touched_has_no_handback_to_wait_for() {
        let st = state();
        let facts = Facts { homed: Some(true), pad_released: None, ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), None);
    }

    #[test]
    fn unknown_homing_is_refused_but_not_called_a_rise() {
        let st = state();
        let facts = Facts { homed: None, ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Unknown));
    }

    #[test]
    fn a_daemon_saying_not_homed_is_not_homed() {
        let st = state();
        let facts = Facts { homed: Some(false), ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::NotHomed));
    }

    #[test]
    fn policies_switched_off_are_refused_as_such_not_as_a_rise() {
        let st = state();
        let facts = Facts { homed: Some(false), enabled: Some(false), ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Disabled));
    }

    #[test]
    fn a_person_on_the_pad_outranks_policies_being_off() {
        let st = state();
        let facts = Facts { homed: Some(false), enabled: Some(false), pad_holding: true, ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), Some(Stop::Yielded));
    }

    #[test]
    fn an_unanswered_policy_question_is_not_policies_off() {
        let st = state();
        let facts = Facts { homed: Some(true), enabled: None, ..Facts::new(&st) };
        assert_eq!(Guard::default().check(&facts, forward()), None);
    }

    #[test]
    fn the_front_beam_only_stops_forward() {
        let st = state();
        let guard = Guard { front_stop_m: Some(0.25), ..Guard::default() };
        let facts = Facts { homed: Some(true), front_m: Some(0.10), ..Facts::new(&st) };
        assert_eq!(guard.check(&facts, forward()), Some(Stop::Blocked));

        let backwards = MoveParams { vx: -0.15, ..MoveParams::default() };
        assert_eq!(guard.check(&facts, backwards), None);
    }

    #[test]
    fn an_unmeasured_front_is_not_a_clear_front() {
        let st = state();
        let guard = Guard { front_stop_m: Some(0.25), ..Guard::default() };
        let facts = Facts { homed: Some(true), front_m: None, ..Facts::new(&st) };
        assert_eq!(guard.check(&facts, forward()), None);
    }

    #[test]
    fn battery_is_judged_only_when_known() {
        let st = state();
        let guard = Guard::default();
        let unknown = Facts { homed: Some(true), pack_volts: None, ..Facts::new(&st) };
        assert_eq!(guard.check(&unknown, forward()), None, "absent is not zero");

        let flat = Facts { pack_volts: Some(6.5), ..unknown };
        assert_eq!(guard.check(&flat, forward()), Some(Stop::LowBattery));
    }
}
