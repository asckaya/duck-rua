use duck_ipc_proto::{ChoralePieces, FlashlightColor, FlashlightParams};
use serde::Deserialize;

use super::{ActArgs, Output, Tools, WaitArgs, told};

impl Tools {
    // ── the body, when it is not walking ─────────────────────────────────────

    pub async fn act(&self, args: ActArgs) -> Output {
        self.warm().await;
        let skills = self.duck.skills();
        if skills.is_empty() {
            return Output::fail(
                "the daemon has not published its skill list yet; observe again in a moment",
            );
        }
        if !skills.iter().any(|known| known == &args.skill) {
            return Output::fail(format!(
                "no skill `{}` on this duck. It has: {}",
                args.skill,
                skills.join(", ")
            ));
        }
        if let Some(command) = args.command
            && !command.iter().all(|value| value.is_finite())
        {
            return Output::fail(format!(
                "command {command:?} is not finite; the three numbers are metres and radians"
            ));
        }

        let aimed = args
            .command
            .map(|[x, y, z]| format!(" at {x:+.3}, {y:+.3}, {z:+.3}"))
            .unwrap_or_default();
        match self.duck.do_skill(&args.skill, args.command).await {
            // A refusal is an answer, not a transport error: report it instead of "ran".
            Ok(result) => told(result.accepted, result.reason, || {
                format!("ran `{}`{aimed}", args.skill)
            })
            .map_or_else(Output::fail, Output::ok),
            Err(error) => Output::fail(format!("`{}` was refused: {error}", args.skill)),
        }
    }

