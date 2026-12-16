use crate::audio::Audio;
use crate::frames::Feed;
use agentd_config::{CameraConfig, Config};
use agentd_mcp::think::{Brain, Llm};
use agentd_mcp::tools::Tools;
use agentd_mcp::vision::Eyeball;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) config: Config,
    pub(crate) path: PathBuf,
    pub(crate) camera: Option<Feed>,
    pub(crate) view: Option<Feed>,
    pub(crate) brain: Option<Arc<Mutex<Brain>>>,
    pub(crate) note: String,
}
#[derive(Clone)]
pub(crate) struct Panel {
    pub(crate) tools: Arc<Tools>,
    pub(crate) shared: Arc<RwLock<Shared>>,
    pub(crate) audio: Arc<Audio>,
}
impl Panel {
    pub(crate) fn new(tools: Arc<Tools>, config: Config, path: PathBuf) -> Self {
        let camera = camera_from(&config.camera).map(Feed::head);
        let view = view_from(&config.view).map(Feed::sim);
        let (brain, note) = model(&config, &tools, &path);
        tools.set_voice(agentd_mcp::speech::from_config(&config));
        let shared = Shared { config, path, camera, view, brain, note };
        Self { tools, shared: Arc::new(RwLock::new(shared)), audio: Arc::new(Audio::new()) }
    }
}
fn model(config: &Config, tools: &Arc<Tools>, path: &Path) -> (Option<Arc<Mutex<Brain>>>, String) {
    let llm = match Llm::from_config(config, None, None) {
        Ok(Some(llm)) => llm,
        Ok(None) => return (None, "no model configured".to_owned()),
        Err(error) => return (None, error),
    };
    let soul = match agentd_config::load_soul(path) {
        Ok(soul) => soul,
        Err(error) => return (None, error),
    };
    let note = llm.describe();
    (Some(Arc::new(Mutex::new(Brain::new(llm, Arc::clone(tools), soul.as_deref())))), note)
}
impl Shared {
    /// Preserve the transcript and live streams when an unrelated setting changes.
    pub(crate) fn apply_config(&mut self, config: Config, tools: &Arc<Tools>) -> bool {
        let changed_model = config.llm != self.config.llm;
        if changed_model {
            (self.brain, self.note) = model(&config, tools, &self.path);
            tracing::info!(model = %config.llm.model, ready = self.brain.is_some(), "model configuration applied");
        }
        if config.camera != self.config.camera {
            let camera = camera_from(&config.camera);
            tools.set_eyes(camera.clone());
            self.camera = camera.map(Feed::head);
            tracing::info!(enabled = self.camera.is_some(), "camera configuration applied");
        }
        if config.view != self.config.view {
            self.view = view_from(&config.view).map(Feed::sim);
            tracing::info!(enabled = self.view.is_some(), "simulator view configuration applied");
        }
        if config.tts != self.config.tts || config.asr != self.config.asr {
            tools.set_voice(agentd_mcp::speech::from_config(&config));
            tracing::info!(asr = config.asr.is_set(), tts = config.tts.is_set(), "voice configuration applied");
        }
        self.config = config;
        changed_model
    }
}
pub fn camera_from(config: &CameraConfig) -> Option<Arc<dyn Eyeball>> {
    agentd_mcp::vision::eyes(&config.url, config.width, config.degrade)
}
pub fn view_from(config: &agentd_config::ViewConfig) -> Option<Arc<dyn Eyeball>> {
    let host = config.host.trim();
    if host.is_empty() || host.eq_ignore_ascii_case("off") || host.eq_ignore_ascii_case("none") {
        return None;
    }
    let width = config.width.clamp(64, 1280);
    Some(Arc::new(agentd_mcp::vision::SimView::new(host.to_owned(), width)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_off_camera_is_no_camera() {
        for url in ["", "off", "NONE", "  "] {
            let config = CameraConfig { url: url.to_owned(), width: 512, degrade: false };
            assert!(camera_from(&config).is_none(), "`{url}` became a camera");
        }
        let config = CameraConfig { url: "http://127.0.0.1:8080/frame".into(), width: 10, degrade: false };
        assert!(camera_from(&config).is_some(), "a real URL must be a camera");
    }
}
