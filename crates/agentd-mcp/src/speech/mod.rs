use agentd_core::voice::{Asr, BoxFuture, Clip, Transcript, Tts, Voice, VoiceError};
use std::time::Duration;
mod asr;
mod stream;
mod tts;
pub use asr::HttpAsr;
pub use tts::HttpTts;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
#[derive(Debug, Clone)]
pub struct Backend {
    pub base: String,
    pub model: String,
    pub key: Option<String>,
    client: reqwest::Client,
    stream_client: reqwest::Client,
}
impl Backend {
    pub fn new(base: impl Into<String>, model: impl Into<String>, key: Option<String>) -> Self {
        let client = reqwest::Client::builder().timeout(REQUEST_TIMEOUT).build().expect("HTTP client configuration");
        let stream_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("stream HTTP client configuration");
        Self { base: base.into(), model: model.into(), key, client, stream_client }
    }
    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base.trim_end_matches('/'), path)
    }
    fn request(&self, url: &str) -> reqwest::RequestBuilder {
        self.authorise(self.client.post(url))
    }
    fn streaming_request(&self, url: &str) -> reqwest::RequestBuilder {
        self.authorise(self.stream_client.post(url))
    }
    fn authorise(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.key.as_deref() {
            Some(key) if !key.is_empty() => request.bearer_auth(key),
            _ => request,
        }
    }
    fn failure(status: reqwest::StatusCode, body: String) -> VoiceError {
        let line = body.lines().next().unwrap_or("").trim();
        let line = if line.len() > 200 { &line[..200] } else { line };
        VoiceError::Backend(format!("{status}: {line}"))
    }
    async fn refuse(status: reqwest::StatusCode, response: reqwest::Response) -> VoiceError {
        let body = match crate::fetch::capped(response, "the speech server").await {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => format!("(could not read error body: {error})"),
        };
        Self::failure(status, body)
    }
}
#[cfg(feature = "config")]
pub fn from_config(config: &agentd_config::Config) -> agentd_core::Voice {
    let asr = config.asr.is_set().then(|| {
        HttpAsr::new(
            Backend::new(config.asr.base.clone(), config.asr.model.clone(), config.asr.key.clone()),
            config.asr.language.clone(),
        )
    });
    let tts = config.tts.is_set().then(|| {
        HttpTts::new(
            Backend::new(config.tts.base.clone(), config.tts.model.clone(), config.tts.key.clone()),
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
pub fn voice_from(asr: Option<HttpAsr>, tts: Option<HttpTts>) -> Voice {
    use std::sync::Arc;
    match (asr, tts) {
        (Some(asr), Some(tts)) => Voice::new(Arc::new(asr), Arc::new(tts)),
        (Some(asr), None) => Voice::new(Arc::new(asr), Arc::new(AgentdSilent("tts"))),
        (None, Some(tts)) => Voice::new(Arc::new(AgentdSilent("asr")), Arc::new(tts)),
        (None, None) => Voice::silent(),
    }
}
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
        let voice = voice_from(None, Some(HttpTts::new(Backend::new("http://x/v1", "m", None), "v", "wav")));
        assert!(!voice.asr.available());
        assert!(voice.tts.available());
        assert_eq!(voice.asr.name(), "none");
    }
}
