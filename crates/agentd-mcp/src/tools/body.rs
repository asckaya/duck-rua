use super::{ActArgs, Output, Tools, WaitArgs, args, told};
use duck_ipc_proto::{ChoralePieces, FlashlightColor, FlashlightParams};
impl Tools {
    pub async fn act(&self, args: ActArgs) -> Output {
        self.warm().await;
        let skills = self.duck.skills();
        if skills.is_empty() {
            return Output::fail("no skill list yet; observe again shortly");
        }
        if !skills.iter().any(|known| known == &args.skill) {
            return Output::fail(format!("no skill `{}`. It has: {}", args.skill, skills.join(", ")));
        }
        if let Some(command) = args.command
            && !command.iter().all(|v| v.is_finite())
        {
            return Output::fail(format!("command {command:?} is not finite"));
        }
        let aimed = args.command.map(|[x, y, z]| format!(" at {x:+.3}, {y:+.3}, {z:+.3}")).unwrap_or_default();
        match self.duck.do_skill(&args.skill, args.command).await {
            Ok(result) => told(result.accepted, result.reason, || format!("ran `{}`{aimed}", args.skill))
                .map_or_else(Output::fail, Output::ok),
            Err(error) => Output::fail(format!("`{}` was refused: {error}", args.skill)),
        }
    }
    pub async fn settle(&self, started: Output) -> Output {
        let Some(job) = started.job else {
            return started;
        };
        if !self.jobs.contains(job).await {
            return Output::fail(format!("job {job} vanished before it could be collected"));
        }
        self.wait(WaitArgs { job: Some(job), timeout_s: Some(125.0) }).await
    }
    pub async fn settle_body(&self, args: SettleArgs) -> Output {
        self.warm().await;
        let outcome = match args.state.as_str() {
            "rest" => self.duck.rest().await.map_or_else(
                |e| Err(format!("could not rest: {e}")),
                |_| Ok("sitting down, then limp: motors off until `settle wake`".to_owned()),
            ),
            "wake" => self.raise().await,
            "limp" => self.duck.relax().await.map_or_else(
                |e| Err(format!("could not cut power: {e}")),
                |_| Ok("power off: it will collapse if nothing holds it".to_owned()),
            ),
            "reboot" => self.duck.reboot_motors(Vec::new()).await.map_or_else(
                |e| Err(format!("could not reboot servos: {e}")),
                |r| {
                    told(r.accepted, r.reason, || {
                        "every servo rebooted; torque is off, `settle wake` stands it".to_owned()
                    })
                },
            ),
            other => Err(format!("no settle state `{other}`. Use rest, wake, limp or reboot")),
        };
        outcome.map_or_else(Output::fail, Output::ok)
    }
    async fn raise(&self) -> Result<String, String> {
        let policies = self.duck.policies();
        if policies.as_ref().is_some_and(|p| !p.enabled) {
            self.duck.init().await.map_err(|e| format!("could not wake: {e}"))?;
            return Ok(
                "powered and at home — policies are switched off (`[policy] enabled`), so nothing will drive it"
                    .to_owned(),
            );
        }
        let started = self.duck.enable(true).await.map_err(|e| format!("could not start the policy: {e}"))?;
        if !started.accepted {
            return Err(format!(
                "the duck would not start: {}",
                started.reason.unwrap_or_else(|| "no reason given".to_owned())
            ));
        }
        self.duck.init().await.map_err(|e| format!("policy started, but joints would not come up: {e}"))?;
        if policies.as_ref().and_then(|p| p.sitting) == Some(true) {
            let stood = self
                .duck
                .do_skill("sit_toggle", None)
                .await
                .map_err(|e| format!("policy driving, but standing it failed: {e}"))?;
            return told(stood.accepted, stood.reason, || {
                "the policy is driving and standing up off the seat".to_owned()
            });
        }
        Ok("the policy is driving: the duck holds itself up, and a walk will move it".to_owned())
    }
    pub async fn play(&self, args: PlayArgs) -> Output {
        self.warm().await;
        let on = args.on.unwrap_or(true);
        let outcome = match args.game.as_str() {
            "soccer" => self.duck.soccer(on, on).await.map_or_else(
                |e| Err(format!("could not switch soccer: {e}")),
                |r| {
                    told(r.accepted, r.reason, || {
                        if on {
                            "soccer on — looking for the ball and walking to it".to_owned()
                        } else {
                            "soccer off — the ball code stands down and the wheels are mine".to_owned()
                        }
                    })
                },
            ),
            "theremin" => self.duck.theremin(on).await.map_or_else(
                |e| Err(format!("could not switch theremin: {e}")),
                |r| {
                    told(r.accepted, r.reason, || {
                        format!("theremin {} — hold a hand in front of the beak", if on { "on" } else { "off" })
                    })
                },
            ),
            "laser" => self.duck.laser_track(on).await.map_or_else(
                |e| Err(format!("could not switch laser tracking: {e}")),
                |r| {
                    told(r.accepted, r.reason, || {
                        format!(
                            "laser tracking {} — point a dot on the floor in front of it",
                            if on { "on" } else { "off" }
                        )
                    })
                },
            ),
            "chorale" => match self.chorale_piece(args.piece.as_deref()).await {
                Ok(piece) => self.duck.chorale(on, piece).await.map_or_else(
                    |e| Err(format!("could not switch chorale: {e}")),
                    |r| {
                        told(r.accepted, r.reason, || {
                            format!("chorale {} — listening for other ducks", if on { "on" } else { "off" })
                        })
                    },
                ),
                Err(error) => Err(error),
            },
            other => Err(format!("no game `{other}`. Games: soccer, theremin, chorale, laser")),
        };
        outcome.map_or_else(Output::fail, Output::ok)
    }
    async fn chorale_piece(&self, wanted: Option<&str>) -> Result<Option<u8>, String> {
        let Some(wanted) = wanted else {
            return Ok(None);
        };
        if let Ok(id) = wanted.parse::<u8>() {
            return Ok(Some(id));
        }
        let pieces: ChoralePieces =
            self.duck.chorale_pieces().await.map_err(|e| format!("could not ask what this duck sings: {e}"))?;
        match pieces.pieces.iter().find(|p| p.name.eq_ignore_ascii_case(wanted)) {
            Some(p) => Ok(Some(p.piece)),
            None => Err(format!(
                "no piece `{wanted}`. This duck has: {}",
                pieces.pieces.iter().map(|p| format!("{} ({})", p.name, p.piece)).collect::<Vec<_>>().join(", ")
            )),
        }
    }
    pub async fn face(&self, args: FaceArgs) -> Output {
        if args.mouth.is_none() && args.light.is_none() && args.color.is_none() && args.brightness.is_none() {
            return Output::fail("`face` needs `mouth`, `light`, `color` or `brightness`");
        }
        self.warm().await;
        let mut said = Vec::new();
        if let Some(open) = args.mouth {
            if !(0.0..=1.0).contains(&open) {
                return Output::fail(format!("mouth `{open}` is off the scale: 0 is shut, 1 is wide"));
            }
            match self.duck.mouth(open).await {
                Ok(_) => said.push(format!("mouth {open:.2}")),
                Err(e) => return Output::fail(format!("could not move the beak: {e}")),
            }
        }
        if args.light.is_some() || args.color.is_some() || args.brightness.is_some() {
            let color = match args.color.as_deref() {
                None => FlashlightColor::White,
                Some(name) => match serde_json::from_value::<FlashlightColor>(name.into()) {
                    Ok(color) => color,
                    Err(_) => {
                        return Output::fail(format!(
                            "no lamp colour `{name}`. Use white, red, green, blue, yellow, cyan, magenta"
                        ));
                    }
                },
            };
            if let Some(b) = args.brightness
                && !(0.0..=1.0).contains(&b)
            {
                return Output::fail(format!("brightness `{b}` is off the scale: 0 is dark, 1 is full"));
            }
            let on = args.light.unwrap_or(true);
            match self.duck.flashlight(FlashlightParams { on, toggle: false, color, brightness: args.brightness }).await
            {
                Ok(_) => said.push(format!(
                    "light {}{}{}",
                    if on { "on" } else { "off" },
                    args.color.as_deref().map(|n| format!(" {n}")).unwrap_or_default(),
                    args.brightness.map(|l| format!(" at {l:.2}")).unwrap_or_default()
                )),
                Err(e) => return Output::fail(format!("this duck has no lamp to switch: {e}")),
            }
        }
        Output::ok(said.join(", "))
    }
    pub async fn volume(&self, args: VolumeArgs) -> Output {
        self.warm().await;
        match args.level {
            None => self.duck.volume().await.map_or_else(
                |e| Output::fail(format!("could not read volume: {e}")),
                |r| Output::ok(describe_volume(r.volume, r.applies)),
            ),
            Some(level) => {
                if level > 100 {
                    return Output::fail(format!("volume `{level}` is over 100"));
                }
                self.duck.set_volume(level).await.map_or_else(
                    |e| Output::fail(format!("could not set volume: {e}")),
                    |r| {
                        Output::ok(format!(
                            "{}{}",
                            describe_volume(r.volume, r.applies),
                            if level == 0 { ", the speaker is muted" } else { "" }
                        ))
                    },
                )
            }
        }
    }
    pub async fn posture(&self, args: PostureArgs) -> Output {
        let clearing = args.active == Some(false);
        let (z, roll, pitch) = (args.z.unwrap_or(0.0), args.roll.unwrap_or(0.0), args.pitch.unwrap_or(0.0));
        if clearing && (args.z.is_some() || args.roll.is_some() || args.pitch.is_some()) {
            return Output::fail("`posture` cannot both clear and lean: drop one");
        }
        if !clearing && args.z.is_none() && args.roll.is_none() && args.pitch.is_none() {
            return Output::fail("`posture` needs `z`, `roll`, `pitch`, or `active: false` to clear");
        }
        self.warm().await;
        match self.duck.pose(duck_ipc_proto::PoseParams { z, roll, pitch, active: !clearing }).await {
            Ok(_) if clearing => Output::ok("back to neutral: the offset is gone".to_owned()),
            Ok(_) => Output::ok(format!(
                "holding z {z:+.3} m, roll {roll:+.2} rad, pitch {pitch:+.2} rad — standing pose, will not walk until cleared"
            )),
            Err(e) => Output::fail(format!("could not set posture: {e}")),
        }
    }
    pub async fn drive_mode(&self, args: ModeArgs) -> Output {
        self.warm().await;
        if args.mode == "roller" {
            let skills = self.duck.skills();
            if !skills.iter().any(|s| s.starts_with("roller")) {
                return Output::fail(format!(
                    "this duck has no roller (skills: {}). `walk` is its only mode",
                    if skills.is_empty() { "none".to_owned() } else { skills.join(", ") }
                ));
            }
        }
        match self.duck.set_mode(&args.mode).await {
            Ok(result) => {
                let mode = if result.mode.is_empty() { args.mode.clone() } else { result.mode.clone() };
                let what = match mode.as_str() {
                    "roller" => "wheels: no gait dead band, and no sideways",
                    "walk" => "legs: the gait everything else is measured on",
                    _ => "the daemon took the name; this build drives it with the walking law",
                };
                Output::ok(format!("mode {mode} — {what}"))
            }
            Err(e) => Output::fail(format!("this duck would not change mode: {e}")),
        }
    }
    pub async fn autonomy(&self, args: AutonomyArgs) -> Output {
        self.warm().await;
        match self.duck.autonomous(args.on).await {
            Ok(r) => told(r.accepted, r.reason, || {
                if args.on {
                    "the duck's own program has the body: anything asked for now yields".to_owned()
                } else {
                    "the body is mine again: `autod` stands down".to_owned()
                }
            })
            .map_or_else(Output::fail, Output::ok),
            Err(e) => Output::fail(format!("could not hand over: {e}")),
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
args! {
    struct SettleArgs { /// rest, wake, limp or reboot.
        state: String }
    struct PlayArgs { /// soccer, theremin, chorale or laser.
        game: String,
        /// Omitted means on.
        on: Option<bool>,
        /// Chorale piece name or id.
        piece: Option<String> }
    struct FaceArgs { /// Beak opening 0 to 1.
        mouth: Option<f64>,
        /// Lamp on/off.
        light: Option<bool>,
        /// white, red, green, blue, yellow, cyan, magenta.
        color: Option<String>,
        /// Lamp brightness 0 to 1.
        brightness: Option<f64> }
    struct PostureArgs { /// Squat in metres.
        z: Option<f64>,
        /// Roll in radians.
        roll: Option<f64>,
        /// Pitch in radians.
        pitch: Option<f64>,
        /// false clears offsets.
        active: Option<bool> }
    struct ModeArgs { /// walk or roller.
        mode: String }
    struct AutonomyArgs { /// true hands body to duck program.
        on: bool }
    default VolumeArgs { /// Percent 0 to 100; omit to read.
        level: Option<u8> }
}
