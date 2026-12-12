//! Ears and mouth, over HTTP, against whatever server you point them at.
//!
//! Two facts drove this module's shape.
//!
//! **The endpoints are separate.** Speech recognition and speech synthesis are usually different
//! processes on different ports: an SGLang or vLLM instance serving Whisper has no
//! `/audio/speech` route at all, and a Kokoro-FastAPI instance does the opposite. So the ears and
//! the mouth each carry their own base URL, model name and key. One shared address would have
//! been tidier and would have forced a second server to pretend to be the first.
//!
//! **Nothing here is provider specific.** Both endpoints are the OpenAI shapes —
//! `POST {base}/audio/transcriptions` with multipart, `POST {base}/audio/speech` with JSON —
//! because everything worth pointing at speaks them: SGLang, vLLM, faster-whisper-server,
//! Kokoro-FastAPI, openedai-speech, LocalAI, and the hosted ones.
//!
//! The duck itself never has to be good at this. It sends bytes and plays what comes back, which
//! is why a 1 GB board can have a mouth at all.

use std::time::Duration;

use agentd_core::voice::{Asr, BoxFuture, Clip, Transcript, Tts, Voice, VoiceError};

mod asr;
mod stream;
mod tts;

pub use asr::HttpAsr;
pub use tts::HttpTts;

/// Long enough for a slow first token from a shared GPU, short enough that a person waiting at a
/// microphone is told something went wrong instead of standing there.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// One OpenAI-compatible audio endpoint.
#[derive(Debug, Clone)]
pub struct Backend {
    pub base: String,
    pub model: String,
    pub key: Option<String>,
    client: reqwest::Client,
}

impl Backend {
    pub fn new(base: impl Into<String>, model: impl Into<String>, key: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            base: base.into(),
            model: model.into(),
            key,
            client,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base.trim_end_matches('/'), path)
    }

    fn request(&self, url: &str) -> reqwest::RequestBuilder {
        self.authorise(self.client.post(url))
    }

    /// A request whose answer arrives over time: no whole-body timeout, but still a connect
    /// timeout, so an unreachable server is a failure in five seconds rather than never.
    fn streaming_request(&self, url: &str) -> reqwest::RequestBuilder {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default();
        self.authorise(client.post(url))
    }

    fn authorise(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.key.as_deref() {
            Some(key) if !key.is_empty() => request.bearer_auth(key),
            _ => request,
        }
    }

    /// A status worth showing a person: the number plus the first line of the body, because
    /// "502" alone has never told anybody which of the two servers on the GPU is unhappy.
    fn failure(status: reqwest::StatusCode, body: String) -> VoiceError {
        let line = body.lines().next().unwrap_or("").trim();
        let line = if line.len() > 200 { &line[..200] } else { line };
        VoiceError::Backend(format!("{status}: {line}"))
    }
}

/// Everything the config says about where sound comes from and goes.
///
/// Built in one place so the panel, the tools and `observe` cannot disagree about it: a robot
/// that says it has ears in one endpoint and not in another is a robot nobody can debug.
#[cfg(feature = "config")]
pub fn from_config(config: &agentd_config::Config) -> agentd_core::Voice {
    let asr = config.asr.is_set().then(|| {
        HttpAsr::new(
            Backend::new(
                config.asr.base.clone(),
                config.asr.model.clone(),
                config.asr.key.clone(),
            ),
            config.asr.language.clone(),
        )
    });
    let tts = config.tts.is_set().then(|| {
        HttpTts::new(
            Backend::new(
                config.tts.base.clone(),
                config.tts.model.clone(),
                config.tts.key.clone(),
            ),
            config.tts.voice.clone(),
            config.tts.format.clone(),
        )
        .with_sample_rate(config.tts.sample_rate)
    });
    let voice = voice_from(asr, tts);
    if config.tts.play.trim().is_empty() {
        return voice;
    }
    voice.with_speaker(agentd_core::Speaker::new(&config.tts.play))
}

/// Wire up whatever the config has, and be honest about what it does not.
///
/// A half-configured endpoint (a URL with no model name) is reported as absent rather than
/// guessed at: the model name is what tells the server which weights to load, and there is no
/// sensible default for it.
pub fn voice_from(asr: Option<HttpAsr>, tts: Option<HttpTts>) -> Voice {
    use std::sync::Arc;
    match (asr, tts) {
        (Some(asr), Some(tts)) => Voice::new(Arc::new(asr), Arc::new(tts)),
        (Some(asr), None) => {
            let silent = AgentdSilent("tts");
            Voice::new(Arc::new(asr), Arc::new(silent))
        }
        (None, Some(tts)) => {
            let silent = AgentdSilent("asr");
            Voice::new(Arc::new(silent), Arc::new(tts))
        }
        (None, None) => Voice::silent(),
    }
}

/// One half of the pair, absent.
///
/// `agentd_core::voice::Silent` covers both; this thin wrapper exists only so `voice_from` can
/// build a mixed `Voice` without a second type per trait.
#[derive(Debug)]
struct AgentdSilent(&'static str);

impl Asr for AgentdSilent {
    fn name(&self) -> &'static str {
        "none"
    }

    fn available(&self) -> bool {
        false
    }

    fn transcribe(&self, _clip: Clip) -> BoxFuture<'_, Result<Transcript, VoiceError>> {
        let which = self.0;
        Box::pin(async move { Err(VoiceError::Unavailable(which)) })
    }
}

impl Tts for AgentdSilent {
    fn name(&self) -> &'static str {
        "none"
    }

    fn available(&self) -> bool {
        false
    }

    fn speak(&self, _text: String) -> BoxFuture<'_, Result<Clip, VoiceError>> {
        let which = self.0;
        Box::pin(async move { Err(VoiceError::Unavailable(which)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_half_configured_pair_reports_the_missing_half() {
        let voice = voice_from(
            None,
            Some(HttpTts::new(
                Backend::new("http://x/v1", "m", None),
                "v",
                "wav",
            )),
        );
        assert!(!voice.asr.available());
        assert!(voice.tts.available());
        assert_eq!(voice.asr.name(), "none");
    }
}
