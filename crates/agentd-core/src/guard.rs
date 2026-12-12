//! The stop reasons, and the gate that produces them.
//!
//! Every one of these is a thing the model can *act on*: the reason is an enum, not a log line,
//! and each carries a [`Stop::hint`] written for a language model rather than for a human
//! reading `journalctl`. "Failed" is not a usable answer; "the robot is not homed, retry in a
//! second" is.

use std::time::Duration;

use duck_ipc_proto::{MoveParams, RobotState};
use serde::{Deserialize, Serialize};

/// Why a motion ended. `Reached` is a member on purpose: the caller asked "did it get there",
/// and a separate success channel would let the two disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// Arrived inside tolerance.
    Reached,
    /// Ran out of its own budget.
    Timeout,
    /// `robot.do`-style intents are refused until the policy reports itself homed.
    NotHomed,
    /// Policies are switched off on this robot (`[policy] enabled = false`): there is no gait to
    /// engage, and waiting for one is waiting for something that will not happen.
    Disabled,
    /// `robot.policies` has not answered yet, so nobody knows whether it is homed. Fails closed
    /// like [`Stop::NotHomed`], but says something different: not "it is getting up", just
    /// "ask again in a second". Conflating the two told a model to wait out a rise that had
    /// never been commanded.
    Unknown,
    /// On its side. `autod` may be picking it up right now.
    Fallen,
    /// Somebody has the pad, or has just put it down. Yield silently — not an error.
    Yielded,
    /// The duck is on its own program (`autonomous` is on) or another client is holding the
    /// wheels. Not a fault: `robotd` is last-writer-wins, so stepping in here would be the
    /// third process steering one robot.
    Taken,
    /// Below the configured floor. Not a fault, and not the model's to argue with.
    LowBattery,
    /// Something is in front of the beak.
    Blocked,
    /// The gait is commanded but the duck is not moving.
    ///
    /// The hedgehog case this exists for: a twist below the gait's dead band keeps the policy
    /// standing, so a loop that only watches the clock spends twenty seconds walking on the spot.
    /// Four ticks of no progress is a fact about the duck, not about the plan.
    Stalled,
    /// Getting further away, tick after tick.
    ///
    /// Either the target is wrong or the controller is: both are worth stopping for, because the
    /// alternative is driving away from the goal while reporting progress through the timer.
    Diverging,
    /// Somebody else took the wheels while this motion held them.
    ///
    /// Distinct from [`Stop::Taken`], which refuses to start: this one *was* driving and has to
    /// let go. The lease is how a person's stick, or a newer job, outranks an older one.
    Preempted,
    /// No `robot.state` for longer than the stale budget: the link is there but the robot is
    /// not answering. Distinct from `Timeout` because retrying a dead link forever is wrong.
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

    /// What to do next, phrased for whoever reads this — the model first.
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
            Self::Unknown => {
                "robotd has not answered what policy it is running. Wait a second and observe again."
            }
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
            Self::Diverging => {
                "The duck is getting further from the target. Stop, observe, and pick a nearer point."
            }
            Self::Preempted => {
                "Someone took the wheels while this motion was running: a person on the pad, or a newer request. The duck is not yours right now."
            }
            Self::NoTelemetry => {
                "The robot stopped reporting state. Tell the user; do not retry in a loop."
            }
        }
    }
}