    /// Start a motion and collect it.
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
            "wake" => self.raise().await,
            "limp" => self.duck.relax().await.map_or_else(
                |error| Err(format!("could not cut power: {error}")),
                |_| Ok("power off: it will collapse if nothing is holding it".to_owned()),
            ),
            "reboot" => self.duck.reboot_motors(Vec::new()).await.map_or_else(
                |error| Err(format!("could not reboot the servos: {error}")),
                |result| {
                    told(result.accepted, result.reason, || {
                        "every servo rebooted: torque is off, so `settle wake` stands it again"
                            .to_owned()
                    })
                },
            ),
            other => Err(format!(
                "no settle state `{other}`. The four are: rest (sit, then limp), wake (start the \
                 policy, powered and at home), limp (power off where it stands), reboot (restart \
                 every servo; it ends with torque off)"
            )),
        };
        match outcome {
            Ok(text) => Output::ok(text),
            Err(text) => Output::fail(text),
        }
    }

    /// `settle wake`: enable the policy, power to home, and end the seat if there is one.
    async fn raise(&self) -> Result<String, String> {
        let policies = self.duck.policies();
        if policies.as_ref().is_some_and(|policies| !policies.enabled) {
            self.duck
                .init()
                .await
                .map_err(|error| format!("could not wake: {error}"))?;
            return Ok(
                "powered and at the home pose — policies are switched off on this robot \
                 (`[policy] enabled`), so nothing will drive it"
                    .to_owned(),
            );
        }

        let started = self
            .duck
            .enable(true)
            .await
            .map_err(|error| format!("could not start the policy: {error}"))?;
        if !started.accepted {
            return Err(format!(
                "the duck would not start: {}",
                started
                    .reason
                    .unwrap_or_else(|| "it did not say why".to_owned())
            ));
        }
        self.duck.init().await.map_err(|error| {
            format!("the policy started, but the joints would not come up: {error}")
        })?;

        if policies.as_ref().and_then(|policies| policies.sitting) == Some(true) {
            let stood = self
                .duck
                .do_skill("sit_toggle", None)
                .await
                .map_err(|error| {
                    format!("the policy is driving, but standing it failed: {error}")
                })?;
            return told(stood.accepted, stood.reason, || {
                "the policy is driving, and it is standing up off the seat".to_owned()
            });
        }

        Ok("the policy is driving: the duck holds itself up, and a walk will move it".to_owned())
    }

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
            "laser" => self.duck.laser_track(on).await.map_or_else(
                |error| Err(format!("could not switch laser tracking: {error}")),
                |result| {
                    told(result.accepted, result.reason, || {
                        format!(
                            "laser tracking {} — point a dot on the floor in front of it",
                            if on { "on" } else { "off" }
                        )
                    })
                },
            ),
            "chorale" => match self.chorale_piece(args.piece.as_deref()).await {
                Ok(piece) => self.duck.chorale(on, piece).await.map_or_else(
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
                Err(error) => Err(error),
            },
            other => Err(format!(
                "no game `{other}`. This duck's games are: soccer, theremin, chorale, laser"
            )),
        };
        match outcome {
            Ok(text) => Output::ok(text),
            Err(text) => Output::fail(text),
        }
    }

    /// A piece name or id, resolved against what this duck can actually sing.
    async fn chorale_piece(&self, wanted: Option<&str>) -> Result<Option<u8>, String> {
        let Some(wanted) = wanted else {
            return Ok(None);
        };
        if let Ok(id) = wanted.parse::<u8>() {
            return Ok(Some(id));
        }
        let pieces: ChoralePieces = self
            .duck
            .chorale_pieces()
            .await
            .map_err(|error| format!("could not ask what this duck sings: {error}"))?;
        match pieces
            .pieces
            .iter()
            .find(|piece| piece.name.eq_ignore_ascii_case(wanted))
        {
            Some(piece) => Ok(Some(piece.piece)),
            None => Err(format!(
                "no piece `{wanted}`. This duck has: {}",
                pieces
                    .pieces
                    .iter()
                    .map(|piece| format!("{} ({})", piece.name, piece.piece))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    /// The beak and the lamp.
    pub async fn face(&self, args: FaceArgs) -> Output {
        if args.mouth.is_none()
            && args.light.is_none()
            && args.color.is_none()
            && args.brightness.is_none()
        {
            return Output::fail(
                "`face` needs `mouth` (0..1), `light` (true/false), `color`, or `brightness`",
            );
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

        if args.light.is_some() || args.color.is_some() || args.brightness.is_some() {
            let color = match args.color.as_deref() {
                None => FlashlightColor::White,
                Some(name) => match serde_json::from_value::<FlashlightColor>(name.into()) {
                    Ok(color) => color,
                    Err(_) => {
                        return Output::fail(format!(
                            "no lamp colour `{name}`. The seven are: white, red, green, blue, \
                             yellow, cyan, magenta"
                        ));
                    }
                },
            };
            if let Some(brightness) = args.brightness
                && !(0.0..=1.0).contains(&brightness)
            {
                return Output::fail(format!(
                    "brightness `{brightness}` is off the scale: 0 is dark, 1 is full"
                ));
            }
            // A colour or a brightness is a reason to light it; `light: false` still wins.
            let on = args.light.unwrap_or(true);
            let params = FlashlightParams {
                on,
                toggle: false,
                color,
                brightness: args.brightness,
            };
            match self.duck.flashlight(params).await {
                Ok(_) => said.push(format!(
                    "light {}{}{}",
                    if on { "on" } else { "off" },
                    args.color
                        .as_deref()
                        .map(|name| format!(" {name}"))
                        .unwrap_or_default(),
                    args.brightness
                        .map(|level| format!(" at {level:.2}"))
                        .unwrap_or_default()
                )),
                Err(error) => {
                    return Output::fail(format!("this duck has no lamp to switch: {error}"));
                }
            }
        }
        Output::ok(said.join(", "))
    }

    /// The speaker level: read it, or set it in percent.
    pub async fn volume(&self, args: VolumeArgs) -> Output {
        self.warm().await;
        match args.level {
            None => match self.duck.volume().await {
                Ok(result) => Output::ok(describe_volume(result.volume, result.applies)),
                Err(error) => Output::fail(format!("could not read the volume: {error}")),
            },
            Some(level) => {
                if level > 100 {
                    return Output::fail(format!(
                        "volume `{level}` is over 100, which is the codec's full level"
                    ));
                }
                match self.duck.set_volume(level).await {
                    Ok(result) => Output::ok(format!(
                        "{}{}",
                        describe_volume(result.volume, result.applies),
                        if level == 0 {
                            ", the speaker is muted"
                        } else {
                            ""
                        }
                    )),
                    Err(error) => Output::fail(format!("could not set the volume: {error}")),
                }
            }
        }
    }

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

    pub async fn drive_mode(&self, args: ModeArgs) -> Output {
        self.warm().await;
        // `roller` is a capability: a duck with wheels advertises `roller_*` skills. The
        // simulator accepts the name and falls over, so the skill list is the gate.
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
                let result_mode = if result.mode.is_empty() {
                    args.mode.clone()
                } else {
                    result.mode.clone()
                };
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

fn describe_volume(level: u8, applies: bool) -> String {
    if applies {
        format!("speaker at {level}%")
    } else {
        format!("speaker level stored as {level}%, but this board has no mixer to apply it")
    }
}

// ── arguments ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SettleArgs {
    /// rest, wake, limp, or reboot.
    pub state: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PlayArgs {
    /// soccer, theremin, chorale, or laser.
    pub game: String,
    /// True switches the game on, false off. Omitted means on.
    pub on: Option<bool>,
    /// The chorale piece to conduct, by name or id. Omitted lets the duck choose.
    pub piece: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FaceArgs {
    /// How open the beak is, 0 (shut) to 1 (wide). Omitted leaves it alone.
    pub mouth: Option<f64>,
    /// The lamp on the head. Omitted with a colour or brightness lights it; false puts it out.
    pub light: Option<bool>,
    /// white, red, green, blue, yellow, cyan, magenta.
    pub color: Option<String>,
    /// 0 to 1 of full brightness.
    pub brightness: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct VolumeArgs {
    /// Percent, 0 to 100. Omitted reads the level.
    pub level: Option<u8>,
}

#[derive(Debug, Clone, Default, Deserialize)]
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

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ModeArgs {
    /// walk or roller.
    pub mode: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AutonomyArgs {
    /// True hands the body to the duck's own program, false takes it back.
    pub on: bool,
}
