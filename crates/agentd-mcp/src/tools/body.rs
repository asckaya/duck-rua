use serde::Deserialize;

use super::{ActArgs, Output, Tools, WaitArgs, told};

impl Tools {
    // ── the body, when it is not walking ─────────────────────────────────────

    /// Run a one-shot skill, which must be one this duck actually has.
    pub async fn act(&self, args: ActArgs) -> Output {
        self.warm().await;
        let skills = self.duck.skills();
        if skills.is_empty() {
            return Output::fail(
                "the daemon has not published its skill list yet; observe again in a moment",
            );
        }
        if !skills.iter().any(|known| known == &args.skill) {
            // Named, not vague: the whole point of reading the list at runtime is that a stale
            // name can be answered with the real one instead of a shrug.
            return Output::fail(format!(
                "no skill `{}` on this duck. It has: {}",
                args.skill,
                skills.join(", ")
            ));
        }

        match self.duck.do_skill(&args.skill).await {
            Ok(value) => {
                let detail = value
                    .get("duration_ms")
                    .and_then(serde_json::Value::as_f64)
                    .map(|ms| format!(" ({:.1} s)", ms / 1000.0))
                    .unwrap_or_default();
                Output::ok(format!("ran `{}`{detail}", args.skill))
            }
            Err(error) => Output::fail(format!("`{}` was refused: {error}", args.skill)),
        }
    }

    /// Start a motion and collect it — the shape every caller that has nobody to talk to wants.
    ///
    /// The budget is the motion's own: this waits for the thing it asked for, not for a guess
    /// about how long it should take.
    pub async fn settle(&self, started: Output) -> Output {
        let Some(job) = started.job else {
            return started;
        };
        if !self.jobs.contains(job).await {
            return Output::fail(format!(
                "job {job} vanished before it could be collected: the table keeps the last few \
                 jobs, and this one is no longer one of them"
            ));
        }
        self.wait(WaitArgs {
            job: Some(job),
            timeout_s: Some(125.0),
        })
        .await
    }

    /// Pose, power, or slack. The one verb that changes what the duck *is*, not where it goes.
    pub async fn settle_body(&self, args: SettleArgs) -> Output {
        self.warm().await;
        let outcome = match args.state.as_str() {
            "rest" => self.duck.rest().await.map_or_else(
                |error| Err(format!("could not rest: {error}")),
                |_| {
                    Ok(
                        "sitting down, then limp: the motors are off until `settle wake`"
                            .to_owned(),
                    )
                },
            ),
            "wake" => self.duck.init().await.map_or_else(
                |error| Err(format!("could not wake: {error}")),
                |_| Ok("standing up: powered, ramping to the home pose".to_owned()),
            ),
            "limp" => self.duck.relax().await.map_or_else(
                |error| Err(format!("could not cut power: {error}")),
                |_| Ok("power off: it will collapse if nothing is holding it".to_owned()),
            ),
            other => Err(format!(
                "no settle state `{other}`. The three are: rest (sit, then limp), wake (power up, home pose), limp (power off where it stands)"
            )),
        };
        match outcome {
            Ok(text) => Output::ok(text),
            Err(text) => Output::fail(text),
        }
    }

    /// One of the duck's own games, on or off.
    pub async fn play(&self, args: PlayArgs) -> Output {
        self.warm().await;
        let on = args.on.unwrap_or(true);
        let outcome = match args.game.as_str() {
            "soccer" => self.duck.soccer(on, on).await.map_or_else(
                |error| Err(format!("could not switch soccer: {error}")),
                |result| {
                    told(result.accepted, result.reason, || {
                        if on {
                            "soccer on — the duck is looking for the ball and will walk to it"
                                .to_owned()
                        } else {
                            "soccer off — the ball code stands down and the wheels are mine"
                                .to_owned()
                        }
                    })
                },
            ),
            "theremin" => self.duck.theremin(on).await.map_or_else(
                |error| Err(format!("could not switch the theremin: {error}")),
                |result| {
                    told(result.accepted, result.reason, || {
                        format!(
                            "theremin {} — hold a hand in front of the beak",
                            if on { "on" } else { "off" }
                        )
                    })
                },
            ),
            "chorale" => self.duck.chorale(on).await.map_or_else(
                |error| Err(format!("could not switch the chorale: {error}")),
                |result| {
                    told(result.accepted, result.reason, || {
                        format!(
                            "chorale {} — listening for other ducks",
                            if on { "on" } else { "off" }
                        )
                    })
                },
            ),
            other => Err(format!(
                "no game `{other}`. This duck's games are: soccer, theremin, chorale"
            )),
        };
        match outcome {
            Ok(text) => Output::ok(text),
            Err(text) => Output::fail(text),
        }
    }

    /// The beak and the lamp: the two things you can set continuously.
    pub async fn face(&self, args: FaceArgs) -> Output {
        if args.mouth.is_none() && args.light.is_none() {
            return Output::fail("`face` needs `mouth` (0..1) or `light` (true/false)");
        }
        self.warm().await;
        let mut said = Vec::new();
        if let Some(open) = args.mouth {
            if !(0.0..=1.0).contains(&open) {
                return Output::fail(format!(
                    "mouth `{open}` is off the scale: 0 is shut, 1 is wide"
                ));
            }
            match self.duck.mouth(open).await {
                Ok(_) => said.push(format!("mouth {open:.2}")),
                Err(error) => return Output::fail(format!("could not move the beak: {error}")),
            }
        }
        if let Some(on) = args.light {
            let params = duck_ipc_proto::FlashlightParams {
                on,
                toggle: false,
                color: duck_ipc_proto::FlashlightColor::White,
                brightness: None,
            };
            match self.duck.flashlight(params).await {
                Ok(_) => said.push(format!("light {}", if on { "on" } else { "off" })),
                Err(error) => {
                    return Output::fail(format!("this duck has no lamp to switch: {error}"));
                }
            }
        }
        Output::ok(said.join(", "))
    }

