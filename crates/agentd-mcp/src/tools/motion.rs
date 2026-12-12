use std::sync::Arc;
use std::time::Duration;

use agentd_core::motion::{self, Law, Limits};
use agentd_core::{Duck, Lease, Stop};
use duck_ipc_proto::MoveParams;
use serde::Deserialize;

use super::jobs::WAIT_DEFAULT_S;
use crate::vision::Eyeball;

use super::{Output, Tools, explain, report_text};

/// A single `scan` will not return more pictures than this: each one is a real cost in a
/// model's context, and a scan that costs more than the decision it informs is a bad trade.
/// Measured on the simulator's head camera: a 320-pixel-wide JPEG is 9.8–10.8 kB of pixels, which
/// is 13–14 kB once base64 has had it, so four pictures is a paragraph and forty would be the
/// conversation.
const SCAN_IMAGES: usize = 4;

impl Tools {
    // ── moving ───────────────────────────────────────────────────────────────

    /// Turn in place through `steps` headings, taking a picture at each one.
    pub async fn scan(&self, args: ScanArgs) -> Output {
        self.warm().await;
        let Some(state) = self.duck.state() else {
            return Output::fail("no telemetry yet");
        };
        let steps = args.steps.unwrap_or(4).clamp(1, 8);
        let step_rad = args
            .step_deg
            .unwrap_or(90.0)
            .clamp(-180.0, 180.0)
            .to_radians();
        let budget = args
            .images
            .unwrap_or(SCAN_IMAGES as u32)
            .min(SCAN_IMAGES as u32) as usize;
        let shots = sample(steps, budget);
        let duck = self.duck.clone();
        let eyes = self.eyes();
        let start_yaw = state.odom.yaw;
        let sweep = Sweep {
            start: (
                state.odom.position[0],
                state.odom.position[1],
                state.odom.yaw,
                state.t,
            ),
            start_yaw,
            steps,
            step_rad,
            shots,
            budget,
        };
        self.launch("scan", move |lease| async move {
            sweep.run(duck, eyes, lease).await
        })
        .await
    }

    /// Start a motion and answer with its handle.
    ///
    /// Every motion in the surface goes through here, which is what makes the queue, the lease
    /// and the cancellation one mechanism rather than three conventions.
    async fn launch<F, Fut>(&self, label: &str, run: F) -> Output
    where
        F: FnOnce(Lease) -> Fut + Send + 'static,
        Fut: Future<Output = Output> + Send + 'static,
    {
        self.jobs.prune().await;
        let id = self.jobs.start(label, run).await;
        Output::ok(format!(
            "job {id}: {label} started. It ends on its own.\n\
             call `wait` with job {id} to hear the result; `cancel` stops it."
        ))
        .with_job(id)
    }

    /// Walk somewhere defined relative to the duck's own body, not to where it woke up.
    ///
    /// `goto` speaks in odometry coordinates, whose origin is the pose at power-on: useful inside
    /// one session, meaningless to a person. "Half a metre forward" is a sentence anybody can
    /// check, and it needs no map, no origin and no agreement about which way x points.
    pub async fn step(&self, args: StepArgs) -> Output {
        self.warm().await;
        let duck = self.duck.clone();
        let law = Law::for_mode(self.duck.mode_name().as_deref().unwrap_or("walk"));
        self.launch("step", move |lease| async move {
            let report = motion::step(
                &duck,
                args.forward,
                args.left,
                args.turn,
                args.timeout_s.unwrap_or(WAIT_DEFAULT_S),
                law,
                &lease,
            )
            .await;
            Output::motion(report.reached(), report_text(&report)).with_report(report)
        })
        .await
    }

