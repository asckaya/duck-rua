use std::sync::Arc;

use agentd_core::Observation;

use super::{Output, Tools};
use crate::vision::Eyeball;

/// What every face says when the daemon has not published a state frame yet.
pub const NO_OBSERVATION_TEXT: &str = "no robot.state frame yet — robotd may be up without a \
    policy loaded, or the link may be down";

impl Tools {
    // ── looking ──────────────────────────────────────────────────────────────

    /// Everything cheap, in one read. Never moves the robot.
    pub async fn observe(&self) -> Output {
        match self.observation().await {
            Some(observation) => Output::ok(format!(
                "{}{}",
                observation.summary(),
                self.tof_line(observation.front_m).await
            )),
            None => Output::fail(NO_OBSERVATION_TEXT),
        }
    }

    /// What the depth sensor sees, as a line `observe` appends.
    ///
    /// Read from the live subscription, so it never waits: the panel's process has been reading
    /// at 15 Hz since it started, and a tool call that blocked on a frame would make `observe`
    /// slower than the pose it reports.
    async fn tof_line(&self, front_m: Option<f64>) -> String {
        self.tof.summary(std::time::Duration::ZERO, front_m).await
    }

    /// The same read, still structured. A page wants numbers to draw with; a model wants the
    /// sentence. Both come from one gather, so they cannot disagree about the pose.
    pub async fn observation(&self) -> Option<Observation> {
        self.warm().await;
        Observation::gather(&self.duck, self.voice().capability())
    }

    /// Just the frame and the pose, for a model that only needs to know where it is.
    pub async fn where_is(&self) -> Output {
        self.warm().await;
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

    /// One frame from the head camera.
    pub async fn see(&self) -> Output {
        let pose = self.pose_line();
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
        match self.duck.state() {
            None => "pose unknown\n".to_owned(),
            Some(state) => format!(
                "pose x {:+.2} y {:+.2} yaw {:+.2} rad\n",
                state.odom.position[0], state.odom.position[1], state.odom.yaw
            ),
        }
    }
}
