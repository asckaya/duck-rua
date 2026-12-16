use super::jobs::WAIT_DEFAULT_S;
use super::{Output, Tools, args, explain, report_text};
use crate::vision::Eyeball;
use agentd_core::motion::{self, Law, Limits};
use agentd_core::{Duck, Lease, Stop};
use duck_ipc_proto::MoveParams;
use std::sync::Arc;
use std::time::Duration;
const SCAN_IMAGES: usize = 4;
impl Tools {
    pub async fn scan(&self, args: ScanArgs) -> Output {
        self.warm().await;
        let Some(state) = self.duck.state() else {
            return Output::fail("no telemetry yet");
        };
        let steps = args.steps.unwrap_or(4).clamp(1, 8);
        let step_rad = args.step_deg.unwrap_or(90.0).clamp(-180.0, 180.0).to_radians();
        let budget = args.images.unwrap_or(SCAN_IMAGES as u32).min(SCAN_IMAGES as u32) as usize;
        let sweep = Sweep {
            start: (state.odom.position[0], state.odom.position[1], state.odom.yaw, state.t),
            start_yaw: state.odom.yaw,
            steps,
            step_rad,
            shots: sample(steps, budget),
            budget,
        };
        let (duck, eyes) = (self.duck.clone(), self.eyes());
        self.launch("scan", move |lease| async move { sweep.run(duck, eyes, lease).await }).await
    }
    pub(crate) async fn launch<F, Fut>(&self, label: &str, run: F) -> Output
    where
        F: FnOnce(Lease) -> Fut + Send + 'static,
        Fut: Future<Output = Output> + Send + 'static,
    {
        self.jobs.prune().await;
        let id = self.jobs.start(label, run).await;
        Output::ok(format!("job {id}: {label} started. It ends on its own.\ncall `wait` with job {id} to hear the result; `cancel` stops it.")) .with_job(id)
    }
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
    pub async fn goto(&self, args: GotoArgs) -> Output {
        self.warm().await;
        let (x, y, yaw) = match args.frame.as_deref() {
            None | Some("odom") => (args.x, args.y, args.yaw),
            Some("map") => match self.map_target(args.x, args.y, args.yaw).await {
                Ok(target) => target,
                Err(why) => return Output::fail(why),
            },
            Some(other) => return Output::fail(format!("no frame `{other}`. The two are: odom, map")),
        };
        let duck = self.duck.clone();
        let law = Law::for_mode(self.duck.mode_name().as_deref().unwrap_or("walk"));
        self.launch("goto", move |lease| async move {
            let report = motion::goto(&duck, x, y, yaw, args.timeout_s.unwrap_or(WAIT_DEFAULT_S), law, &lease).await;
            Output::motion(report.reached(), report_text(&report)).with_report(report)
        })
        .await
    }
    async fn map_target(&self, x: f64, y: f64, yaw: Option<f64>) -> Result<(f64, f64, Option<f64>), String> {
        let Some(map) = self.duck.map() else {
            return Err("this robot has no mapd: `goto` only knows `odom`".to_owned());
        };
        let Some(state) = self.duck.state() else {
            return Err("no telemetry yet".to_owned());
        };
        let here = map.position(Duration::from_millis(600)).await.map_err(|w| format!("map frame: {w}"))?;
        Ok(map_to_odom(state.odom.position[0], state.odom.position[1], state.odom.yaw, &here, x, y, yaw))
    }
    pub async fn drive(&self, args: DriveArgs) -> Output {
        self.warm().await;
        if let Some(chunks) = args.chunks.clone() {
            return self.drive_chunks(chunks).await;
        }
        if args.vx == 0.0 && args.vy == 0.0 && args.vyaw == 0.0 {
            return Output::fail("`drive` needs a direction: give at least one of `vx`, `vy`, `vyaw`");
        }
        let seconds = args.seconds.unwrap_or(1.0).clamp(0.1, 30.0);
        let asked = MoveParams { vx: args.vx, vy: args.vy, vyaw: args.vyaw };
        let (cmd, capped) = motion::cap(asked);
        let duck = self.duck.clone();
        self.launch("drive", move |lease| async move { let report = motion::move_for(&duck, cmd, Duration::from_secs_f64(seconds), &lease).await; let text = if capped { format!("{} — asked vx {:.2} vy {:.2} vyaw {:.2}; capped to vx {:.2} vy {:.2} vyaw {:.2}", explain(&report), asked.vx, asked.vy, asked.vyaw, cmd.vx, cmd.vy, cmd.vyaw) } else { let hint = if report.stop == Stop::Stalled { "\nthis is a fixed twist: the legs ignore a command under their gait floor (0.15–0.20 m/s walking, 0.22–0.26 sim). `step` closes the loop and floors it" } else { "" }; format!("{}\ntravelled {:.3} m in {:.1} s{}", explain(&report), report.travelled_m, seconds, hint) }; Output::motion(report.reached(), text).with_report(report) }).await
    }
    async fn drive_chunks(&self, chunks: Vec<[f64; 4]>) -> Output {
        if chunks.is_empty() || chunks.len() > 8 {
            return Output::fail("`chunks` takes 1 to 8 segments");
        }
        let (mut segments, mut total, mut said) =
            (Vec::with_capacity(chunks.len()), 0.0, Vec::with_capacity(chunks.len()));
        for chunk in &chunks {
            let [vx, vy, vyaw, seconds] = *chunk;
            if ![vx, vy, vyaw, seconds].iter().all(|v| v.is_finite()) {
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
struct Sweep {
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
        let (steps, step_rad, shots, budget, start_yaw) =
            (self.steps, self.step_rad, &self.shots, self.budget, self.start_yaw);
        let (start_x, start_y, start_yaw_line, start_t) = self.start;
        let (mut lines, mut images, mut completed, mut yaw) = (Vec::new(), Vec::new(), false, start_yaw);
        let law = Law::for_mode(duck.mode_name().as_deref().unwrap_or("walk"));
        for index in 1..=steps {
            yaw = motion::wrap(yaw + step_rad);
            let report = motion::run(
                &duck,
                motion::Target::heading(yaw),
                Limits { timeout: Duration::from_secs(8), ..Default::default() },
                law,
                &lease,
            )
            .await;
            if report.stop != Stop::Reached {
                lines.push(format!("step {index}: stopped turning — {}", explain(&report)));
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
            completed = index == steps;
        }
        let origin =
            format!("from x {start_x:+.2} y {start_y:+.2} yaw {start_yaw_line:+.2} rad at robot t {start_t:.1} s");
        let headline = if completed {
            format!("swept {steps} headings, {:.0}° apart, {origin}", step_rad.to_degrees())
        } else {
            format!(
                "{} of {steps} headings — {}",
                lines.len().saturating_sub(1),
                lines.last().map_or("no heading reached", |line| line.as_str())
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
            text.push_str(&format!("\n{} picture(s), in the order above, ~{kb} kB total", images.len()));
        }
        Output::motion(completed, text).with_images(images)
    }
}
fn sample(steps: u32, budget: usize) -> Vec<u32> {
    if budget == 0 {
        return Vec::new();
    }
    let kept = budget.min(steps as usize);
    (0..kept).map(|k| (1 + (k * steps as usize) / kept) as u32).collect()
}
#[cfg(test)]
mod tests {
    use super::sample;
    #[test]
    fn fewer_pictures_than_headings_are_spread_not_truncated() {
        assert_eq!(sample(4, 2), vec![1, 3]);
        assert_eq!(sample(8, 2), vec![1, 5]);
        assert_eq!(sample(8, 4), vec![1, 3, 5, 7]);
    }
    #[test]
    fn as_many_pictures_as_headings_keeps_every_heading() {
        assert_eq!(sample(4, 4), vec![1, 2, 3, 4]);
        assert_eq!(sample(3, 4), vec![1, 2, 3]);
    }
    #[test]
    fn no_budget_is_no_pictures() {
        assert_eq!(sample(4, 0), Vec::<u32>::new());
    }
}
args! {
    struct GotoArgs {
        /// Target x in odometry, metres.
        x: f64,
        /// Target y in odometry, metres.
        y: f64,
        /// Optional heading to face, radians.
        yaw: Option<f64>,
        /// odom (default) or map.
        frame: Option<String>,
        /// Timeout in seconds. Default 20.
        timeout_s: Option<f64>,
    }
    struct DriveArgs {
        /// Forward m/s; negative reverses.
        #[serde(default)]
        vx: f64,
        /// Left m/s.
        #[serde(default)]
        vy: f64,
        /// Turn rad/s; positive left.
        #[serde(default)]
        vyaw: f64,
        /// Hold time in seconds. Default 1.
        seconds: Option<f64>,
        /// Up to 8 `[vx, vy, vyaw, seconds]` segments.
        chunks: Option<Vec<[f64; 4]>>,
    }
    struct ScanArgs {
        /// Headings to visit. Default 4.
        steps: Option<u32>,
        /// Degrees between headings. Default 90.
        step_deg: Option<f64>,
        /// Pictures to keep, 0 to 4.
        images: Option<u32>,
    }
}
args! {
    default StepArgs {
        /// Metres forward.
        forward: f64,
        /// Metres left.
        left: f64,
        /// Radians to turn; positive left.
        turn: f64,
        /// Timeout in seconds. Default 20.
        timeout_s: Option<f64>,
    }
}
fn map_to_odom(
    ox: f64,
    oy: f64,
    oyaw: f64,
    here: &duck_ipc_proto::MapPose,
    x: f64,
    y: f64,
    yaw: Option<f64>,
) -> (f64, f64, Option<f64>) {
    let (sin, cos) = (oyaw - here.yaw).sin_cos();
    let (dx, dy) = (x - here.x, y - here.y);
    (cos.mul_add(dx, ox) - sin * dy, sin.mul_add(dx, cos * dy) + oy, yaw.map(|yaw| oyaw + (yaw - here.yaw)))
}
#[cfg(test)]
mod map_frame_tests {
    use super::map_to_odom;
    use duck_ipc_proto::MapPose;
    #[test]
    fn a_map_point_rotates_into_odometry() {
        let here = MapPose { x: 0.0, y: 0.0, yaw: 0.0 };
        let (x, y, yaw) = map_to_odom(3.0, 1.0, 0.0, &here, 4.0, 1.0, Some(0.5));
        assert!((x - 7.0).abs() < 1e-9, "x was {x}");
        assert!((y - 2.0).abs() < 1e-9, "y was {y}");
        assert!((yaw.expect("a heading") - 0.5).abs() < 1e-9);
    }
    #[test]
    fn a_heading_difference_turns_the_offset() {
        let here = MapPose { x: 0.0, y: 0.0, yaw: 0.0 };
        let (x, y, _) = map_to_odom(0.0, 0.0, std::f64::consts::FRAC_PI_2, &here, 0.0, 1.0, None);
        assert!((x + 1.0).abs() < 1e-9, "x was {x}");
        assert!(y.abs() < 1e-9, "y was {y}");
    }
}