    /// Walk to a point in the odometry frame, closed loop at 20 Hz.
    pub async fn goto(&self, args: GotoArgs) -> Output {
        self.warm().await;
        let (x, y, yaw) = match args.frame.as_deref() {
            None | Some("odom") => (args.x, args.y, args.yaw),
            Some("map") => match self.map_target(args.x, args.y, args.yaw).await {
                Ok(target) => target,
                Err(why) => return Output::fail(why),
            },
            Some(other) => {
                return Output::fail(format!("no frame `{other}`. The two are: odom, map"));
            }
        };
        let duck = self.duck.clone();
        let law = Law::for_mode(self.duck.mode_name().as_deref().unwrap_or("walk"));
        self.launch("goto", move |lease| async move {
            let report = motion::goto(
                &duck,
                x,
                y,
                yaw,
                args.timeout_s.unwrap_or(WAIT_DEFAULT_S),
                law,
                &lease,
            )
            .await;
            Output::motion(report.reached(), report_text(&report)).with_report(report)
        })
        .await
    }

    /// A map-frame point, expressed in odometry: the transform is the difference between the two
    /// poses of one instant, so both have to be the same instant.
    async fn map_target(
        &self,
        x: f64,
        y: f64,
        yaw: Option<f64>,
    ) -> Result<(f64, f64, Option<f64>), String> {
        let Some(map) = self.duck.map() else {
            return Err("this robot has no mapd: `goto` only knows `odom`".to_owned());
        };
        let Some(state) = self.duck.state() else {
            return Err("no telemetry yet".to_owned());
        };
        let here = map
            .position(Duration::from_millis(600))
            .await
            .map_err(|why| format!("map frame: {why}"))?;
        Ok(map_to_odom(
            state.odom.position[0],
            state.odom.position[1],
            state.odom.yaw,
            &here,
            x,
            y,
            yaw,
        ))
    }

    /// Drive at a fixed twist for a fixed time. Takes raw velocity, still has an end.
    pub async fn drive(&self, args: DriveArgs) -> Output {
        self.warm().await;
        if let Some(chunks) = args.chunks.clone() {
            return self.drive_chunks(chunks).await;
        }
        if args.vx == 0.0 && args.vy == 0.0 && args.vyaw == 0.0 {
            // Three defaults are a legal struct and a useless command: say which way rather than
            // holding still for a second and reporting that it did.
            return Output::fail(
                "`drive` needs a direction: give at least one of `vx`, `vy`, `vyaw`",
            );
        }
        let seconds = args.seconds.unwrap_or(1.0).clamp(0.1, 30.0);
        let asked = MoveParams {
            vx: args.vx,
            vy: args.vy,
            vyaw: args.vyaw,
        };
        // The corner where the request is not what the duck was told is the corner where a model
        // learns to distrust this tool, so it is said out loud rather than silently rounded.
        let (cmd, capped) = motion::cap(asked);
        let duck = self.duck.clone();
        self.launch("drive", move |lease| async move {
            let report =
                motion::move_for(&duck, cmd, Duration::from_secs_f64(seconds), &lease).await;
            let text = if capped {
                format!(
                    "{} — you asked for vx {:.2} vy {:.2} vyaw {:.2}; it was capped to vx {:.2} vy {:.2} vyaw {:.2}",
                    explain(&report),
                    asked.vx,
                    asked.vy,
                    asked.vyaw,
                    cmd.vx,
                    cmd.vy,
                    cmd.vyaw
                )
            } else {
                let hint = if report.stop == Stop::Stalled {
                    // A fixed twist is not a closed loop: if it lands inside the gait floor the
                    // duck stands there politely and this tool is the only thing that noticed.
                    // The floor is a property of the body, so say where it is rather than
                    // guessing why the caller picked a number.
                    "\nthis is a fixed twist: the legs ignore a command under their gait floor \
                     (0.15–0.20 m/s on the walking duck, 0.22–0.26 in the simulator). `step` \
                     closes the loop and floors the command for you"
                } else {
                    ""
                };
                format!(
                    "{}\ntravelled {:.3} m in {:.1} s{}",
                    explain(&report),
                    report.travelled_m,
                    seconds,
                    hint
                )
            };
            Output::motion(report.reached(), text).with_report(report)
        })
        .await
    }

