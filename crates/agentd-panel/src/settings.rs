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
        "ears": panel.audio.listeners(),
        "tts": shared.config.tts.is_set(),
        "speaker": !shared.config.tts.play.trim().is_empty(),
        "asr_model": shared.config.asr.model,
        "tts_model": shared.config.tts.model,
        "tts_voice": shared.config.tts.voice,
        "tools": agentd_mcp::catalog::names(),
        "config_path": shared.path.display().to_string(),
    }))
}

pub(crate) async fn tof(State(panel): State<Panel>) -> Json<Depth> {
    let sensor = panel.tools.tof();
    let health = sensor.health();
    let reading = sensor.latest();
    Json(Depth::of(reading.as_deref(), &health, sensor.socket()))
}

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
    Json(match panel.tools.observation().await {
        Some(observation) => StateBody { observation: Some(observation), text: None, failed: false },
        None => StateBody { observation: None, text: Some(agentd_mcp::tools::NO_OBSERVATION_TEXT), failed: true },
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
    #[serde(default)]
    key: Option<String>,
    /// Absent keeps what the file has; empty clears it back to the server's own default.
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    vision: Option<String>,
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
    #[serde(default)]
    degrade: bool,
}

pub(crate) async fn write_config(
    State(panel): State<Panel>,
    Json(update): Json<ConfigUpdate>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut shared = panel.shared.write().await;
    let mut config = shared.config.clone();

    if let Some(llm) = update.llm {
        let base = llm.base.trim().to_owned();
        if !base.is_empty() && !base.starts_with("http") {
            return Err((StatusCode::BAD_REQUEST, format!("the base URL should start with http: `{base}`")));
        }
        let key = match llm.key {
            None if base == config.llm.base => config.llm.key,
            None => None,
            Some(key) if key.is_empty() => None,
            Some(key) => Some(key),
        };
        // Stored as the wire says it, so the file and the request cannot drift apart: `off`
        // becomes `none` once and stays that way.
        let reasoning = match llm.reasoning.as_deref().map(str::trim) {
            None => config.llm.reasoning.clone(),
            Some("") => String::new(),
            Some(asked) => agentd_mcp::think::Reasoning::parse(asked)
                .map_err(|said| (StatusCode::BAD_REQUEST, format!("[llm] reasoning: {said}")))?
                .effort()
                .to_owned(),
        };
        let vision = match llm.vision.as_deref().map(str::trim) {
            None => config.llm.vision.clone(),
            Some("") => String::new(),
            Some(asked @ ("on" | "off")) => asked.to_owned(),
            Some(other) => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    format!("[llm] vision: `{other}` is not a setting. Use on, off, or empty to ask the model."),
                ));
            }
        };
        config.llm = LlmConfig { base, model: llm.model.trim().to_owned(), key, reasoning, vision };
    }

    if let Some(camera) = update.camera {
        config.camera = CameraConfig {
            url: camera.url.trim().to_owned(),
            width: camera.width.clamp(64, 1280),
            degrade: camera.degrade,
        };
    }
    if let Some(view) = update.view {
        config.view =
            agentd_config::ViewConfig { host: view.host.trim().to_owned(), width: view.width.clamp(64, 1280) };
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
            key: match asr.key {
                None if base == config.asr.base => config.asr.key,
                None => None,
                Some(key) if key.is_empty() => None,
                Some(key) => Some(key),
            },
            base,
            language: asr.language.map(|language| language.trim().to_owned()).filter(|language| !language.is_empty()),
        };
    }

    if let Some(tts) = update.tts {
        let base = tts.base.trim().to_owned();
        if !base.is_empty() && !base.starts_with("http") {
            return Err((StatusCode::BAD_REQUEST, format!("the speech base URL should start with http: `{base}`")));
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
            voice: if voice.is_empty() { config.tts.voice } else { voice },
            format: if tts.format.trim().is_empty() { config.tts.format } else { tts.format.trim().to_lowercase() },
            sample_rate: config.tts.sample_rate,
            play: config.tts.play.clone(),
        };
    }

    let encoded = config.redacted();
    let saved = config.save(&shared.path);

    let changed_model = config.llm != shared.config.llm;
    let camera = camera_from(&config.camera);
    panel.tools.set_eyes(camera.clone());
    shared.camera = camera;
    shared.view = view_from(&config.view);
    let rebuilt = Llm::from_config(&config, None, None);
    shared.note = match &rebuilt {
        Ok(Some(llm)) => llm.describe(),
        Ok(None) => "no model configured".to_owned(),
        Err(error) => error.clone(),
    };
    shared.brain =
        rebuilt.ok().flatten().map(|llm| Arc::new(tokio::sync::Mutex::new(Brain::new(llm, Arc::clone(&panel.tools)))));
    panel.tools.set_voice(agentd_mcp::speech::from_config(&config));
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

pub(crate) async fn test_model(State(panel): State<Panel>, Json(probe): Json<Probe>) -> Json<Value> {
    let stored = panel.shared.read().await.config.llm.clone();
    let base = if probe.base.trim().is_empty() { stored.base } else { probe.base.trim().to_owned() };
    let model = if probe.model.trim().is_empty() { stored.model } else { probe.model.trim().to_owned() };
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

pub(crate) async fn tool(State(panel): State<Panel>, Json(call): Json<ToolCall>) -> Json<Value> {
    let output = panel.tools.call(&call.name, call.args).await;
    Json(output.to_json())
}

#[derive(Debug, Deserialize)]
pub(crate) struct Twist {
    #[serde(default)]
    vx: f64,
    #[serde(default)]
    vy: f64,
    #[serde(default)]
    vyaw: f64,
}

pub(crate) async fn teleop(State(panel): State<Panel>, Json(twist): Json<Twist>) -> Json<Value> {
    let (applied, _) =
        agentd_core::motion::cap(duck_ipc_proto::MoveParams { vx: twist.vx, vy: twist.vy, vyaw: twist.vyaw });
    if applied.vx != 0.0 || applied.vy != 0.0 || applied.vyaw != 0.0 {
        panel.tools.jobs().cancel(None).await;
    }
    match panel.tools.duck().move_by(applied) {
        Ok(()) => Json(json!({ "ok": true, "applied": [applied.vx, applied.vy, applied.vyaw] })),
        Err(error) => Json(json!({ "ok": false, "error": error.to_string() })),
    }
}

pub(crate) async fn sound_buttons() -> Json<Value> {
    Json(json!({ "sounds": sounds() }))
}

pub fn sounds() -> Vec<Value> {
    const SHOWN: [&str; 3] = ["greet", "inquire", "chirp"];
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
            assert!(agentd_mcp::catalog::get(name).is_some(), "a button points at `{name}`, which is not a tool");
            let tag = button["args"]["tag"].as_str().expect("tag");
            assert!(agentd_mcp::tools::SOUNDS.contains(&tag), "`{tag}` is not in the voice bank");
        }
    }

    const _: () = assert!(
        agentd_core::motion::MAX_VX <= 0.4
            && agentd_core::motion::MAX_VY <= 0.3
            && agentd_core::motion::MAX_VYAW <= 1.2
    );
}
