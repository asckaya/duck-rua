use super::{Output, Tools, args};
use crate::vision::Eyeball;
use agentd_core::Observation;
use agentd_core::observe::head_angles;
use duck_ipc_proto::{HeadParams, LookParams};
use std::sync::Arc;
use std::time::Duration;
pub const NO_OBSERVATION_TEXT: &str =
    "no robot.state frame yet — robotd may be up without a policy loaded, or the link may be down";
const HEAD_SETTLE: Duration = Duration::from_millis(400);
impl Tools {
    pub async fn observe(&self) -> Output {
        self.observe_with(ObserveArgs::default()).await
    }
    pub async fn observe_with(&self, args: ObserveArgs) -> Output {
        match self.observation().await {
            Some(observation) if args.json => serde_json::to_string(&observation)
                .map_or_else(|e| Output::fail(format!("could not serialise the observation: {e}")), Output::ok),
            Some(observation) => {
                let mut output = Output::ok(format!(
                    "{}{}{}",
                    observation.summary(),
                    self.tof.summary(Duration::ZERO, observation.front_m).await,
                    self.map_line().await
                ));
                if let Some(grid) = self.duck.map().and_then(|map| map.grid()) {
                    output = output.with_grid(grid);
                }
                output
            }
            None => Output::fail(NO_OBSERVATION_TEXT),
        }
    }
    async fn map_line(&self) -> String {
        let Some(map) = self.duck.map() else {
            return String::new();
        };
        let mut line = map.summary(Duration::ZERO).await;
        if let Some(grid) = map.grid() {
            line.push_str(&grid_line(&grid));
        }
        line
    }
    pub async fn observation(&self) -> Option<Observation> {
        self.warm().await;
        Observation::gather(&self.duck, self.voice().capability())
    }
    pub async fn where_is(&self, args: WhereArgs) -> Output {
        self.warm().await;
        if args.frame.as_deref().is_some_and(|frame| frame != "odom") {
            return self.where_in_map().await;
        }
        let Some(observation) = Observation::gather(&self.duck, self.voice().capability()) else {
            return Output::fail("no telemetry yet");
        };
        let pose = observation.pose;
        Output::ok(format!(
            "frame {}\nx {:+.3}  y {:+.3}  yaw {:+.2} rad ({:+.0}°)\norigin: power-on; contact odometry, it drifts",
            observation.frame,
            pose.x,
            pose.y,
            pose.yaw,
            pose.yaw.to_degrees()
        ))
    }
    async fn where_in_map(&self) -> Output {
        let Some(map) = self.duck.map() else {
            return Output::fail("this robot has no mapd: there is no map frame, only `odom`");
        };
        match map.position(Duration::from_millis(600)).await {
            Ok(pose) => Output::ok(format!(
                "frame map\nx {:+.3}  y {:+.3}  yaw {:+.2} rad ({:+.0}°)",
                pose.x,
                pose.y,
                pose.yaw,
                pose.yaw.to_degrees()
            )),
            Err(why) => Output::fail(why),
        }
    }
    pub fn set_eyes(&self, eyes: Option<Arc<dyn Eyeball>>) {
        *self.eyes.write().expect("eyes lock") = eyes;
    }
    pub(crate) fn eyes(&self) -> Option<Arc<dyn Eyeball>> {
        self.eyes.read().expect("eyes lock").clone()
    }
    pub async fn head(&self, args: HeadArgs) -> Output {
        self.warm().await;
        let wanted = [args.neck_pitch, args.head_pitch, args.head_yaw, args.head_roll];
        if wanted.iter().all(Option::is_none) {
            return Output::fail("`head` needs one of neck_pitch, head_pitch, head_yaw or head_roll (radians)");
        }
        if wanted.iter().flatten().any(|a| !a.is_finite() || a.abs() > std::f64::consts::PI) {
            return Output::fail("head angles are radians, and finite");
        }
        let current = match (self.duck.state(), self.duck.model()) {
            (Some(state), Some(model)) => head_angles(&state, &model),
            _ => [0.0; 4],
        };
        let target: Vec<f64> = wanted.iter().enumerate().map(|(i, v)| v.unwrap_or(current[i])).collect();
        let params = HeadParams {
            neck_pitch: target[0],
            head_pitch: target[1],
            head_yaw: target[2],
            head_roll: target[3],
            alpha: args.alpha,
        };
        match self.duck.head(params) {
            Ok(()) => Output::ok(format!(
                "head neck_pitch {:+.2} head_pitch {:+.2} head_yaw {:+.2} head_roll {:+.2} rad",
                target[0], target[1], target[2], target[3]
            )),
            Err(e) => Output::fail(format!("could not move the head: {e}")),
        }
    }
    pub async fn see(&self, args: SeeArgs) -> Output {
        self.warm().await;
        let pose = self.pose_line();
        let aimed = match (args.x, args.y, args.z) {
            (None, None, None) => None,
            (Some(x), Some(y), Some(z)) => {
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    return Output::fail("the aim point is not finite");
                }
                match self.duck.look(LookParams { x, y, z, neck_pitch: args.neck_pitch.unwrap_or(0.0) }).await {
                    Ok(reached) => {
                        tokio::time::sleep(HEAD_SETTLE).await;
                        Some(format!(
                            "aimed at {x:+.2}, {y:+.2}, {z:+.2} m{}; ",
                            if reached.clamped { " (out of reach: closest gaze)" } else { "" }
                        ))
                    }
                    Err(e) => return Output::fail(format!("{pose}could not aim the head: {e}")),
                }
            }
            _ => return Output::fail("an aim needs all three of `x`, `y`, `z` (trunk frame, metres)"),
        };
        let pose = format!("{pose}{}", aimed.as_deref().unwrap_or(""));
        let Some(eyes) = self.eyes() else {
            return Output::fail(format!("{pose}no camera configured"));
        };
        match eyes.capture().await {
            Ok(image) => Output::ok(format!(
                "{pose}head camera, {}x{}, {} kB",
                image.width,
                image.height,
                image.bytes.len() / 1024
            ))
            .with_image(image),
            Err(why) => Output::fail(format!("{pose}camera: {why}")),
        }
    }
    fn pose_line(&self) -> String {
        let Some(state) = self.duck.state() else {
            return "pose unknown\n".to_owned();
        };
        let age = self.duck.frame_age().map(|a| format!("{} ms", a.as_millis())).unwrap_or_else(|| "?".to_owned());
        format!(
            "pose x {:+.2} y {:+.2} yaw {:+.2} rad, robot t {:.1} s, frame {age} old\n",
            state.odom.position[0], state.odom.position[1], state.odom.yaw, state.t
        )
    }
}
fn grid_line(grid: &duck_ipc_proto::MapGridResult) -> String {
    let cells: Vec<char> = grid.cells.chars().collect();
    if cells.is_empty() || grid.width == 0 || grid.height == 0 {
        return String::new();
    }
    let share = |wanted: char| cells.iter().filter(|c| **c == wanted).count() * 100 / cells.len();
    format!(
        "grid   {:.1} × {:.1} m, {}×{} cells at {:.2} m, {}% free, {}% occupied\n",
        grid.width as f64 * grid.res_m,
        grid.height as f64 * grid.res_m,
        grid.width,
        grid.height,
        grid.res_m,
        share('.'),
        share('#')
    )
}
args! { default SeeArgs {
        /// Trunk-forward metres; omit all three to use current gaze.
        x: Option<f64>,
        /// Metres left.
        y: Option<f64>,
        /// Metres above trunk origin.
        z: Option<f64>,
        /// Extra neck pitch in radians.
        neck_pitch: Option<f64>,
    }
    default ObserveArgs {
        /// Return structured JSON instead of text.
        json: bool,
    }
    default HeadArgs {
        /// Neck pitch radians.
        neck_pitch: Option<f64>,
        /// Head pitch radians.
        head_pitch: Option<f64>,
        /// Head yaw radians.
        head_yaw: Option<f64>,
        /// Head roll radians.
        head_roll: Option<f64>,
        /// Arrival rate 0..1.
        alpha: Option<f64>,
    }
    default WhereArgs {
        /// odom (default) or map.
        frame: Option<String>,
    }
}