    /// The twist sequence a VLA predicts: one action, replayed by the same 20 Hz loop a single
    /// `drive` uses, holding the wheel for the whole prefix.
    async fn drive_chunks(&self, chunks: Vec<[f64; 4]>) -> Output {
        if chunks.is_empty() || chunks.len() > 8 {
            return Output::fail("`chunks` takes 1 to 8 segments");
        }
        let mut segments = Vec::with_capacity(chunks.len());
        let mut total = 0.0;
        let mut said = Vec::with_capacity(chunks.len());
        for chunk in &chunks {
            let [vx, vy, vyaw, seconds] = *chunk;
            if ![vx, vy, vyaw, seconds]
                .iter()
                .all(|value| value.is_finite())
            {
                return Output::fail("every chunk entry must be a finite number");
            }
            if !(0.05..=10.0).contains(&seconds) {
                return Output::fail(format!("chunk duration `{seconds}` s is outside 0.05–10"));
            }
            total += seconds;
            let (cmd, capped) = motion::cap(MoveParams { vx, vy, vyaw });
            said.push(format!(
                "vx {:.2} vy {:.2} vyaw {:.2} for {seconds:.1} s{}",
                cmd.vx,
                cmd.vy,
                cmd.vyaw,
                if capped { " (capped)" } else { "" }
            ));
            segments.push((cmd, Duration::from_secs_f64(seconds)));
        }
        if total > 30.0 {
            return Output::fail(format!("the prefix is {total:.1} s; the ceiling is 30 s"));
        }
        let duck = self.duck.clone();
        self.launch("drive", move |lease| async move {
            let report = motion::drive_schedule(&duck, &segments, &lease).await;
            let text = format!(
                "{}\n{} segment(s): {}\ntravelled {:.3} m in {:.1} s",
                explain(&report),
                said.len(),
                said.join("; "),
                report.travelled_m,
                total
            );
            Output::motion(report.reached(), text).with_report(report)
        })
        .await
    }
}

/// A whole sweep, inside one lease.
///
/// Free rather than a method because it runs in a job: it has to own everything it touches for as
/// long as the job lasts, and a `&self` would tie the job to the call that started it.
struct Sweep {
    /// Where the sweep began: x, y, yaw (odom) and robot time. A picture is only evidence about
    /// the moment it was taken, and this is that moment.
    start: (f64, f64, f64, f64),
    start_yaw: f64,
    steps: u32,
    step_rad: f64,
    shots: Vec<u32>,
    budget: usize,
}

impl std::fmt::Debug for Sweep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sweep")
            .field("steps", &self.steps)
            .field("degrees", &self.step_rad.to_degrees())
            .field("pictures", &self.shots)
            .finish()
    }
}