/// Thresholds for the gate. Defaults are bench values; the real floor is measured per duck.
#[derive(Debug, Clone, Copy)]
pub struct Guard {
    /// Below this pack voltage, motion is refused. `robotd` reports the pack, never judges it.
    pub battery_floor_v: f64,
    /// Stop closing on anything nearer than this, metres. `None` disables the check.
    ///
    /// The distance comes from the head's depth sensor, turned into trunk-frame metres by
    /// [`crate::depth::front_m`]; without a sensor the fact is `None` and the check cannot fire.
    /// "Not measured" is never reported as "clear".
    pub front_stop_m: Option<f64>,
    /// Which rays count as "in front", and how much closer than the floor a reading must be to
    /// be an obstacle rather than the ground the duck walks on.
    pub band: crate::depth::Band,
    /// Yield to a hand-held pad.
    pub yield_to_pad: bool,
    /// Yield to `autod` and to any other client holding the slot.
    ///
    /// `robotd` is last-writer-wins: whoever sent the last twist owns the wheels until its
    /// 500 ms deadman expires. On a real duck `autod` runs as a service and sends intents
    /// whenever it decides to (see `docs/design/autonomous.md`), so a motion loop that only
    /// watches the pad takes the wheel mid-behaviour and the two send alternate twists at
    /// 50 Hz. Refusing is not politeness, it is the only way two drivers can share one duck.
    pub yield_to_others: bool,
    /// Keep yielding this long after the pad last drove.
    ///
    /// Two halves, both from `docs/design/autonomous.md` §3: `padd` disengages by sending one zero
    /// twist and going quiet, so its slot stays *fresh* for `robotd`'s deadman (500 ms by default)
    /// after that; then `autod` "takes back over 1 s after the pad's twist goes stale". Measured
    /// from the pad's last frame that is 500 ms + 1 s, which is what this default is. Grabbing the
    /// robot in that window means two agent processes taking turns steering one duck.
    pub pad_handback: Duration,
    /// How long a duck that is still getting up is given before a motion is refused.
    ///
    /// `robotd` reports `homed: false` for as long as a policy takes to lift the trunk, and a
    /// tool call that lands in that window is not a request to walk a duck that cannot — it is a
    /// request arriving three seconds early. `autod` budgets six seconds for a rise it started
    /// itself, so a motion waits the same before it says `NotHomed`.
    pub homing_grace: Duration,
    /// No state frame for this long means the link is up but the robot is gone.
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

/// Everything the gate needs, gathered by the caller so the gate itself stays a pure function.
///
/// Pure on purpose: the six rules are the safety story, and they are testable without a robot,
/// a socket or a clock.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    pub state: &'a RobotState,
    /// `Some(true)` only when `robot.policies` said so. `None` is "not asked yet", not "homed".
    pub homed: Option<bool>,
    /// `robot.policies`'s `enabled`: whether policies are loaded at all. `None` until the daemon
    /// answers, which is not "off".
    pub enabled: Option<bool>,
    /// Pack voltage, if `robot.health` has answered once.
    pub pack_volts: Option<f64>,
    /// Nearest thing in front, metres. `None` when nothing measured it.
    pub front_m: Option<f64>,
    /// Somebody is driving with the pad — not merely "the pad is connected".
    pub pad_holding: bool,
    /// How long ago the pad last drove, if it ever has. `None` means it never did, which is not
    /// the same as "it just stopped": a duck nobody has ever touched has no handback to wait for.
    pub pad_released: Option<Duration>,
    /// `RobotState::autonomous`: the duck is obeying `autod` rather than a remote.
    pub autonomous: bool,
    /// A live twist in the slot from someone who is neither us nor the pad.
    ///
    /// Computed by [`crate::duck::Duck::facts_for`], because only the client knows its own name:
    /// the gate itself must stay independent of who is calling it.
    pub other_driver: bool,
}

