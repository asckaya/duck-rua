use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_CAMERA_URL: &str = "http://127.0.0.1:8080/frame";

pub const DEFAULT_CAMERA_WIDTH: u32 = 512;

pub const DEFAULT_VIEW_WIDTH: u32 = 480;

/// How many model-tool round trips one turn may take before the agent stops.
pub const DEFAULT_MAX_STEPS: usize = 200;

/// The optional personality file beside the active config.
pub const SOUL_FILE: &str = "SOUL.md";

/// Maximum characters of `SOUL.md` that enter the system prompt.
pub const SOUL_MAX_CHARS: usize = 20_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub llm: LlmConfig,
    pub camera: CameraConfig,
    pub view: ViewConfig,
    pub panel: PanelConfig,
    pub asr: AsrConfig,
    pub tts: TtsConfig,
    pub wake: WakeConfig,
    pub vad: VadConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AsrConfig {
    pub base: String,
    pub model: String,
    pub key: Option<String>,
    pub language: Option<String>,
}

impl AsrConfig {
    pub fn is_set(&self) -> bool {
        !self.base.trim().is_empty() && !self.model.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TtsConfig {
    pub base: String,
    pub model: String,
    pub key: Option<String>,
    pub voice: String,
    pub format: String,
    pub sample_rate: u32,
    pub play: String,
}

impl TtsConfig {
    pub fn is_set(&self) -> bool {
        !self.base.trim().is_empty() && !self.model.trim().is_empty() && !self.voice.trim().is_empty()
    }
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            base: String::new(),
            model: String::new(),
            key: None,
            voice: "alloy".to_owned(),
            format: "wav".to_owned(),
            sample_rate: 24_000,
            play: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VadConfig {
    pub model: String,
    pub threshold: f32,
    pub min_silence_ms: u64,
    pub min_speech_ms: u64,
    pub max_speech_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self { model: String::new(), threshold: 0.5, min_silence_ms: 500, min_speech_ms: 250, max_speech_ms: 8000 }
    }
}

impl VadConfig {
    pub fn is_set(&self) -> bool {
        !self.model.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WakeConfig {
    pub enabled: bool,
    pub model: String,
    pub keywords: String,
    pub device: String,
    pub threshold: f32,
    pub score: f32,
    pub panel: String,
    pub threads: i32,
    pub rate: u32,
    pub greeting: String,
    pub follow_ms: u64,
    pub barge_in: bool,
}

impl Default for WakeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: String::new(),
            keywords: String::new(),
            device: String::new(),
            threshold: 0.25,
            score: 1.0,
            threads: 1,
            rate: 16_000,
            panel: String::new(),
            greeting: "我在".to_owned(),
            follow_ms: 6_000,
            barge_in: true,
        }
    }
}

impl WakeConfig {
    pub fn is_set(&self) -> bool {
        self.enabled && !self.model.trim().is_empty() && !self.keywords.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LlmConfig {
    pub base: String,
    pub model: String,
    pub key: Option<String>,
    /// How hard the model is asked to think before it answers: `off`, `minimal`, `low`, `medium`,
    /// `high`, `xhigh`, `ultra` or `max`. Empty leaves it to the server, and an OpenAI-compatible
    /// server that was never asked reasons not at all.
    pub reasoning: String,
    /// Whether the model looks at pictures: `on`, `off`, or empty to find out by sending one.
    /// A text-only model behind a gateway that accepts the request answers 400 about images, and
    /// that costs one round trip per session — `off` is for a robot that knows.
    pub vision: String,
    /// How many model-tool round trips one turn may take.
    pub max_steps: usize,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base: String::new(),
            model: String::new(),
            key: None,
            reasoning: String::new(),
            vision: String::new(),
            max_steps: DEFAULT_MAX_STEPS,
        }
    }
}

impl LlmConfig {
    pub fn is_set(&self) -> bool {
        !self.base.trim().is_empty() && !self.model.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CameraConfig {
    pub url: String,
    pub width: u32,
    #[serde(default)]
    pub degrade: bool,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self { url: DEFAULT_CAMERA_URL.to_owned(), width: DEFAULT_CAMERA_WIDTH, degrade: false }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PanelConfig {
    pub hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewConfig {
    pub host: String,
    pub width: u32,
}

impl Default for ViewConfig {
    fn default() -> Self {
        Self { host: String::new(), width: DEFAULT_VIEW_WIDTH }
    }
}

impl ViewConfig {
    pub fn is_set(&self) -> bool {
        !self.host.trim().is_empty()
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = toml::to_string_pretty(self).map_err(|error| format!("could not encode: {error}"))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        let mut staging = path.to_path_buf();
        staging.set_extension("toml.new");
        std::fs::write(&staging, text).map_err(|error| format!("could not write {}: {error}", staging.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("could not restrict {}: {error}", staging.display()))?;
        }
        std::fs::rename(&staging, path).map_err(|error| {
            let _ = std::fs::remove_file(&staging);
            format!("could not install {}: {error}", path.display())
        })
    }

    pub fn redacted(&self) -> serde_json::Value {
        serde_json::json!({
            "view": {
                "host": self.view.host,
                "width": self.view.width,
            },
            "panel": {
                "hosts": self.panel.hosts,
            },
            "llm": {
                "base": self.llm.base,
                "model": self.llm.model,
                "reasoning": self.llm.reasoning,
                "max_steps": self.llm.max_steps,
                "key_set": self.llm.key.as_deref().is_some_and(|key| !key.is_empty()),
            },
            "camera": {
                "url": self.camera.url,
                "width": self.camera.width,
            },
            "asr": {
                "base": self.asr.base,
                "model": self.asr.model,
                "language": self.asr.language,
                "key_set": self.asr.key.as_deref().is_some_and(|key| !key.is_empty()),
            },
            "tts": {
                "base": self.tts.base,
                "model": self.tts.model,
                "voice": self.tts.voice,
                "format": self.tts.format,
                "key_set": self.tts.key.as_deref().is_some_and(|key| !key.is_empty()),
            },
        })
    }
}

/// `SOUL.md` lives in the same directory as the config file being used.
pub fn soul_path(config: &Path) -> PathBuf {
    config.with_file_name(SOUL_FILE)
}

/// Reads the optional personality note beside `config`. Missing or blank is `None`; an oversized
/// file is cut at a character boundary with a visible note rather than breaking the prompt.
pub fn load_soul(config: &Path) -> Result<Option<String>, String> {
    let path = soul_path(config);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() <= SOUL_MAX_CHARS {
        return Ok(Some(text.to_owned()));
    }
    let mut cut: String = text.chars().take(SOUL_MAX_CHARS).collect();
    cut.push_str(&format!("\n\n[SOUL.md was cut at {SOUL_MAX_CHARS} characters.]"));
    Ok(Some(cut))
}

pub fn store_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("agentd").join("agentd.toml")
}

pub fn resolve(given: Option<&Path>) -> PathBuf {
    given.map_or_else(store_path, Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_is_a_working_robot_with_no_model() {
        let config: Config = toml::from_str("").expect("empty config");
        assert!(!config.llm.is_set());
        assert_eq!(config.camera.url, DEFAULT_CAMERA_URL);
        assert_eq!(config.camera.width, DEFAULT_CAMERA_WIDTH);
    }

    #[test]
    fn a_file_written_before_reasoning_existed_still_loads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("agentd.toml");
        std::fs::write(&path, "[llm]\nbase = \"http://x/v1\"\nmodel = \"m\"\n").expect("write");
        let config = Config::load(&path).expect("load");
        assert_eq!(config.llm.model, "m");
        assert_eq!(config.llm.reasoning, "", "absent means the server decides, not `none`");
        assert_eq!(config.llm.max_steps, DEFAULT_MAX_STEPS, "absent uses the default step limit");
    }

    #[test]
    fn a_saved_config_round_trips_through_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested/agentd.toml");
        let config = Config {
            llm: LlmConfig {
                base: "https://api.example.com/v1".into(),
                model: "qwen3:8b".into(),
                key: Some("sk-not-a-real-key".into()),
                reasoning: "off".into(),
                vision: String::new(),
                max_steps: 37,
            },
            camera: CameraConfig { url: "http://127.0.0.1:8080/frame".into(), width: 640, degrade: true },
            ..Config::default()
        };
        config.save(&path).expect("save");
        assert_eq!(Config::load(&path), Ok(config));
    }

    #[test]
    fn the_redacted_view_keeps_the_key_out_of_the_page() {
        let config = Config {
            llm: LlmConfig {
                base: "https://api.example.com/v1".into(),
                model: "m".into(),
                key: Some("sk-secret".into()),
                reasoning: String::new(),
                vision: String::new(),
                max_steps: DEFAULT_MAX_STEPS,
            },
            camera: CameraConfig::default(),
            ..Config::default()
        };
        let shown = config.redacted().to_string();
        assert!(!shown.contains("sk-secret"), "{shown}");
        assert_eq!(config.redacted()["llm"]["key_set"], serde_json::json!(true));
    }

    #[test]
    fn half_a_speech_endpoint_is_not_a_speech_endpoint() {
        let mut config = Config::default();
        assert!(!config.asr.is_set());
        config.asr.base = "http://127.0.0.1:30000/v1".into();
        assert!(!config.asr.is_set());
        config.asr.model = "openai/whisper-large-v3".into();
        assert!(config.asr.is_set());

        config.tts.base = "http://127.0.0.1:8880/v1".into();
        config.tts.model = "kokoro".into();
        assert!(config.tts.is_set());
        config.tts.voice = String::new();
        assert!(!config.tts.is_set());
    }

    #[test]
    fn the_page_learns_whether_a_speech_key_is_stored_never_what_it_is() {
        let config = Config {
            asr: AsrConfig {
                base: "http://asr/v1".into(),
                model: "whisper".into(),
                key: Some("sk-asr-secret".into()),
                language: Some("zh".into()),
            },
            tts: TtsConfig {
                base: "http://tts/v1".into(),
                model: "kokoro".into(),
                key: Some("sk-tts-secret".into()),
                voice: "zf_xiaoxiao".into(),
                format: "wav".into(),
                sample_rate: 24_000,
                play: String::new(),
            },
            ..Config::default()
        };
        let shown = config.redacted().to_string();
        assert!(!shown.contains("sk-asr-secret"), "{shown}");
        assert!(!shown.contains("sk-tts-secret"), "{shown}");
        assert_eq!(config.redacted()["asr"]["key_set"], serde_json::json!(true));
        assert_eq!(config.redacted()["tts"]["voice"], serde_json::json!("zf_xiaoxiao"));
    }

    #[test]
    fn soul_lives_next_to_the_config() {
        assert_eq!(
            soul_path(Path::new("/home/duck/.config/agentd/agentd.toml")),
            Path::new("/home/duck/.config/agentd/SOUL.md")
        );
    }

    #[test]
    fn a_missing_or_blank_soul_is_no_personality() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("agentd.toml");
        assert_eq!(load_soul(&config), Ok(None));

        std::fs::write(soul_path(&config), "  \n\t\n").expect("write");
        assert_eq!(load_soul(&config), Ok(None));
    }

    #[test]
    fn a_soul_is_read_trimmed_and_bounded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("agentd.toml");

        std::fs::write(soul_path(&config), "  Be blunt and a little funny.  \n").expect("write");
        assert_eq!(load_soul(&config), Ok(Some("Be blunt and a little funny.".into())));

        let long = "鸭".repeat(SOUL_MAX_CHARS + 5);
        std::fs::write(soul_path(&config), long).expect("write");
        let soul = load_soul(&config).expect("load").expect("a soul");
        assert_eq!(soul.chars().filter(|c| *c == '鸭').count(), SOUL_MAX_CHARS);
        assert!(soul.contains(&format!("cut at {SOUL_MAX_CHARS} characters")), "{soul}");
    }

    #[test]
    fn a_typo_in_a_hand_edit_is_an_error_not_a_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("agentd.toml");
        std::fs::write(&path, "[llm]\nmodel = \"m\"\nkeyy = \"typo\"\n").expect("write");
        let error = Config::load(&path).expect_err("a typo must not be ignored");
        assert!(error.contains("agentd.toml"), "{error}");
    }
}