impl Sweep {
    async fn run(&self, duck: Duck, eyes: Option<Arc<dyn Eyeball>>, lease: Lease) -> Output {
        let (steps, step_rad, shots, budget, start_yaw) = (
            self.steps,
            self.step_rad,
            &self.shots,
            self.budget,
            self.start_yaw,
        );
        let (start_x, start_y, start_yaw_line, start_t) = self.start;
        let mut lines = Vec::new();
        let mut images = Vec::new();
        let mut completed = false;
        let mut yaw = start_yaw;
        let law = Law::for_mode(duck.mode_name().as_deref().unwrap_or("walk"));

        for index in 1..=steps {
            yaw = motion::wrap(yaw + step_rad);
            let report = motion::run(
                &duck,
                motion::Target::heading(yaw),
                Limits {
                    timeout: Duration::from_secs(8),
                    ..Default::default()
                },
                law,
                &lease,
            )
            .await;

            if report.stop != Stop::Reached {
                lines.push(format!(
                    "step {index}: stopped turning — {}",
                    explain(&report)
                ));
                break;
            }

            let actual = duck.state().map_or(yaw, |state| state.odom.yaw);
            lines.push(format!(
                "step {index}: facing {:+.0}° (yaw {:+.2} rad, err {:.0}°)",
                actual.to_degrees(),
                actual,
                report.err_yaw_rad.to_degrees()
            ));

            if shots.contains(&index)
                && let Some(eyes) = &eyes
                && let Ok(image) = eyes.capture_small().await
            {
                images.push(image);
            }

            // Finishing the last heading is what finishing the sweep means. An early break looked
            // at part of the room, and calling that "reached" is a claim a caller cannot check.
            completed = index == steps;
        }

        // The first line says what the sweep did, because a caller reads the first line and a
        // list of headings with the verdict at the bottom reads as if it simply worked.
        let origin = format!(
            "from x {start_x:+.2} y {start_y:+.2} yaw {start_yaw_line:+.2} rad at robot t {start_t:.1} s"
        );
        let headline = if completed {
            format!(
                "swept {steps} headings, {:.0}° apart, {origin}",
                step_rad.to_degrees()
            )
        } else {
            format!(
                "{} of {steps} headings — {}",
                lines.len().saturating_sub(1),
                lines
                    .last()
                    .map_or("no heading reached", |line| line.as_str())
            )
        };
        let mut text = format!("{headline}\n{}", lines.join("\n"));
        if images.is_empty() && budget == 0 {
            text.push_str("\n(no pictures: `images` was 0, so these are headings only)");
        } else if images.is_empty() && !completed {
            text.push_str("\n(no pictures: the sweep stopped before its first one)");
        } else if images.is_empty() {
            text.push_str("\n(no pictures — no camera on this robot, or none captured)");
        } else {
            let kb: usize = images.iter().map(|image| image.bytes.len()).sum::<usize>() / 1024;
            text.push_str(&format!(
                "\n{} picture(s), in the order above, ~{kb} kB total",
                images.len()
            ));
        }
        Output::motion(completed, text).with_images(images)
    }
}

/// Which headings keep a picture, when there are fewer pictures than headings.
///
/// Evenly spread, not the first `budget` of them: a two-picture scan of four headings is the room
/// from opposite sides, whereas the first two are the same wall twice. `budget >= steps` keeps
/// every heading; `budget == 0` keeps none.
fn sample(steps: u32, budget: usize) -> Vec<u32> {
    if budget == 0 {
        return Vec::new();
    }
    let kept = budget.min(steps as usize);
    (0..kept)
        // `k * steps / kept` spreads `kept` points over `steps`, 1-based, and never repeats while
        // `kept <= steps`.
        .map(|k| 1 + (k * steps as usize) / kept)
        .map(|index| index as u32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::sample;

    #[test]
    fn fewer_pictures_than_headings_are_spread_not_truncated() {
        // Four headings, two pictures: opposite sides. The first two would be the same wall twice.
        assert_eq!(sample(4, 2), vec![1, 3]);
        assert_eq!(sample(8, 2), vec![1, 5]);
        assert_eq!(sample(8, 4), vec![1, 3, 5, 7]);
    }

    #[test]
    fn as_many_pictures_as_headings_keeps_every_heading() {
        assert_eq!(sample(4, 4), vec![1, 2, 3, 4]);
        // More budget than steps is not more pictures: there is nothing else to look at.
        assert_eq!(sample(3, 4), vec![1, 2, 3]);
    }

    #[test]
    fn no_budget_is_no_pictures() {
        assert_eq!(sample(4, 0), Vec::<u32>::new());
    }
}

// ── arguments ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GotoArgs {
    /// Target x in the odometry frame, metres.
    pub x: f64,
    /// Target y in the odometry frame, metres (positive is to the duck's left at power-on).
    pub y: f64,
    /// Optional heading to face once there, radians.
    pub yaw: Option<f64>,
    /// `odom` (default) or `map`. The map frame survives reboots and is what a remembered place
    /// is stored in; it needs `mapd`.
    pub frame: Option<String>,
    /// Give up after this long. Default 20.
    pub timeout_s: Option<f64>,
}

