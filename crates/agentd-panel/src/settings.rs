//! The settings and status routes: what the page reads, and what it may change.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use agentd_config::{AsrConfig, CameraConfig, LlmConfig, TtsConfig};
use agentd_mcp::think::{Brain, Llm};

use crate::depth::Depth;
use crate::state::{Panel, camera_from, view_from};

pub(crate) async fn status(State(panel): State<Panel>) -> Json<Value> {
    let shared = panel.shared.read().await;
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "llm": shared.brain.is_some(),
        "model": shared.note,
        "camera": shared.camera.is_some(),
        "view": shared.view.is_some(),
        "asr": shared.config.asr.is_set(),
        // Who is on the other end of `/api/mic`. Zero means an open microphone nobody reads.
        "ears": panel.audio.listeners(),
        "tts": shared.config.tts.is_set(),
        // Whether a sentence would come out of *this* robot's speaker rather than a browser.
        // The page asks before it decides to play anything itself.
        "speaker": !shared.config.tts.play.trim().is_empty(),
        "asr_model": shared.config.asr.model,
        "tts_model": shared.config.tts.model,
        "tts_voice": shared.config.tts.voice,
        "tools": agentd_mcp::catalog::names(),
        "config_path": shared.path.display().to_string(),
    }))
}

/// The head's depth sensor, as the last frame plus what it is doing.
///
/// Cells carry the interpretation, not the raw status bytes: `{"m":0.42}` is a range in metres,
/// `{"none":true}` is the sensor saying nothing was in range, and `{"failed":7}` is a measurement
/// that failed with that status. A page that re-derived this from `distance_mm` and `status`
/// would be a second copy of ST's table waiting to disagree with the first.
pub(crate) async fn tof(State(panel): State<Panel>) -> Json<Depth> {
    let sensor = panel.tools.tof();
    let health = sensor.health();
    let reading = sensor.latest();
    Json(Depth::of(reading.as_deref(), &health, sensor.socket()))
}

/// The skills this particular duck has, read from the daemon at request time.
///
/// A page that hardcodes them is a page that grows buttons which do nothing after a policy
/// update — the exact bug that left three dead buttons in the xiaozhi config.
pub(crate) async fn skills(State(panel): State<Panel>) -> Json<Value> {
    let skills = panel.tools.duck().skills();
    Json(json!({ "skills": skills }))
}

#[derive(serde::Serialize)]
pub(crate) struct StateBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    observation: Option<agentd_core::Observation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<&'static str>,
    failed: bool,
}

pub(crate) async fn state(State(panel): State<Panel>) -> Json<StateBody> {
    // Both halves on purpose: the page draws with the observation and shows the sentence only
    // when there is nothing to draw, so a duck with no frames is visible rather than blank.
    // Typed rather than `json!`: the observation is the largest thing this server sends, and
    // building a `Value` tree out of it only to serialise the tree again is two passes for one
    // answer, once per client per second.
    Json(match panel.tools.observation().await {
        Some(observation) => StateBody {
            observation: Some(observation),
            text: None,
            failed: false,
        },
        None => StateBody {
            observation: None,
            text: Some(agentd_mcp::tools::NO_OBSERVATION_TEXT),
            failed: true,
        },
    })
}

pub(crate) async fn read_config(State(panel): State<Panel>) -> Json<Value> {
    let shared = panel.shared.read().await;
    Json(json!({
        "config": shared.config.redacted(),
        "path": shared.path.display().to_string(),
    }))
}

#[derive(Debug, Deserialize)]
pub(crate) struct ConfigUpdate {
    #[serde(default)]
    llm: Option<LlmUpdate>,
    #[serde(default)]
    camera: Option<CameraUpdate>,
    #[serde(default)]
    view: Option<ViewUpdate>,
    #[serde(default)]
    asr: Option<AsrUpdate>,
    #[serde(default)]
    tts: Option<TtsUpdate>,
}