impl<'a> Facts<'a> {
    /// Everything the gate needs that one state frame cannot tell you is left unset — and
    /// unset is not "fine", it is "not checked", which each rule spells out.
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
    /// `Some(reason)` means: do not send `cmd`, stop, and report this.
    ///
    /// Order is the safety order, not a preference. Being fallen outranks being unhomed (a
    /// fallen robot that is also unhomed should not be commanded to stand by us either way),
    /// and the pad outranks everything after it because a person is physically present.
    pub fn check(&self, facts: &Facts<'_>, cmd: MoveParams) -> Option<Stop> {
        if facts.state.safety.fallen {
            return Some(Stop::Fallen);
        }
        if self.yield_to_pad {
            if facts.pad_holding {
                return Some(Stop::Yielded);
            }
            // The second half of the handback: the pad has stopped, `autod` has not taken over
            // yet. Yielding here is what keeps us from being the third client in a two-client
            // handshake.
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
        // Before the homed test: a robot with no policies at all is not "rising", and the
        // `not_homed` hint would send the model off to wait for something that never starts.
        if facts.enabled == Some(false) {
            return Some(Stop::Disabled);
        }
        match facts.homed {
            Some(true) => {}
            Some(false) => return Some(Stop::NotHomed),
            // The daemon has not answered `robot.policies` yet. Refuse — but do not claim it is
            // rising when nobody said it was.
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
        // The fake in `agentd-test-support` is the full one; this is only enough shape for the
        // gate, and deliberately hand-built so a proto change that breaks the gate is a
        // compile error here rather than a silent test that stopped asserting.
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
        MoveParams {
            vx: 0.15,
            vy: 0.0,
            vyaw: 0.0,
        }
    }

    #[test]
    fn a_clean_robot_passes() {
        let st = state();
        let facts = Facts {
            homed: Some(true),
            pack_volts: Some(7.6),
            ..Facts::new(&st)
        };
        assert_eq!(Guard::default().check(&facts, forward()), None);
    }

    #[test]
    fn fallen_outranks_everything() {
        let mut st = state();
        st.safety.fallen = true;
        let facts = Facts {
            homed: None,
            pack_volts: Some(5.0),
            pad_holding: true,
            front_m: Some(0.05),
            ..Facts::new(&st)
        };
        assert_eq!(
            Guard::default().check(&facts, forward()),
            Some(Stop::Fallen)
        );
    }

    #[test]
    fn a_pad_in_hand_yields_before_it_complains() {
        let st = state();
        let facts = Facts {
            homed: Some(true),
            pad_holding: true,
            ..Facts::new(&st)
        };
        assert_eq!(
            Guard::default().check(&facts, forward()),
            Some(Stop::Yielded)
        );
    }

    #[test]
    fn the_second_after_the_pad_lets_go_is_still_the_pads() {
        // `padd` disengages by sending one zero twist and going quiet; `autod` takes over a second
        // after that twist goes stale. In between, nobody owns the slot — and jumping in there
        // means two agent processes taking turns steering one duck.
        let st = state();
        let guard = Guard::default();
        let just = Facts {
            homed: Some(true),
            pad_released: Some(Duration::from_millis(200)),
            ..Facts::new(&st)
        };
        assert_eq!(guard.check(&just, forward()), Some(Stop::Yielded));

        let long_ago = Facts {
            homed: Some(true),
            pad_released: Some(Duration::from_secs(5)),
            ..Facts::new(&st)
        };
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
        // Being on the floor is a fact about physics; ownership is a fact about protocol. The
        // one that would hurt to get wrong is the first.
        let mut state = state();
        state.safety.fallen = true;
        let mut facts = Facts::new(&state);
        facts.homed = Some(true);
        facts.autonomous = true;
        facts.pad_holding = true;

        assert_eq!(
            Guard::default().check(&facts, forward()),
            Some(Stop::Fallen)
        );
    }

    #[test]
    fn ownership_checks_can_be_turned_off_for_a_duck_with_one_driver() {
        let state = state();
        let mut facts = Facts::new(&state);
        facts.homed = Some(true);
        facts.autonomous = true;
        facts.other_driver = true;
        let guard = Guard {
            yield_to_others: false,
            ..Default::default()
        };

        assert_eq!(guard.check(&facts, forward()), None);
    }

    #[test]
    fn a_duck_nobody_has_touched_has_no_handback_to_wait_for() {
        // `pad_released: None` is "the pad never drove", which must not read as "it let go a
        // moment ago" — that would refuse every command on a duck with no pad paired at all.
        let st = state();
        let facts = Facts {
            homed: Some(true),
            pad_released: None,
            ..Facts::new(&st)
        };
        assert_eq!(Guard::default().check(&facts, forward()), None);
    }

    #[test]
    fn unknown_homing_is_refused_but_not_called_a_rise() {
        // `robot.policies` has not answered. Failing closed is right; claiming the duck is in the
        // middle of standing up is not — and a model that reads "wait for the rise" will wait for
        // something that was never commanded.
        let st = state();
        let facts = Facts {
            homed: None,
            ..Facts::new(&st)
        };
        assert_eq!(
            Guard::default().check(&facts, forward()),
            Some(Stop::Unknown)
        );
    }

    #[test]
    fn a_daemon_saying_not_homed_is_not_homed() {
        let st = state();
        let facts = Facts {
            homed: Some(false),
            ..Facts::new(&st)
        };
        assert_eq!(
            Guard::default().check(&facts, forward()),
            Some(Stop::NotHomed)
        );
    }

    #[test]
    fn policies_switched_off_are_refused_as_such_not_as_a_rise() {
        // `[policy] enabled = false` is a bench configuration, not a robot mid-rise. The two
        // need different sentences: one says wait, the other says there is nothing to wait for.
        let st = state();
        let facts = Facts {
            homed: Some(false),
            enabled: Some(false),
            ..Facts::new(&st)
        };
        assert_eq!(
            Guard::default().check(&facts, forward()),
            Some(Stop::Disabled)
        );
    }

    #[test]
    fn a_person_on_the_pad_outranks_policies_being_off() {
        let st = state();
        let facts = Facts {
            homed: Some(false),
            enabled: Some(false),
            pad_holding: true,
            ..Facts::new(&st)
        };
        assert_eq!(
            Guard::default().check(&facts, forward()),
            Some(Stop::Yielded)
        );
    }

    #[test]
    fn an_unanswered_policy_question_is_not_policies_off() {
        let st = state();
        let facts = Facts {
            homed: Some(true),
            enabled: None,
            ..Facts::new(&st)
        };
        assert_eq!(Guard::default().check(&facts, forward()), None);
    }

    #[test]
    fn the_front_beam_only_stops_forward() {
        let st = state();
        let guard = Guard {
            front_stop_m: Some(0.25),
            ..Guard::default()
        };
        let facts = Facts {
            homed: Some(true),
            front_m: Some(0.10),
            ..Facts::new(&st)
        };
        assert_eq!(guard.check(&facts, forward()), Some(Stop::Blocked));

        let backwards = MoveParams {
            vx: -0.15,
            ..MoveParams::default()
        };
        assert_eq!(guard.check(&facts, backwards), None);
    }

    #[test]
    fn an_unmeasured_front_is_not_a_clear_front() {
        let st = state();
        let guard = Guard {
            front_stop_m: Some(0.25),
            ..Guard::default()
        };
        let facts = Facts {
            homed: Some(true),
            front_m: None,
            ..Facts::new(&st)
        };
        // No depth is reported as "not my call", which is `None` — the tool result says
        // `tof: null` so a caller can tell the difference. The point of this test is that the
        // behaviour is chosen, not accidental.
        assert_eq!(guard.check(&facts, forward()), None);
    }

    #[test]
    fn battery_is_judged_only_when_known() {
        let st = state();
        let guard = Guard::default();
        let unknown = Facts {
            homed: Some(true),
            pack_volts: None,
            ..Facts::new(&st)
        };
        assert_eq!(guard.check(&unknown, forward()), None, "absent is not zero");

        let flat = Facts {
            pack_volts: Some(6.5),
            ..unknown
        };
        assert_eq!(guard.check(&flat, forward()), Some(Stop::LowBattery));
    }
}
