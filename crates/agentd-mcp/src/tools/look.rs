use std::sync::Arc;
use std::time::Duration;

use agentd_core::Observation;
use duck_ipc_proto::{HeadParams, LookParams};
use serde::Deserialize;

use super::{Output, Tools};
use crate::vision::Eyeball;

/// What every face says when the daemon has not published a state frame yet.
pub const NO_OBSERVATION_TEXT: &str = "no robot.state frame yet — robotd may be up without a \
    policy loaded, or the link may be down";

/// How long the head is given to travel before the shutter. The daemon answers `robot.look` with
/// the joints it was sent to; the servos take about this long to arrive.
const HEAD_SETTLE: Duration = Duration::from_millis(400);

impl Tools {
    // ── looking ──────────────────────────────────────────────────────────────

    /// Everything cheap, in one read. Never moves the robot.
    pub async fn observe(&self) -> Output {
        self.observe_with(ObserveArgs::default()).await
    }

    /// The same read, in the shape asked for.
    ///
    /// The sentence is what a model reads; the JSON is what a verifier reads. Both come from one
    /// `Observation`, so a reward that parses the JSON and a policy that reads the sentence can
    /// never be looking at different facts.
    pub async fn observe_with(&self, args: ObserveArgs) -> Output {
        match self.observation().await {
            Some(observation) if args.json => match serde_json::to_string(&observation) {
                Ok(json) => Output::ok(json),
                Err(error) => Output::fail(format!("could not serialise the observation: {error}")),
            },
            Some(observation) => {
                let mut output = Output::ok(format!(
                    "{}{}{}",
                    observation.summary(),
                    self.tof_line(observation.front_m).await,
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

    /// The depth sensor, as a line `observe` appends. Never waits: the subscription has been
    /// running since the process started.
    async fn tof_line(&self, front_m: Option<f64>) -> String {
        self.tof.summary(Duration::ZERO, front_m).await
    }

    /// The map, as the lines `observe` appends — absent when the robot has no `mapd`.
    async fn map_line(&self) -> String {
        match self.duck.map() {
            None => String::new(),
            Some(map) => {
                let mut line = map.summary(Duration::ZERO).await;
                if let Some(grid) = map.grid() {
                    line.push_str(&grid_line(&grid));
                }
                line
            }
        }
    }

    /// The same read, still structured.
    pub async fn observation(&self) -> Option<Observation> {
        self.warm().await;
        Observation::gather(&self.duck, self.voice().capability())
    }

    /// The pose, in the frame asked for.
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
            "frame {}\nx {:+.3}  y {:+.3}  yaw {:+.2} rad ({:+.0}°)\n\
             origin: where the duck was when robotd started; contact odometry, it drifts",
            observation.frame,
            pose.x,
            pose.y,
            pose.yaw,
            pose.yaw.to_degrees()
        ))
    }

    /// The map frame: survives reboots, and says when the robot does not know where it is.
    async fn where_in_map(&self) -> Output {
        let Some(map) = self.duck.map() else {
            return Output::fail(
                "this robot has no mapd: there is no map frame, only `odom`".to_owned(),
            );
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

    /// Point the tools at a different camera, or at none.
    pub fn set_eyes(&self, eyes: Option<Arc<dyn Eyeball>>) {
        if let Ok(mut current) = self.eyes.write() {
            *current = eyes;
        }
    }

    /// Whatever the camera is right now, cloned out of the lock.
    pub(crate) fn eyes(&self) -> Option<Arc<dyn Eyeball>> {
        self.eyes.read().ok().and_then(|eyes| eyes.clone())
    }

    /// One frame from the head camera, optionally after aiming the head at a point.
    /// The head's four joints, straight. `robot.look` aims; this is the joint values themselves.
    pub async fn head(&self, args: HeadArgs) -> Output {
        self.warm().await;
        let wanted = [
            args.neck_pitch,
            args.head_pitch,
            args.head_yaw,
            args.head_roll,
        ];
        if wanted.iter().all(Option::is_none) {
            return Output::fail(
                "`head` needs at least one of `neck_pitch`, `head_pitch`, `head_yaw`, `head_roll` (radians)",
            );
        }
        if wanted
            .iter()
            .flatten()
            .any(|angle| !angle.is_finite() || angle.abs() > std::f64::consts::PI)
        {
            return Output::fail("head angles are radians, and finite");
        }
        // Omitted joints keep where they are: a target of all four absolute angles, not a delta.
        let mut current = [0.0; 4];
        if let (Some(state), Some(model)) = (self.duck.state(), self.duck.model()) {
            for (index, name) in model.head_joints.iter().enumerate() {
                let slot = match name.as_str() {
                    "neck_pitch" => 0,
                    "head_pitch" => 1,
                    "head_yaw" => 2,
                    "head_roll" => 3,
                    _ => continue,
                };
                if let Some(angle) = state.head.get(index) {
                    current[slot] = *angle;
                }
            }
        }
        let target: Vec<f64> = wanted
            .iter()
            .enumerate()
            .map(|(slot, value)| value.unwrap_or(current[slot]))
            .collect();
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
            Err(error) => Output::fail(format!("could not move the head: {error}")),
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
                match self
                    .duck
                    .look(LookParams {
                        x,
                        y,
                        z,
                        neck_pitch: args.neck_pitch.unwrap_or(0.0),
                    })
                    .await
                {
                    Ok(reached) => {
                        // The joints are commanded, the servos are not there yet.
                        tokio::time::sleep(HEAD_SETTLE).await;
                        Some(format!(
                            "aimed at {x:+.2}, {y:+.2}, {z:+.2} m{}; ",
                            if reached.clamped {
                                " (out of reach: this is the closest gaze)"
                            } else {
                                ""
                            }
                        ))
                    }
                    Err(error) => {
                        return Output::fail(format!("{pose}could not aim the head: {error}"));
                    }
                }
            }
            _ => {
                return Output::fail(
                    "an aim needs all three of `x`, `y`, `z` (trunk frame, metres; z is above the \
                     trunk, the floor is about 0.12 m below it)",
                );
            }
        };
        let pose = format!("{pose}{}", aimed.as_deref().unwrap_or(""));
        match self.eyes() {
            None => Output::fail(format!(
                "{pose}no camera configured: this process was started without a frame source"
            )),
            Some(eyes) => match eyes.capture().await {
                Ok(image) => Output::ok(format!(
                    "{pose}head camera, {}x{}, {} kB",
                    image.width,
                    image.height,
                    image.bytes.len() / 1024
                ))
                .with_image(image),
                Err(why) => Output::fail(format!("{pose}camera: {why}")),
            },
        }
    }

    fn pose_line(&self) -> String {
        let Ok(state) = self.duck.state().ok_or(()) else {
            return "pose unknown\n".to_owned();
        };
        let age = self
            .duck
            .frame_age()
            .map(|age| format!("{} ms", age.as_millis()))
            .unwrap_or_else(|| "?".to_owned());
        format!(
            "pose x {:+.2} y {:+.2} yaw {:+.2} rad, robot t {:.1} s, frame {age} old\n",
            state.odom.position[0], state.odom.position[1], state.odom.yaw, state.t
        )
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct SeeArgs {
    /// Where to look, trunk frame: metres forward of the trunk origin. Omit all three to
    /// photograph wherever the head already points.
    pub x: Option<f64>,
    /// Metres to the duck's left.
    pub y: Option<f64>,
    /// Metres above the trunk origin. The floor is about 0.12 m below it.
    pub z: Option<f64>,
    /// Extra neck pitch, radians. Omitted is level.
    pub neck_pitch: Option<f64>,
}

/// The occupancy grid, as one line: how big the map is and how much of it is known. The cells
/// themselves go to the panel, which draws them; a model reads this sentence.
fn grid_line(grid: &duck_ipc_proto::MapGridResult) -> String {
    let cells: Vec<char> = grid.cells.chars().collect();
    if cells.is_empty() || grid.width == 0 || grid.height == 0 {
        return String::new();
    }
    let share =
        |wanted: char| cells.iter().filter(|cell| **cell == wanted).count() * 100 / cells.len();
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

/// Parameters of `observe`.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct ObserveArgs {
    /// Return the structured observation as JSON instead of the sentence.
    ///
    /// For a verifier, not for a model: the same facts, with numbers a program can read.
    pub json: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct HeadArgs {
    /// Neck pitch, radians. Omitted keeps the joint where it is.
    pub neck_pitch: Option<f64>,
    /// Head pitch, radians.
    pub head_pitch: Option<f64>,
    /// Head yaw, radians.
    pub head_yaw: Option<f64>,
    /// Head roll, radians.
    pub head_roll: Option<f64>,
    /// How fast to arrive, 0..1. Omitted uses the daemon's shared rate.
    pub alpha: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct WhereArgs {
    /// `odom` (default) or `map`. The map frame survives reboots but needs `mapd`.
    pub frame: Option<String>,
}
