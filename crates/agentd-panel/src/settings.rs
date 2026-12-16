use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use agentd_config::{AsrConfig, CameraConfig, LlmConfig, TtsConfig};
use agentd_mcp::think::Llm;

use crate::state::Panel;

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
    #[serde(default)]
    max_steps: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct ViewUpdate {
    #[serde(default)]
    host: String,
    #[serde(default)]
    width: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct CameraUpdate {
    #[serde(default)]
    url: String,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    degrade: Option<bool>,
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
        let max_steps = match llm.max_steps {
            None => config.llm.max_steps,
            Some(0) => {
                return Err((StatusCode::BAD_REQUEST, "[llm] max_steps must be at least 1".to_owned()));
            }
            Some(steps) => steps,
        };
        config.llm = LlmConfig { base, model: llm.model.trim().to_owned(), key, reasoning, vision, max_steps };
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
    config.save(&shared.path).map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error))?;

    let changed_model = shared.apply_config(config, &panel.tools);

    Ok(Json(json!({
        "config": encoded,
        "path": shared.path.display().to_string(),
        "reset": changed_model,
    })))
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
    let base = if probe.base.trim().is_empty() { stored.base.clone() } else { probe.base.trim().to_owned() };
    let model = if probe.model.trim().is_empty() { stored.model } else { probe.model.trim().to_owned() };
    let key = match probe.key {
        Some(key) if !key.is_empty() => Some(key),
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