    /// Lean, crouch or sway: an offset held on top of whatever is walking.
    pub async fn posture(&self, args: PostureArgs) -> Output {
        let clearing = args.active == Some(false);
        let (z, roll, pitch) = (
            args.z.unwrap_or(0.0),
            args.roll.unwrap_or(0.0),
            args.pitch.unwrap_or(0.0),
        );
        if clearing && (args.z.is_some() || args.roll.is_some() || args.pitch.is_some()) {
            return Output::fail(
                "`posture` cannot both clear and lean: drop the offsets, or drop `active: false`",
            );
        }
        if !clearing && args.z.is_none() && args.roll.is_none() && args.pitch.is_none() {
            return Output::fail(
                "`posture` needs `z` (metres, negative lowers), `roll` or `pitch` (radians), or `active: false` to clear",
            );
        }
        self.warm().await;
        let params = duck_ipc_proto::PoseParams {
            z,
            roll,
            pitch,
            active: !clearing,
        };
        match self.duck.pose(params).await {
            Ok(_) if clearing => Output::ok("back to neutral: the offset is gone".to_owned()),
            Ok(_) => Output::ok(format!(
                "holding z {z:+.3} m, roll {roll:+.2} rad, pitch {pitch:+.2} rad — standing pose, so it will not walk until `posture` is cleared"
            )),
            Err(error) => Output::fail(format!("could not set the posture: {error}")),
        }
    }

    /// Walk or roll. The law follows the mode, so this changes how `step` and `goto` drive.
    pub async fn drive_mode(&self, args: ModeArgs) -> Output {
        self.warm().await;
        // Wheels are a capability, not a preference: a duck that has them advertises
        // `roller_spin` / `roller_stand`, and a duck that does not will accept the name and then
        // fall over the moment the controller changes under it. Measured in the simulator, which
        // has no rollers: `mode roller` followed by a 0.3 m step ended `fallen` in 0.85 s.
        if args.mode == "roller"
            && !self
                .duck
                .skills()
                .iter()
                .any(|skill| skill.starts_with("roller"))
        {
            let skills = self.duck.skills();
            return Output::fail(format!(
                "this duck has no roller: none of its skills mention one ({}). `walk` is the only mode it has",
                if skills.is_empty() {
                    "no skills reported".to_owned()
                } else {
                    skills.join(", ")
                }
            ));
        }
        match self.duck.set_mode(&args.mode).await {
            Ok(result) => {
                // A daemon that echoes nothing still accepted the name; report what was asked
                // for rather than an empty one.
                let result_mode = if result.mode.is_empty() {
                    args.mode.clone()
                } else {
                    result.mode.clone()
                };
                // Only the two modes this build has a law for get a claim about the law. A
                // daemon that accepts a third name is believed, not interpreted.
                let what = match result_mode.as_str() {
                    "roller" => "wheels: no gait dead band, and no sideways",
                    "walk" => "legs: the gait everything else is measured on",
                    _ => "the daemon took the name; this build drives it with the walking law",
                };
                Output::ok(format!("mode {result_mode} — {what}"))
            }
            Err(error) => Output::fail(format!("this duck would not change mode: {error}")),
        }
    }

    /// Hand the body to `autod`, or take it back.
    pub async fn autonomy(&self, args: AutonomyArgs) -> Output {
        self.warm().await;
        match self.duck.autonomous(args.on).await {
            Ok(result) => told(result.accepted, result.reason, || {
                if args.on {
                    "the duck's own program has the body: anything asked for now yields".to_owned()
                } else {
                    "the body is mine again: `autod` stands down".to_owned()
                }
            })
            .map_or_else(Output::fail, Output::ok),
            Err(error) => Output::fail(format!("could not hand over: {error}")),
        }
    }
}

// ── arguments ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SettleArgs {
    /// rest, wake, or limp.
    pub state: String,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PlayArgs {
    /// soccer, theremin, or chorale.
    pub game: String,
    /// True switches the game on, false off. Omitted means on.
    pub on: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FaceArgs {
    /// How open the beak is, 0 (shut) to 1 (wide). Omitted leaves it alone.
    pub mouth: Option<f64>,
    /// The lamp on the head: true lights it, false puts it out. Omitted leaves it alone.
    pub light: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PostureArgs {
    /// Squat in metres: negative lowers the body, positive lifts it. Omitted leaves it alone.
    pub z: Option<f64>,
    /// Roll in radians, positive leaning left. Omitted leaves it alone.
    pub roll: Option<f64>,
    /// Pitch in radians, positive leaning further forward. Omitted leaves it alone.
    pub pitch: Option<f64>,
    /// False clears every offset at once. Omitted means "hold what was asked for".
    pub active: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ModeArgs {
    /// walk or roller.
    pub mode: String,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AutonomyArgs {
    /// True hands the body to the duck's own program, false takes it back.
    pub on: bool,
}