#[derive(Debug, Deserialize)]
struct AsrUpdate {
    #[serde(default)]
    base: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TtsUpdate {
    #[serde(default)]
    base: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    voice: String,
    #[serde(default)]
    format: String,
}

#[derive(Debug, Deserialize)]
struct LlmUpdate {
    #[serde(default)]
    base: String,
    #[serde(default)]
    model: String,
    /// Absent or `null` keeps the stored key; `""` clears it.
    #[serde(default)]
    key: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ViewUpdate {
    #[serde(default)]
    host: String,
    #[serde(default)]
    width: u32,
}

#[derive(Debug, Deserialize)]
struct CameraUpdate {
    #[serde(default)]
    url: String,
    #[serde(default)]
    width: u32,
    /// The pane's own switch, so a person can compare a clean frame with a cheap one.
    #[serde(default)]
    degrade: bool,
}

/// Save what the settings pane sent, apply it, and say whether the conversation was reset.
///
/// A model change has to reset: the transcript holds tool calls from the old model, and half a
/// conversation attributed to a model that is no longer there is worse than a fresh one.
pub(crate) async fn write_config(
    State(panel): State<Panel>,
    Json(update): Json<ConfigUpdate>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut shared = panel.shared.write().await;
    let mut config = shared.config.clone();

    if let Some(llm) = update.llm {
        let base = llm.base.trim().to_owned();
        if !base.is_empty() && !base.starts_with("http") {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("the base URL should start with http: `{base}`"),
            ));
        }
        // A key belongs to the base it was entered for. Sending the same key to a different
        // URL is how `POST /api/config {"llm":{"base":"http://elsewhere/v1"}}` would walk a
        // stored secret off the robot: the page leaves the field alone, we keep the key, and the
        // next "test connection" attaches it to somebody's server. So a changed base with no new
        // key clears the key and asks for it again.
        let key = match llm.key {
            // The page sends nothing at all when the field was left alone.
            None if base == config.llm.base => config.llm.key,
            None => None,
            Some(key) if key.is_empty() => None,
            Some(key) => Some(key),
        };
        config.llm = LlmConfig {
            base,
            model: llm.model.trim().to_owned(),
            key,
        };
    }

    if let Some(camera) = update.camera {
        config.camera = CameraConfig {
            url: camera.url.trim().to_owned(),
            width: camera.width.clamp(64, 1280),
            degrade: camera.degrade,
        };
    }
    if let Some(view) = update.view {
        config.view = agentd_config::ViewConfig {
            host: view.host.trim().to_owned(),
            width: view.width.clamp(64, 1280),
        };
    }

