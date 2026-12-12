//! What the agent knows about its own setup, and where that lives.
//!
//! Two things are configurable on purpose and nothing else: which model answers, and where the
//! picture comes from. Everything else — the guards, the frame rates, the tool list — is the
//! behaviour of a machine that walks near people, and a settings page is the wrong place to
//! discover you have turned the deadman off.
//!
//! The file is read once at start and rewritten when the panel saves. Nothing else is
//! the fallback for a unit file that cannot write a home directory, not a second source of truth:
//! if both exist, the file wins, because the file is what the page just showed you.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// mediad's own address, on the loopback of the robot. A page or a tool on the robot reaches it;
/// nothing off the robot should.
pub const DEFAULT_CAMERA_URL: &str = "http://127.0.0.1:8080/frame";

/// Wide enough to see what the duck is looking at, narrow enough that one JPEG is tens of
/// kilobytes rather than a megabyte and a half.
pub const DEFAULT_CAMERA_WIDTH: u32 = 512;

/// The simulator's outside view is 480x270 at the source; 480 is also a good panel size.
pub const DEFAULT_VIEW_WIDTH: u32 = 480;

/// Everything this file holds.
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

/// Where speech recognition lives. Its own base URL because it is its own server.
///
/// An SGLang instance serving Whisper has no `/audio/speech` route, and a Kokoro instance has
/// no `/audio/transcriptions`; making them one address would force one of them to lie.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AsrConfig {
    /// e.g. `http://127.0.0.1:30000/v1` (SGLang), `http://127.0.0.1:8000/v1` (vLLM).
    pub base: String,
    /// e.g. `openai/whisper-large-v3`, `Systran/faster-whisper-small`.
    pub model: String,
    pub key: Option<String>,
    /// e.g. `zh`, `en`. Empty means "let the model guess", which is right for a bilingual
    /// house and wrong for a machine that only ever hears one language.
    pub language: Option<String>,
}

impl AsrConfig {
    pub fn is_set(&self) -> bool {
        !self.base.trim().is_empty() && !self.model.trim().is_empty()
    }
}

/// Where speech synthesis lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TtsConfig {
    /// e.g. `http://127.0.0.1:8880/v1` (Kokoro-FastAPI), `http://127.0.0.1:8001/v1`.
    pub base: String,
    /// e.g. `kokoro`, `tts-1`.
    pub model: String,
    pub key: Option<String>,
    /// The speaker, in whatever names that server uses — `zf_xiaoxiao`, `alloy`.
    pub voice: String,
    /// `wav`, `mp3`, `opus`. The response header wins over this if the server upgrades.
    pub format: String,
    /// What a *streamed* answer is sampled at, for servers that stream bare `s16le` inside
    /// `text/event-stream`. Qwen3-TTS streams 24 kHz mono; a container carries its own rate.
    pub sample_rate: u32,
    /// How to play a sentence *on this robot*, e.g.
    /// `aplay -q -D duck_playback -t raw -f S16_LE -r {rate} -c {channels}`.
    ///
    /// The placeholders come from the stream, because raw PCM has no header. Empty means the
    /// robot has no mouth and the page plays the words in the browser instead.
    pub play: String,
}

impl TtsConfig {
    pub fn is_set(&self) -> bool {
        !self.base.trim().is_empty()
            && !self.model.trim().is_empty()
            && !self.voice.trim().is_empty()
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

/// Where a sentence ends, once the wake word has started one.
///
/// A voice activity detector, not a loudness threshold: room tone has energy and a quiet word
/// has little, so an amplitude gate sends breaths to the transcriber and clips soft speech.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VadConfig {
    /// The file `silero_vad.onnx`.
    pub model: String,
    /// A probability per 512-sample window. 0.5 is the model's own default.
    pub threshold: f32,
    /// How long a pause ends the sentence.
    pub min_silence_ms: u64,
    /// Anything shorter than this is a cough or a door, not a question.
    pub min_speech_ms: u64,
    /// The longest sentence the duck will listen to before it answers what it has.
    pub max_speech_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            threshold: 0.5,
            min_silence_ms: 500,
            min_speech_ms: 250,
            max_speech_ms: 8000,
        }
    }
}

