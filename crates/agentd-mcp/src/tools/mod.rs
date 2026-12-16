use crate::jobs::{JobId, Jobs};
use crate::vision::{Eyeball, Image};
use agentd_core::Tof;
use agentd_core::motion::Report;
use agentd_core::{Duck, Stop, Voice};
use duck_ipc_proto::SoundTag;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
mod body;
mod jobs;
mod look;
mod motion;
mod places;
mod policy;
mod talk;
pub use self::body::{AutonomyArgs, FaceArgs, ModeArgs, PlayArgs, PostureArgs, SettleArgs, VolumeArgs};
pub use self::look::{HeadArgs, NO_OBSERVATION_TEXT, SeeArgs, WhereArgs};
pub use self::motion::{DriveArgs, GotoArgs, ScanArgs, StepArgs};
pub use self::places::PlaceArgs;
pub use self::policy::{PolicyListArgs, PolicyLoadArgs, SkillAddArgs, SkillRemoveArgs, SkillsArgs};
const FIRST_FRAME: Duration = Duration::from_secs(2);
const FIRST_POLICIES: Duration = Duration::from_millis(2500);
macro_rules! args { () => {}; (default $name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? } $($rest:tt)*) => { #[derive(Debug, Clone, Default, serde::Deserialize)] #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))] #[serde(deny_unknown_fields, default)] pub struct $name { $( $(#[$attr])* pub $field: $ty ),* } args!($($rest)*); }; (struct $name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? } $($rest:tt)*) => { #[derive(Debug, Clone, Default, serde::Deserialize)] #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))] #[serde(deny_unknown_fields)] pub struct $name { $( $(#[$attr])* pub $field: $ty ),* } args!($($rest)*); }; }
pub(crate) use args;
#[derive(Debug)]
pub struct Tools {
    duck: Duck,
    voice: std::sync::RwLock<Voice>,
    eyes: std::sync::RwLock<Option<Arc<dyn Eyeball>>>,
    jobs: Jobs,
    tof: Tof,
    places: std::sync::RwLock<Option<std::path::PathBuf>>,
}
impl Tools {
    pub fn new(duck: Duck, voice: Voice, eyes: Option<Arc<dyn Eyeball>>, tof: Tof) -> Self {
        Self {
            duck,
            voice: std::sync::RwLock::new(voice),
            eyes: std::sync::RwLock::new(eyes),
            jobs: Jobs::new(),
            tof,
            places: std::sync::RwLock::new(None),
        }
    }
    pub fn with_places(self, path: std::path::PathBuf) -> Self {
        *self.places.write().expect("places path lock") = Some(path);
        self
    }
    fn places_path(&self) -> Result<std::path::PathBuf, String> {
        match self.places.read().expect("places path lock").clone() {
            Some(path) => Ok(path),
            None => self::places::places_file(),
        }
    }
    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }
    pub fn duck(&self) -> &Duck {
        &self.duck
    }
    pub fn voice(&self) -> Voice {
        self.voice.read().expect("voice lock").clone()
    }
    pub fn tof(&self) -> &Tof {
        &self.tof
    }
    pub fn set_voice(&self, voice: Voice) {
        *self.voice.write().expect("voice lock") = voice;
    }
    pub async fn call(&self, name: &str, args: Value) -> Output {
        macro_rules! dispatch { ($self:ident, $name:ident, $args:ident; $($tool:literal => $method:ident),* $(,)? ; sync $($stool:literal => $smethod:ident),* $(,)?) => { match $name { $($tool => match parsed($tool, $args) { Ok(args) => $self.$method(args).await, Err(output) => output, },)* $($stool => match parsed($stool, $args) { Ok(args) => $self.$smethod(args), Err(output) => output, },)* other => Output::fail(format!("no tool `{other}`. this duck has: {}", crate::catalog::names().join(", "))), } }; }
        if name == "stop" {
            return self.stop().await;
        }
        dispatch!(self, name, args; "observe" => observe_with, "where" => where_is, "see" => see, "head" => head, "scan" => scan, "goto" => goto, "place" => place, "step" => step, "drive" => drive, "act" => act, "speak" => speak, "settle" => settle_body, "play" => play, "face" => face, "volume" => volume, "posture" => posture, "mode" => drive_mode, "autonomy" => autonomy, "wait" => wait, "cancel" => cancel, "skills" => skills, "policy_list" => policy_list, "policy_load" => policy_load, "skill_add" => skill_add, "skill_remove" => skill_remove; sync "say" => say, )
    }
    async fn ready<T: Clone + Send + Sync + 'static>(rx: &mut tokio::sync::watch::Receiver<Option<T>>, wait: Duration) {
        if rx.borrow().is_none() {
            let _ = tokio::time::timeout(wait, rx.wait_for(|v| v.is_some())).await;
        }
    }
    pub(crate) async fn warm(&self) {
        let mut state = self.duck.state_rx();
        Self::ready(&mut state, FIRST_FRAME).await;
        drop(state);
        let mut policies = self.duck.policies_rx();
        Self::ready(&mut policies, FIRST_POLICIES).await;
        drop(policies);
        let mut skills = self.duck.skills_rx();
        Self::ready(&mut skills, FIRST_POLICIES).await;
    }
}
#[derive(Debug, Clone)]
pub struct Output {
    pub text: String,
    pub images: Vec<Image>,
    pub failed: bool,
    pub code: &'static str,
    pub job: Option<JobId>,
    pub report: Option<Report>,
    pub grid: Option<Arc<duck_ipc_proto::MapGridResult>>,
}
impl Output {
    pub fn to_json(&self) -> Value {
        let mut shape = json!({ "text": self.text, "failed": self.failed, "images": images_json(&self.images) });
        if let Some(map) = shape.as_object_mut() {
            if let Some(report) = self.report {
                map.insert("report".to_owned(), json!(report));
            }
            if let Some(grid) = &self.grid {
                map.insert("map".to_owned(), json!(grid.as_ref()));
            }
            if let Some(job) = self.job {
                map.insert("job".to_owned(), json!(job));
            }
            map.insert("code".to_owned(), json!(self.code));
        }
        shape
    }
    pub fn ok(text: impl Into<String>) -> Self {
        Self { text: text.into(), images: Vec::new(), failed: false, code: "ok", job: None, report: None, grid: None }
    }
    pub fn fail(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            code: Self::classify(&text),
            text,
            images: Vec::new(),
            failed: true,
            job: None,
            report: None,
            grid: None,
        }
    }
    pub(crate) fn classify(text: &str) -> &'static str {
        let said = text.trim_start();
        let lower = said.to_ascii_lowercase();
        if said.starts_with("the duck refused") || lower.contains("was refused") || lower.contains("refused: ") {
            "refused"
        } else if lower.starts_with("bad arguments")
            || lower.contains(" off the scale")
            || lower.contains(" is outside ")
            || lower.contains("no skill")
            || lower.contains("no sound")
            || lower.contains("no place")
        {
            "invalid"
        } else if lower.contains("no camera")
            || lower.contains("error sending request")
            || lower.contains("no depth sensor")
            || lower.contains("no telemetry")
            || lower.contains("has not published")
            || lower.contains("no speaker")
            || lower.contains("could not speak")
            || lower.contains("nothing to say")
            || lower.contains("no map")
            || lower.contains("mapd")
        {
            "unavailable"
        } else if lower.contains("timed out") || lower.contains("did not answer") {
            "timeout"
        } else {
            "failed"
        }
    }
    pub(crate) fn with_image(mut self, image: Image) -> Self {
        self.images.push(image);
        self
    }
    pub(crate) fn with_images(mut self, images: Vec<Image>) -> Self {
        self.images.extend(images);
        self
    }
    pub fn motion(reached: bool, text: String) -> Self {
        let mut output = Self::ok(text);
        output.failed = !reached;
        output.code = if reached { "ok" } else { "not_reached" };
        output
    }
    pub fn with_report(mut self, report: Report) -> Self {
        self.report = Some(report);
        self
    }
    pub fn with_job(mut self, job: JobId) -> Self {
        self.job = Some(job);
        self
    }
    pub fn with_grid(mut self, grid: Arc<duck_ipc_proto::MapGridResult>) -> Self {
        self.grid = Some(grid);
        self
    }
}
#[cfg(feature = "camera")]
fn images_json(images: &[Image]) -> Vec<Value> {
    images.iter().map(|image| json!({ "mime": image.mime, "data_base64": crate::vision::encode(image) })).collect()
}
#[cfg(not(feature = "camera"))]
fn images_json(images: &[Image]) -> Vec<Value> {
    if images.is_empty() { Vec::new() } else { vec![json!({ "count": images.len() })] }
}
#[allow(clippy::result_large_err)]
fn parsed<T: DeserializeOwned>(name: &str, args: Value) -> Result<T, Output> {
    let args = if args.is_null() { Value::Object(Default::default()) } else { args };
    serde_json::from_value(args).map_err(|error| Output::fail(format!("bad arguments for `{name}`: {error}")))
}
pub(crate) fn explain(report: &Report) -> String {
    match report.stop {
        Stop::Reached => "reached".to_owned(),
        other => format!("{} — {}", other.as_str(), other.hint()),
    }
}
pub const SOUNDS: [&str; 8] = ["alarm", "greet", "inquire", "peck", "chirp", "coo", "wheee", "bwep"];
pub(crate) fn told(accepted: bool, reason: Option<String>, said: impl FnOnce() -> String) -> Result<String, String> {
    if accepted {
        Ok(said())
    } else {
        Err(format!("the duck refused: {}", reason.unwrap_or_else(|| "it did not say why".to_owned())))
    }
}
pub(crate) fn sound_tag(name: &str) -> Option<SoundTag> {
    serde_json::from_value(serde_json::Value::String(name.trim().to_ascii_lowercase())).ok()
}
pub(crate) fn report_text(report: &Report) -> String {
    format!(
        "{}\nerr {:.3} m, {:.0}°, {:.1} s, {} frames, travelled {:.3} m",
        explain(report),
        report.err_m,
        report.err_yaw_rad.to_degrees(),
        report.elapsed_ms as f64 / 1000.0,
        report.samples,
        report.travelled_m
    )
}
args! { struct ActArgs {
        /// Skill name from `observe`.
        skill: String,
        /// Optional policy twist target [x,y,z].
        command: Option<[f64; 3]>,
    }
    struct SayArgs {
        /// Sound name.
        tag: String,
    }
    struct SpeakArgs {
        /// Text to say.
        text: String,
    }
}
args! { default WaitArgs {
        /// Job id; omit for the next finished job.
        job: Option<JobId>,
        /// Timeout in seconds, 1 to 300.
        timeout_s: Option<f64>,
    }
}
args! { default CancelArgs {
        /// Job id; omit to cancel all and stop.
        job: Option<JobId>,
    }
}
#[cfg(test)]
mod code_tests {
    use super::Output;
    #[test]
    fn the_reason_is_stable_for_a_reward() {
        assert_eq!(Output::classify("the duck refused: fallen"), "refused");
        assert_eq!(Output::classify("bad arguments for `goto`: missing x"), "invalid");
        assert_eq!(Output::classify("no skill `dance` on this duck"), "invalid");
        assert_eq!(Output::classify("this duck has no camera"), "unavailable");
        assert_eq!(Output::classify("camera: http://x: error sending request"), "unavailable");
        assert_eq!(Output::classify("step timed out after 2 s"), "timeout");
        assert_eq!(Output::classify("something else went wrong"), "failed");
        assert_eq!(Output::ok("fine").code, "ok");
        assert_eq!(Output::motion(false, "gave up".to_owned()).code, "not_reached");
    }
}