    if let Some(asr) = update.asr {
        let base = asr.base.trim().to_owned();
        if !base.is_empty() && !base.starts_with("http") {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("the speech-recognition base URL should start with http: `{base}`"),
            ));
        }
        config.asr = AsrConfig {
            model: asr.model.trim().to_owned(),
            // Same rule as the model key: a secret belongs to the endpoint it was typed for.
            key: match asr.key {
                None if base == config.asr.base => config.asr.key,
                None => None,
                Some(key) if key.is_empty() => None,
                Some(key) => Some(key),
            },
            base,
            language: asr
                .language
                .map(|language| language.trim().to_owned())
                .filter(|language| !language.is_empty()),
        };
    }

    if let Some(tts) = update.tts {
        let base = tts.base.trim().to_owned();
        if !base.is_empty() && !base.starts_with("http") {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("the speech base URL should start with http: `{base}`"),
            ));
        }
        let voice = tts.voice.trim().to_owned();
        let same_base = base == config.tts.base;
        config.tts = TtsConfig {
            base,
            model: tts.model.trim().to_owned(),
            key: match tts.key {
                None if same_base => config.tts.key,
                None => None,
                Some(key) if key.is_empty() => None,
                Some(key) => Some(key),
            },
            voice: if voice.is_empty() {
                config.tts.voice
            } else {
                voice
            },
            format: if tts.format.trim().is_empty() {
                config.tts.format
            } else {
                tts.format.trim().to_lowercase()
            },
            // Not in the settings form: the rate a stream is sampled at is a property of the
            // server, and asking a person to type it is asking them to guess wrong.
            sample_rate: config.tts.sample_rate,
            play: config.tts.play.clone(),
        };
    }

    let encoded = config.redacted();
    let saved = config.save(&shared.path);

    // Apply regardless of whether the file could be written: a robot on a read-only filesystem
    // should still accept the settings for this run, and say that they will not survive a
    // restart — the alternative is a settings pane that silently does nothing.
    let changed_model = config.llm != shared.config.llm;
    let camera = camera_from(&config.camera);
    // `see` and the panel's picture must come from the same place, or a model frames a shot the
    // page cannot show.
    panel.tools.set_eyes(camera.clone());
    shared.camera = camera;
    shared.view = view_from(&config.view);
    let rebuilt = Llm::from_config(&config, None, None);
    shared.note = match &rebuilt {
        Ok(Some(llm)) => llm.describe(),
        Ok(None) => "no model configured".to_owned(),
        Err(error) => error.clone(),
    };
    shared.brain = rebuilt.ok().flatten().map(|llm| {
        Arc::new(tokio::sync::Mutex::new(Brain::new(
            llm,
            Arc::clone(&panel.tools),
        )))
    });
    // Same rule as the camera: the voice the tools report and the voice the page uses are one
    // object, or `observe` promises ears the panel does not have.
    panel
        .tools
        .set_voice(agentd_mcp::speech::from_config(&config));
    shared.config = config;

    match saved {
        Ok(()) => Ok(Json(json!({
            "config": encoded,
            "path": shared.path.display().to_string(),
            "reset": changed_model,
        }))),
        Err(error) => Err((StatusCode::INTERNAL_SERVER_ERROR, error)),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Probe {
    #[serde(default)]
    base: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    key: Option<String>,
}

/// Try the settings that are on screen, before they are trusted with a conversation.
///
/// Uses the posted values when they are there (so a typo can be caught before saving) and the
/// stored ones otherwise.
pub(crate) async fn test_model(
    State(panel): State<Panel>,
    Json(probe): Json<Probe>,
) -> Json<Value> {
    let stored = panel.shared.read().await.config.llm.clone();
    let base = if probe.base.trim().is_empty() {
        stored.base
    } else {
        probe.base.trim().to_owned()
    };
    let model = if probe.model.trim().is_empty() {
        stored.model
    } else {
        probe.model.trim().to_owned()
    };
    let key = match probe.key {
        Some(key) if !key.is_empty() => Some(key),
        _ => stored.key,
    };

    if base.is_empty() || model.is_empty() {
        return Json(json!({ "ok": false, "error": "base URL and model name are both needed" }));
    }

    match Llm::new(base, model, key).ping().await {
        Ok(said) => Json(json!({ "ok": true, "text": said })),
        Err(error) => Json(json!({ "ok": false, "error": error })),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ToolCall {
    name: String,
    #[serde(default)]
    args: Value,
}

/// One tool call with arguments as JSON — what the page's buttons use, and an escape hatch for
/// anyone who wants to try a call without waiting for a model to agree.
pub(crate) async fn tool(State(panel): State<Panel>, Json(call): Json<ToolCall>) -> Json<Value> {
    let output = panel.tools.call(&call.name, call.args).await;
    Json(output.to_json())
}

// How fast a person at the keyboard may drive is `agentd_core::motion::MAX_VX` — the same number
// `drive` uses, because two numbers that both mean "the most the duck should be asked for" is how
// one path quietly becomes the fast one.

#[derive(Debug, Deserialize)]
pub(crate) struct Twist {
    #[serde(default)]
    vx: f64,
    #[serde(default)]
    vy: f64,
    #[serde(default)]
    vyaw: f64,
}

/// A keyboard driving the duck, at whatever rate the page manages.
///
/// This is the gamepad path: magnitudes clamped here, everything else left to the daemon, which
/// is already clamping a fallen or unhomed duck and will stop a stream that goes quiet. Teleop
/// deliberately does not run the tools — a person holding a key is not an instruction that
/// deserves a twenty-second closed loop.
pub(crate) async fn teleop(State(panel): State<Panel>, Json(twist): Json<Twist>) -> Json<Value> {
    // The same ceiling `drive` uses, from the same place: two numbers that mean "the most the
    // duck should be asked for" drifting apart is how one path quietly becomes the fast one.
    let (applied, _) = agentd_core::motion::cap(duck_ipc_proto::MoveParams {
        vx: twist.vx,
        vy: twist.vy,
        vyaw: twist.vyaw,
    });
    // A stick in a hand outranks a plan: any job holding the wheels is cancelled, so the next
    // tick of its motion finds `preempted` instead of fighting this twist for the same slot.
    //
    // A *zero* twist is not a stick in a hand. The page sends one when the last key comes up, and
    // treating that as taking over ended a sweep the model had asked for the moment somebody
    // brushed the keyboard. Zero is the release, not the grab.
    if applied.vx != 0.0 || applied.vy != 0.0 || applied.vyaw != 0.0 {
        panel.tools.jobs().cancel(None).await;
    }
    match panel.tools.duck().move_by(applied) {
        Ok(()) => Json(json!({ "ok": true, "applied": [applied.vx, applied.vy, applied.vyaw] })),
        Err(error) => Json(json!({ "ok": false, "error": error.to_string() })),
    }
}

/// The sound buttons: a fixed protocol enum, unlike skills, so the page may name them.
/// Which buttons the page may draw under the hands. Same rule as skills: the list is data,
/// so a new sound is one line here and no change in the page.
pub(crate) async fn sound_buttons() -> Json<Value> {
    Json(json!({ "sounds": sounds() }))
}

/// The voice-bank tags worth putting under a thumb.
///
/// Three of the eight, because a page with every sound is a page nobody scans. The *names* come
/// from `tools::SOUNDS` in the order the duck actually answers to them, so adding a tag to the
/// protocol and forgetting this list shows up as `act` accepting something no button offers,
/// rather than as a button that 400s.
pub fn sounds() -> Vec<Value> {
    const SHOWN: [&str; 3] = ["greet", "inquire", "chirp"];
    // A tag the daemon does not know would render a button that fails; assert they agree.
    for tag in SHOWN {
        debug_assert!(agentd_mcp::tools::SOUNDS.contains(&tag));
    }
    SHOWN
        .into_iter()
        .map(|tag| {
            json!({
                "name": "say",
                "args": { "tag": tag },
                "label": tag,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_name_tools_and_sounds_that_exist() {
        for button in sounds() {
            let name = button["name"].as_str().expect("name");
            assert!(
                agentd_mcp::catalog::get(name).is_some(),
                "a button points at `{name}`, which is not a tool"
            );
            let tag = button["args"]["tag"].as_str().expect("tag");
            assert!(
                agentd_mcp::tools::SOUNDS.contains(&tag),
                "`{tag}` is not in the voice bank"
            );
        }
    }

    /// A page that sends 3 m/s gets the same clamp as a malformed one: the ceiling is a property
    /// of the robot, not of the request. Checked at compile time, because a knob that quietly
    /// drifts past the gait's comfortable range is a duck that falls over next to its owner.
    const _: () = assert!(
        agentd_core::motion::MAX_VX <= 0.4
            && agentd_core::motion::MAX_VY <= 0.3
            && agentd_core::motion::MAX_VYAW <= 1.2
    );
}
