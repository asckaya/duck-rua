use agentd_core::voice::{AudioFormat, BoxFuture, Clip, ClipStream, StreamMeta, Tts, VoiceError};

use super::Backend;
use super::stream::{LOOKAHEAD, siphon, speakable};

#[derive(Debug, Clone)]
pub struct HttpTts {
    pub(super) backend: Backend,
    pub(super) voice: String,
    format: String,
    sample_rate: u32,
}

impl HttpTts {
    pub fn new(backend: Backend, voice: impl Into<String>, format: impl Into<String>) -> Self {
        Self { backend, voice: voice.into(), format: format.into(), sample_rate: 24_000 }
    }

    #[must_use]
    pub fn with_sample_rate(mut self, hz: u32) -> Self {
        self.sample_rate = hz.max(1);
        self
    }
}

impl Tts for HttpTts {
    fn name(&self) -> &'static str {
        "http"
    }

    fn speak(&self, text: String) -> BoxFuture<'_, Result<Clip, VoiceError>> {
        Box::pin(async move {
            let text = text.trim().to_owned();
            if text.is_empty() {
                return Err(VoiceError::BadAudio("nothing to say".to_owned()));
            }
            let body = serde_json::json!({
                "model": self.backend.model,
                "input": text,
                "voice": self.voice,
                "response_format": self.format,
            });
            let response = self
                .backend
                .request(&self.backend.url("audio/speech"))
                .json(&body)
                .send()
                .await
                .map_err(|error| VoiceError::Backend(format!("could not reach tts: {error}")))?;
            let status = response.status();
            if !status.is_success() {
                let body = crate::fetch::capped(response, "the speech server")
                    .await
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or_default();
                return Err(Backend::failure(status, body));
            }
            let declared = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(AudioFormat::from_mime);
            let bytes =
                crate::fetch::capped(response, "the speech server").await.map_err(VoiceError::Backend)?.to_vec();
            if bytes.is_empty() {
                return Err(VoiceError::Backend("tts returned no audio".to_owned()));
            }
            let format = declared.or_else(|| AudioFormat::from_mime(&self.format)).unwrap_or(AudioFormat::Mp3);
            Ok(Clip { format, sample_rate_hz: 0, channels: 0, bytes })
        })
    }

    fn speak_stream(&self, text: String) -> BoxFuture<'_, Result<ClipStream, VoiceError>> {
        Box::pin(async move {
            let pieces = speakable(&text);
            let Some(first) = pieces.first() else {
                return Err(VoiceError::BadAudio("nothing to say".to_owned()));
            };
            let open = self.open(first).await?;
            let (tx, chunks) = tokio::sync::mpsc::channel(8);
            let me = self.clone();
            let rest = pieces[1..].to_vec();
            tokio::spawn(async move {
                let mut ahead = std::collections::VecDeque::new();
                ahead.push_back(siphon(me.clone(), Some(open), String::new()));
                let mut next = 0;
                while ahead.len() < LOOKAHEAD && next < rest.len() {
                    ahead.push_back(siphon(me.clone(), None, rest[next].clone()));
                    next += 1;
                }
                while let Some(mut clause) = ahead.pop_front() {
                    while let Some(item) = clause.recv().await {
                        if tx.send(item).await.is_err() {
                            return;
                        }
                    }
                    if next < rest.len() {
                        ahead.push_back(siphon(me.clone(), None, rest[next].clone()));
                        next += 1;
                    }
                }
            });
            Ok(ClipStream {
                meta: StreamMeta { format: AudioFormat::Pcm16, sample_rate_hz: self.sample_rate, channels: 1 },
                chunks,
            })
        })
    }
} // end Tts

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_content_type_with_parameters_is_still_webm() {
        assert_eq!(AudioFormat::from_mime("audio/webm;codecs=opus"), Some(AudioFormat::Webm));
        assert_eq!(AudioFormat::from_mime("audio/ogg"), Some(AudioFormat::Opus));
        assert_eq!(AudioFormat::from_mime("text/plain"), None);
    }

    #[tokio::test]
    async fn a_dead_endpoint_says_so_instead_of_hanging() {
        let tts = HttpTts::new(Backend::new("http://127.0.0.1:1/v1", "m", None), "v", "wav");
        let error = tts.speak("hello".into()).await.expect_err("must fail");
        assert!(matches!(error, VoiceError::Backend(_)), "{error:?}");
        assert!(error.is_transient());
    }
}
