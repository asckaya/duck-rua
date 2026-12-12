//! The tools, as plain Rust.
//!
//! Nothing here knows about MCP. The transport wraps these; the tests call them directly. That
//! split is what lets the same verbs be reachable from a shell, from an MCP client, and
//! from the voice bridge without three drifting implementations.
//!
//! The discipline every tool obeys:
//!
//! - **every motion has an end** — a target, a duration, or a refusal, never "go until further
//!   notice";
//! - **a failure says why** — the `Stop` reason plus a hint, so the model's next move is
//!   informed rather than guessed;
//! - **skill names come from the daemon** — `robot.policies` is the only authority on which
//!   skills exist, because which skills exist is configuration now.

use std::sync::Arc;
use std::time::Duration;

use agentd_core::Tof;
use agentd_core::motion::Report;
use agentd_core::{Duck, Stop, Voice};
use duck_ipc_proto::SoundTag;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::jobs::{JobId, Jobs};
use crate::vision::{Eyeball, Image};

mod body;
mod jobs;
mod look;
mod motion;
mod places;
mod talk;

pub use self::body::{
    AutonomyArgs, FaceArgs, ModeArgs, PlayArgs, PostureArgs, SettleArgs, VolumeArgs,
};
pub use self::look::{HeadArgs, NO_OBSERVATION_TEXT, SeeArgs, WhereArgs};
pub use self::motion::{DriveArgs, GotoArgs, ScanArgs, StepArgs};
pub use self::places::PlaceArgs;

/// Bounds on waiting for the two things a fresh connection does not have yet. Same figures as
/// the CLI, for the same reason: the robot is answering, so "nothing yet" is not an answer.
const FIRST_FRAME: Duration = Duration::from_secs(2);
const FIRST_POLICIES: Duration = Duration::from_millis(2500);

/// The verbs, bound to one robot.
#[derive(Debug)]
pub struct Tools {
    duck: Duck,
    /// Swappable: the panel can point the ears and the mouth at a different server while the
    /// process runs, and `observe` reports the voice that is answering now.
    voice: std::sync::RwLock<Voice>,
    /// Swappable: the panel can change where pictures come from while the process runs. A plain
    /// `RwLock` is enough — the lock is only ever held to clone an `Arc`.
    eyes: std::sync::RwLock<Option<Arc<dyn Eyeball>>>,
    /// Motions outlive the call that starts them: one lease, a queue, and a handle per motion.
    jobs: Jobs,
    /// The head's depth sensor, which is a second daemon on a second socket. Held here so
    /// `observe` and the panel read the same last frame: two subscriptions would be two answers
    /// to one question.
    tof: Tof,
    /// Where named places are kept. `None` is `$XDG_CACHE_HOME/agentd/places.json`; a test (or a
    /// second profile) can point it elsewhere.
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

    /// Keep this process's places somewhere else.
    pub fn with_places(self, path: std::path::PathBuf) -> Self {
        if let Ok(mut places) = self.places.write() {
            *places = Some(path);
        }
        self
    }

