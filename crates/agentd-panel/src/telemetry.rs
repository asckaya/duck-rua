use crate::depth::Depth;
use crate::state::Panel;
use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};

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
        "daemon": panel.tools.speaks(),
        "config_path": shared.path.display().to_string(),
    }))
}

pub(crate) async fn tof(State(panel): State<Panel>) -> Json<Depth> {
    let sensor = panel.tools.tof();
    let health = sensor.health();
    let reading = sensor.latest();
    Json(Depth::of(reading.as_deref(), &health, sensor.socket()))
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
