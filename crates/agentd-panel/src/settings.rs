use crate::state::Panel;
use agentd_config::{AsrConfig, CameraConfig, LlmConfig, TtsConfig};
use agentd_mcp::think::Llm;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
pub(crate) async fn read_config(State(panel): State<Panel>) -> Json<Value> {
    let shared = panel.shared.read().await;
    Json(json!({ "config": shared.config.redacted(), "path": shared.path.display().to_string() }))
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ConfigUpdate {
    llm: Option<LlmUpdate>,
    camera: Option<CameraUpdate>,
    view: Option<ViewUpdate>,
    asr: Option<AsrUpdate>,
    tts: Option<TtsUpdate>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AsrUpdate {
    base: String,
    model: String,
    key: Option<String>,
    language: Option<String>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TtsUpdate {
    base: String,
    model: String,
    key: Option<String>,
    voice: String,
    format: String,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LlmUpdate {
    base: String,
    model: String,
    key: Option<String>,
    reasoning: Option<String>,
    vision: Option<String>,
    max_steps: Option<usize>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ViewUpdate {
    host: String,
    width: Option<u32>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CameraUpdate {
    url: String,
    width: Option<u32>,
    degrade: Option<bool>,
}
fn bad(message: impl Into<String>) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, message.into())
}
fn key_for(given: Option<String>, same_base: bool, old: Option<String>) -> Option<String> {
    match given {
        None if same_base => old,
        None => None,
        Some(key) if key.is_empty() => None,
        Some(key) => Some(key),
    }
}
fn http_base(value: String, what: &str) -> Result<String, (StatusCode, String)> {
    let base = value.trim().to_owned();
    if !base.is_empty() && !base.starts_with("http") {
        Err(bad(format!("{what} should start with http: `{base}`")))
    } else {
        Ok(base)
    }
}
pub(crate) async fn write_config(
    State(panel): State<Panel>,
    Json(update): Json<ConfigUpdate>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mut shared = panel.shared.write().await;
    let mut config = shared.config.clone();
    if let Some(llm) = update.llm {
        let base = http_base(llm.base, "the base URL")?;
        let same_base = base == config.llm.base;
        let reasoning = match llm.reasoning.as_deref().map(str::trim) {
            None => config.llm.reasoning.clone(),
            Some("") => String::new(),
            Some(asked) => agentd_mcp::think::Reasoning::parse(asked)
                .map_err(|said| bad(format!("[llm] reasoning: {said}")))?
                .effort()
                .to_owned(),
        };
        let vision = match llm.vision.as_deref().map(str::trim) {
            None => config.llm.vision.clone(),
            Some("") => String::new(),
            Some(asked @ ("on" | "off")) => asked.to_owned(),
            Some(other) => {
                return Err(bad(format!("[llm] vision: `{other}` is not a setting. Use on, off, or empty.")));
            }
        };
        let max_steps = match llm.max_steps {
            None => config.llm.max_steps,
            Some(0) => return Err(bad("[llm] max_steps must be at least 1")),
            Some(steps) => steps,
        };
        config.llm = LlmConfig {
            base,
            model: llm.model.trim().to_owned(),
            key: key_for(llm.key, same_base, config.llm.key),
            reasoning,
            vision,
            max_steps,
        };
    }
    if let Some(camera) = update.camera {
        config.camera = CameraConfig {
            url: camera.url.trim().to_owned(),
            width: camera.width.unwrap_or(config.camera.width).clamp(64, 1280),
            degrade: camera.degrade.unwrap_or(config.camera.degrade),
        };
    }
    if let Some(view) = update.view {
        config.view = agentd_config::ViewConfig {
            host: view.host.trim().to_owned(),
            width: view.width.unwrap_or(config.view.width).clamp(64, 1280),
        };
    }
    if let Some(asr) = update.asr {
        let base = http_base(asr.base, "the speech-recognition base URL")?;
        let same_base = base == config.asr.base;
        config.asr = AsrConfig {
            model: asr.model.trim().to_owned(),
            key: key_for(asr.key, same_base, config.asr.key),
            base,
            language: asr.language.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()),
        };
    }
    if let Some(tts) = update.tts {
        let base = http_base(tts.base, "the speech base URL")?;
        let same_base = base == config.tts.base;
        let voice = tts.voice.trim().to_owned();
        let format = tts.format.trim().to_owned();
        config.tts = TtsConfig {
            base,
            model: tts.model.trim().to_owned(),
            key: key_for(tts.key, same_base, config.tts.key),
            voice: if voice.is_empty() { config.tts.voice } else { voice },
            format: if format.is_empty() { config.tts.format } else { format.to_lowercase() },
            sample_rate: config.tts.sample_rate,
            play: config.tts.play.clone(),
        };
    }
    let encoded = config.redacted();
    config.save(&shared.path).map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error))?;
    let changed_model = shared.apply_config(config, &panel.tools);
    tracing::info!(path = %shared.path.display(), changed_model, "configuration saved");
    Ok(Json(json!({ "config": encoded, "path": shared.path.display().to_string(), "reset": changed_model })))
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Probe {
    base: String,
    model: String,
    key: Option<String>,
}
pub(crate) async fn test_model(State(panel): State<Panel>, Json(probe): Json<Probe>) -> Json<Value> {
    let stored = panel.shared.read().await.config.llm.clone();
    let base = if probe.base.trim().is_empty() { stored.base.clone() } else { probe.base.trim().to_owned() };
    let model = if probe.model.trim().is_empty() { stored.model } else { probe.model.trim().to_owned() };
    let key = match probe.key {
        Some(k) if !k.is_empty() => Some(k),
        _ if base == stored.base => stored.key,
        _ => None,
    };
    if base.is_empty() || model.is_empty() {
        return Json(json!({ "ok": false, "error": "base URL and model name are both needed" }));
    }
    match Llm::new(base, model, key).ping().await {
        Ok(said) => Json(json!({ "ok": true, "text": said })),
        Err(error) => Json(json!({ "ok": false, "error": error })),
    }
}