impl VadConfig {
    /// Whether a detector can be opened at all.
    pub fn is_set(&self) -> bool {
        !self.model.trim().is_empty()
    }
}

/// The word that wakes the duck when nobody is holding a phone.
///
/// A keyword spotter, not the speech recogniser: a 5 MB model decoding each frame against the
/// few paths a syllable sequence can take, which is why it is affordable to leave running. The
/// keywords live in a file because they are written in pinyin syllables, and a person editing
/// one wants to see the whole list at once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WakeConfig {
    /// Whether `agentd listen` should listen at all. The panel never turns this on: a duck that
    /// starts hearing its own speaker is worse than one that waits to be asked.
    pub enabled: bool,
    /// A directory holding `encoder.onnx`, `decoder.onnx`, `joiner.onnx`, `tokens.txt`.
    pub model: String,
    /// The file of syllable sequences, e.g. `x iǎo y ā @小鸭`.
    pub keywords: String,
    /// Passed to `arecord -D`: an ALSA device name, e.g. `plughw:CARD=aic3104,DEV=0`. The board's
    /// default capture device is the right one only by luck.
    pub device: String,
    /// Below about 0.2 the word is heard in ordinary conversation; above about 0.4 it is not
    /// heard at all.
    pub threshold: f32,
    /// How much an exact match is preferred over a shorter word inside it.
    pub score: f32,
    /// The panel's address, when the microphone is a browser's rather than an ALSA device.
    pub panel: String,
    pub threads: i32,
    /// What `arecord` is asked for. 16 kHz is what the models were trained on.
    pub rate: u32,
    /// What the duck says when it is called by name and nothing else. Empty means it stays
    /// quiet and only opens the follow-up window.
    pub greeting: String,
    /// How long the floor stays open after a greeting: speech in this window is a request
    /// without the wake word in front of it.
    pub follow_ms: u64,
    /// Whether the name stops the duck mid-sentence. It only ever cuts in on the wake word, so a
    /// room with a television still needs a person to say the name. There is no echo canceller:
    /// the ear hears the duck's own speaker, and a duck whose reply contains its own name will
    /// interrupt itself.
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
            // One, not two. Onnxruntime's intra-op pool has no work to share at this size, so
            // the second thread only rendezvous with the first: measured on the duck, one
            // thread decodes a 2.6 s clip in 0.51 s, two in 2.52 s, four in 3.97 s. At two the
            // decode costs about as much as the audio it is decoding, which means the listener
            // never catches up and the process is pinned. See `docs/wake.md`.
            threads: 1,
            rate: 16_000,
            panel: String::new(),
            // What the duck says the moment it wakes. Chinese on purpose: this is its own
            // voice, spoken to whoever walked up to it, and not something the panel translates.
            greeting: "我在".to_owned(),
            follow_ms: 6_000,
            barge_in: true,
        }
    }
}

impl WakeConfig {
    /// Whether there is anything to listen for: a model and a word list, and permission.
    pub fn is_set(&self) -> bool {
        self.enabled && !self.model.trim().is_empty() && !self.keywords.trim().is_empty()
    }
}

/// An OpenAI-compatible endpoint. Nothing here is provider specific: a base URL, a model name,
/// and a bearer token is the whole protocol.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LlmConfig {
    /// e.g. `https://api.openai.com/v1`, `http://127.0.0.1:11434/v1`.
    pub base: String,
    /// e.g. `gpt-4o-mini`, `qwen3:8b`.
    pub model: String,
    /// A bearer token. Empty means "no auth", which is what a local server wants.
    pub key: Option<String>,
}

impl LlmConfig {
    /// Whether there is enough here to hold a conversation.
    pub fn is_set(&self) -> bool {
        !self.base.trim().is_empty() && !self.model.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CameraConfig {
    pub url: String,
    pub width: u32,
    /// Soften and grain the frame, and encode it cheaply.
    ///
    /// A renderer has no mount vibration and no sensor noise, so a model that only ever saw
    /// one learns to read detail a real camera will not give it. On in the simulator, off on
    /// the duck.
    #[serde(default)]
    pub degrade: bool,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            url: DEFAULT_CAMERA_URL.to_owned(),
            width: DEFAULT_CAMERA_WIDTH,
            degrade: false,
        }
    }
}