    fn places_path(&self) -> Result<std::path::PathBuf, String> {
        match self.places.read().ok().and_then(|path| path.clone()) {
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

    /// The ears and mouth, cloned out of the lock: a `Clone` of `Voice` is two `Arc` bumps, and
    /// holding the lock across a network call would make the panel's status line wait for a TTS
    /// request.
    pub fn voice(&self) -> Voice {
        self.voice
            .read()
            .map(|voice| voice.clone())
            .unwrap_or_else(|_| Voice::silent())
    }

    /// The head's depth sensor.
    pub fn tof(&self) -> &Tof {
        &self.tof
    }

    pub fn set_voice(&self, voice: Voice) {
        if let Ok(mut held) = self.voice.write() {
            *held = voice;
        }
    }

    /// Run a tool by name, with arguments straight off the wire.
    ///
    /// Both the name and the arguments come from outside — a language model, a web page, an
    /// MCP client — so neither is trusted. An unknown name and a malformed argument each
    /// produce a sentence the caller can act on, because "tool crashed" teaches a model
    /// nothing and tends to make it retry the same mistake.
    pub async fn call(&self, name: &str, args: Value) -> Output {
        match name {
            "observe" => match parsed("observe", args) {
                Ok(args) => self.observe_with(args).await,
                Err(output) => output,
            },
            "where" => match parsed("where", args) {
                Ok(args) => self.where_is(args).await,
                Err(output) => output,
            },
            "see" => match parsed("see", args) {
                Ok(args) => self.see(args).await,
                Err(output) => output,
            },
            "head" => match parsed("head", args) {
                Ok(args) => self.head(args).await,
                Err(output) => output,
            },
            "stop" => self.stop().await,
            "scan" => match parsed("scan", args) {
                Ok(args) => self.scan(args).await,
                Err(output) => output,
            },
            "goto" => match parsed("goto", args) {
                Ok(args) => self.goto(args).await,
                Err(output) => output,
            },
            "place" => match parsed("place", args) {
                Ok(args) => self.place(args).await,
                Err(output) => output,
            },
            "step" => match parsed("step", args) {
                Ok(args) => self.step(args).await,
                Err(output) => output,
            },
            "drive" => match parsed("drive", args) {
                Ok(args) => self.drive(args).await,
                Err(output) => output,
            },
            "act" => match parsed("act", args) {
                Ok(args) => self.act(args).await,
                Err(output) => output,
            },
            "say" => match parsed("say", args) {
                Ok(args) => self.say(args),
                Err(output) => output,
            },
            "speak" => match parsed("speak", args) {
                Ok(args) => self.speak(args).await,
                Err(output) => output,
            },
            "settle" => match parsed("settle", args) {
                Ok(args) => self.settle_body(args).await,
                Err(output) => output,
            },
            "play" => match parsed("play", args) {
                Ok(args) => self.play(args).await,
                Err(output) => output,
            },
            "face" => match parsed("face", args) {
                Ok(args) => self.face(args).await,
                Err(output) => output,
            },
            "volume" => match parsed("volume", args) {
                Ok(args) => self.volume(args).await,
                Err(output) => output,
            },
            "posture" => match parsed("posture", args) {
                Ok(args) => self.posture(args).await,
                Err(output) => output,
            },
            "mode" => match parsed("mode", args) {
                Ok(args) => self.drive_mode(args).await,
                Err(output) => output,
            },
            "autonomy" => match parsed("autonomy", args) {
                Ok(args) => self.autonomy(args).await,
                Err(output) => output,
            },
            "wait" => match parsed("wait", args) {
                Ok(args) => self.wait(args).await,
                Err(output) => output,
            },
            "cancel" => match parsed("cancel", args) {
                Ok(args) => self.cancel(args).await,
                Err(output) => output,
            },
            other => Output::fail(format!(
                "no tool `{other}`. this duck has: {}",
                crate::catalog::names().join(", ")
            )),
        }
    }

    /// Give the first frames a moment.
    ///
    /// A tool call on a fresh connection is usually the first thing a client does, and returning
    /// "no telemetry" for a robot that is answering within 50 ms teaches the model to distrust
    /// `observe` at exactly the moment it is most useful.
    pub(crate) async fn warm(&self) {
        let mut state = self.duck.state_rx();
        let have_state = state.borrow().is_some();
        if !have_state {
            let _ = tokio::time::timeout(FIRST_FRAME, state.wait_for(|s| s.is_some())).await;
        }
        drop(state);

        let mut policies = self.duck.policies_rx();
        let have_policies = policies.borrow().is_some();
        if !have_policies {
            let _ = tokio::time::timeout(FIRST_POLICIES, policies.wait_for(|p| p.is_some())).await;
        }
        drop(policies);

        // The skill list arrives on its own poll, and it is the one `act` is read against: a
        // `do` refused here is a refusal the robot never saw.
        let mut skills = self.duck.skills_rx();
        let have_skills = skills.borrow().is_some();
        if !have_skills {
            let _ = tokio::time::timeout(FIRST_POLICIES, skills.wait_for(|s| s.is_some())).await;
        }
    }
}

// ── results ──────────────────────────────────────────────────────────────────

/// What a tool returns: prose a model can read, and pictures if there are any.
#[derive(Debug, Clone)]
pub struct Output {
    pub text: String,
    pub images: Vec<Image>,
    pub failed: bool,
    /// The job a motion started, if this output is the receipt for one.
    pub job: Option<JobId>,
    /// The numbers behind the sentence, when the tool produced any.
    ///
    /// Kept out of `text` on purpose: a model reads the sentence, a page draws the report, and
    /// neither should have to parse the other.
    pub report: Option<Report>,
    /// The occupancy grid behind the map line, when `mapd` answered one. A model never reads the
    /// cells; the panel draws them, and the terminal gets the summary in `text`. Shared with the
    /// `Map` client rather than copied: a grid is a few thousand characters, and every tool result
    /// would carry its own copy.
    pub grid: Option<std::sync::Arc<duck_ipc_proto::MapGridResult>>,
}

impl Output {
    /// The one wire shape for a tool result, shared by the panel, the SSE stream and the terminal.
    ///
    /// Pictures travel as `{mime, data_base64}`, not as a count: a page that says "look" and then
    /// shows a number is the one place where summarising costs the whole answer. Compiled out
    /// when nothing can decode an image, where the count is all there is.
    pub fn to_json(&self) -> Value {
        let mut shape = json!({
            "text": self.text,
            "failed": self.failed,
            "images": images_json(&self.images),
        });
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
        }
        shape
    }

    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
            failed: false,
            job: None,
            report: None,
            grid: None,
        }
    }

    pub fn fail(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
            failed: true,
            job: None,
            report: None,
            grid: None,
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

    /// A motion result: the same words in the text and in the status, so a caller reading
    /// either gets the same answer.
    pub fn motion(reached: bool, text: String) -> Self {
        let mut output = Self::ok(text);
        output.failed = !reached;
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

    pub fn with_grid(mut self, grid: std::sync::Arc<duck_ipc_proto::MapGridResult>) -> Self {
        self.grid = Some(grid);
        self
    }
}

/// The pictures of a result, in the shape every consumer expects.
#[cfg(feature = "camera")]
fn images_json(images: &[Image]) -> Vec<Value> {
    images
        .iter()
        .map(|image| {
            json!({
                "mime": image.mime,
                "data_base64": crate::vision::encode(image),
            })
        })
        .collect()
}

#[cfg(not(feature = "camera"))]
fn images_json(images: &[Image]) -> Vec<Value> {
    if images.is_empty() {
        Vec::new()
    } else {
        // Counting is all we can say; a caller that needs the bytes has to enable the camera.
        vec![json!({ "count": images.len() })]
    }
}

/// Parse a tool's arguments, turning a schema mismatch into something readable.
fn parsed<T: DeserializeOwned>(name: &str, args: Value) -> Result<T, Output> {
    let args = if args.is_null() {
        Value::Object(Default::default())
    } else {
        args
    };
    serde_json::from_value(args)
        .map_err(|error| Output::fail(format!("bad arguments for `{name}`: {error}")))
}

/// One line for a finished motion: what happened, or why it did not.
pub(crate) fn explain(report: &Report) -> String {
    match report.stop {
        Stop::Reached => "reached".to_owned(),
        other => format!("{} — {}", other.as_str(), other.hint()),
    }
}

/// The voice bank, in the order the daemon spells it.
pub const SOUNDS: [&str; 8] = [
    "alarm", "greet", "inquire", "peck", "chirp", "coo", "wheee", "bwep",
];

/// A sound name, parsed by the type that owns the spelling rather than by a second `match` that
/// could drift from it. Case and surrounding space are forgiven; nothing else is.
/// A daemon answer that may be a refusal, turned into the sentence a model can act on.
pub(crate) fn told(
    accepted: bool,
    reason: Option<String>,
    said: impl FnOnce() -> String,
) -> Result<String, String> {
    if accepted {
        Ok(said())
    } else {
        Err(format!(
            "the duck refused: {}",
            reason.unwrap_or_else(|| "it did not say why".to_owned())
        ))
    }
}

pub(crate) fn sound_tag(name: &str) -> Option<SoundTag> {
    let folded = name.trim().to_ascii_lowercase();
    serde_json::from_value(serde_json::Value::String(folded)).ok()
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

// ── arguments ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ActArgs {
    /// A skill name from `observe`, exactly as the daemon spells it.
    pub skill: String,
    /// The twist this run's network is fed, in place of the skill's stored constant: three
    /// numbers whose meaning is the policy's own (the object grasp reads the object's place on
    /// the floor, `[x, y, 0]` in metres from the trunk). Refused for a skill that declares no
    /// range, and refused outside it.
    pub command: Option<[f64; 3]>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SayArgs {
    /// alarm, greet, inquire, peck, chirp, coo, wheee, bwep.
    pub tag: String,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpeakArgs {
    /// What to say, in the language the speaker knows. One or two sentences.
    pub text: String,
}

/// Which motion to collect.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct WaitArgs {
    /// The job to wait for. Omit it to wait for whatever finishes next.
    pub job: Option<JobId>,
    /// How long to wait, in seconds, 1 to 300. Default: until the job ends.
    ///
    /// A job longer than a couple of minutes is usually a bad instruction rather than a slow
    /// duck, so the default has an upper bound rather than none — but it is the motion's own
    /// budget, not a guess. Ten metres is ninety seconds of walking; twenty was a number that
    /// made honest arrivals look like timeouts.
    pub timeout_s: Option<f64>,
}

/// Which motion to cancel.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CancelArgs {
    /// The job to cancel. Omit it to cancel everything and stop the duck.
    pub job: Option<JobId>,
}