/// A move expressed from where the duck is standing, which is the only frame a person uses.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct StepArgs {
    /// Metres to walk forward (negative walks backwards).
    pub forward: f64,
    /// Metres to sidestep left (negative goes right).
    pub left: f64,
    /// Radians to turn on the spot, positive to the left. Applied before the walk.
    pub turn: f64,
    /// Give up after this long. Default 20.
    pub timeout_s: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DriveArgs {
    /// Forward speed, m/s. Negative reverses. Default 0.
    #[serde(default)]
    pub vx: f64,
    /// Leftward speed, m/s. Default 0 — most calls are "go that way", not a strafe.
    #[serde(default)]
    pub vy: f64,
    /// Turn rate, rad/s. Positive turns left. Default 0.
    #[serde(default)]
    pub vyaw: f64,
    /// How long to hold it. Default 1 s.
    pub seconds: Option<f64>,
    /// A bounded prefix of twists instead of one: each entry is `[vx, vy, vyaw, seconds]`, and
    /// the segments run back to back without stopping in between. At most 8 segments, each at
    /// most 10 s, 30 s in total. `vx`/`vy`/`vyaw`/`seconds` are ignored when this is given.
    pub chunks: Option<Vec<[f64; 4]>>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScanArgs {
    /// How many headings to visit. Default 4.
    pub steps: Option<u32>,
    /// Degrees to turn between them. Default 90, positive is left.
    pub step_deg: Option<f64>,
    /// How many pictures to keep, 0 to 4. Default 4 (one per heading).
    ///
    /// Fewer pictures than headings are spread evenly rather than taken from the front: half a
    /// sweep of the room is not a smaller look at the room, it is a look at half of it.
    pub images: Option<u32>,
}

/// A map-frame point, in the odometry frame of one instant: the two poses differ by a rigid
/// transform, and applying it is the whole conversion. Split out so the arithmetic can be tested
/// without a daemon.
fn map_to_odom(
    ox: f64,
    oy: f64,
    oyaw: f64,
    here: &duck_ipc_proto::MapPose,
    x: f64,
    y: f64,
    yaw: Option<f64>,
) -> (f64, f64, Option<f64>) {
    let delta = oyaw - here.yaw;
    let (sin, cos) = delta.sin_cos();
    let (dx, dy) = (x - here.x, y - here.y);
    (
        cos.mul_add(dx, ox) - sin * dy,
        sin.mul_add(dx, cos * dy) + oy,
        yaw.map(|yaw| oyaw + (yaw - here.yaw)),
    )
}

#[cfg(test)]
mod map_frame_tests {
    use super::map_to_odom;
    use duck_ipc_proto::MapPose;

    #[test]
    fn a_map_point_rotates_into_odometry() {
        // No rotation between the frames, so the target is the map point plus the offset between
        // where the duck stands in each: odom (3, 1) is map (0, 0), a map target is 4 m ahead.
        let here = MapPose {
            x: 0.0,
            y: 0.0,
            yaw: 0.0,
        };
        let (x, y, yaw) = map_to_odom(3.0, 1.0, 0.0, &here, 4.0, 1.0, Some(0.5));
        assert!((x - 7.0).abs() < 1e-9, "x was {x}");
        assert!((y - 2.0).abs() < 1e-9, "y was {y}");
        assert!((yaw.expect("a heading") - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_heading_difference_turns_the_offset() {
        // Odom yaw is a quarter turn ahead of the map yaw, so a target to the map's left is
        // behind the duck in odom: (0, 1) turns into (−1, 0).
        let here = MapPose {
            x: 0.0,
            y: 0.0,
            yaw: 0.0,
        };
        let (x, y, _) = map_to_odom(0.0, 0.0, std::f64::consts::FRAC_PI_2, &here, 0.0, 1.0, None);
        assert!((x + 1.0).abs() < 1e-9, "x was {x}");
        assert!(y.abs() < 1e-9, "y was {y}");
    }
}