/// Who this robot answers for on the network.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PanelConfig {
    /// Hostnames the HTTP surfaces accept, beyond loopback and the wildcard addresses.
    ///
    /// A robot reachable from the LAN has to name itself: the panel refuses any `Host:` it does
    /// not know, which is what stops a page on another origin from driving the duck through a
    /// rebinding trick. `["192.0.2.10", "duck.local"]` is the whole of it.
    pub hosts: Vec<String>,
}

/// The simulator's third-person view, when there is one.
///
/// Empty by default on purpose: on a real duck there is no outside camera, and a panel that
/// shows a stale simulator view next to a live duck camera is worse than a panel that shows
/// one picture. It is addressed as `host:port` because the body server speaks a raw TCP
/// frame, not HTTP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewConfig {
    pub host: String,
    pub width: u32,
}

impl Default for ViewConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            width: DEFAULT_VIEW_WIDTH,
        }
    }
}

impl ViewConfig {
    /// Whether there is an address to connect to.
    pub fn is_set(&self) -> bool {
        !self.host.trim().is_empty()
    }
}

impl Config {
    /// The file, or the defaults when there is no file yet.
    ///
    /// A missing file is normal — a fresh install has no model configured and the page is how
    /// you fix that. A file that exists but does not parse is worth saying out loud, because it
    /// usually means a hand edit went wrong.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    /// Write it back, creating the directory if this is the first save.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text =
            toml::to_string_pretty(self).map_err(|error| format!("could not encode: {error}"))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        // Written beside, tightened, then renamed. `std::fs::write` would leave the file at the
        // umask while the key goes in, and a chmod that fails (a filesystem that cannot hold the
        // bit, a directory somebody else owns) would silently leave a bearer token readable.
        let mut staging = path.to_path_buf();
        staging.set_extension("toml.new");
        std::fs::write(&staging, text)
            .map_err(|error| format!("could not write {}: {error}", staging.display()))?;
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

    /// The same settings, safe to send to a browser: whether a key is stored, never the key.
    pub fn redacted(&self) -> serde_json::Value {
        serde_json::json!({
            // The page asks for a `url`; the settings file calls it a `host`. Both are the
            // same string, and the page must be able to show what is configured or a save
            // from an untouched drawer would clear it.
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

/// Where the settings live: `$XDG_CONFIG_HOME/agentd/agentd.toml`, else `~/.config/...`.
///
/// Nothing else is consulted. A machine that happens to have an installer directory on it does
/// not get to shadow the file its user edits; a caller that wants another file passes
/// [`resolve`] the path it was given on the command line.
pub fn store_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("agentd").join("agentd.toml")
}

/// The file to read: what the command line asked for, else [`store_path`].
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
    fn a_saved_config_round_trips_through_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested/agentd.toml");
        let config = Config {
            llm: LlmConfig {
                base: "https://api.example.com/v1".into(),
                model: "qwen3:8b".into(),
                key: Some("sk-not-a-real-key".into()),
            },
            camera: CameraConfig {
                url: "http://127.0.0.1:8080/frame".into(),
                width: 640,
                degrade: true,
            },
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
        // A URL with no model name cannot work: the model name is what tells the server which
        // weights to load, and guessing would be a silent wrong-language duck.
        let mut config = Config::default();
        assert!(!config.asr.is_set());
        config.asr.base = "http://127.0.0.1:30000/v1".into();
        assert!(!config.asr.is_set());
        config.asr.model = "openai/whisper-large-v3".into();
        assert!(config.asr.is_set());

        config.tts.base = "http://127.0.0.1:8880/v1".into();
        config.tts.model = "kokoro".into();
        // The default voice is inherited; only an empty one disqualifies the endpoint.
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
        assert_eq!(
            config.redacted()["tts"]["voice"],
            serde_json::json!("zf_xiaoxiao")
        );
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
