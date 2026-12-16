use super::Backend;
use agentd_core::voice::{Asr, BoxFuture, Clip, Transcript, VoiceError};
#[derive(Debug)]
pub struct HttpAsr {
    backend: Backend,
    language: Option<String>,
}
impl HttpAsr {
    pub fn new(backend: Backend, language: Option<String>) -> Self {
        Self { backend, language: language.filter(|v| !v.trim().is_empty()) }
    }
}
impl Asr for HttpAsr {
    fn name(&self) -> &'static str {
        "http"
    }
    fn transcribe(&self, clip: Clip) -> BoxFuture<'_, Result<Transcript, VoiceError>> {
        Box::pin(async move {
            if clip.bytes.is_empty() {
                return Err(VoiceError::BadAudio("the recording was empty".to_owned()));
            }
            let format = clip.format;
            let part = reqwest::multipart::Part::bytes(clip.bytes)
                .file_name(format!("speech.{}", format.extension()))
                .mime_str(format.mime())
                .map_err(|e| VoiceError::BadAudio(format!("{e}")))?;
            let mut form = reqwest::multipart::Form::new()
                .text("model", self.backend.model.clone())
                .text("response_format", "json")
                .part("file", part);
            if let Some(language) = &self.language {
                form = form.text("language", language.clone());
            }
            let response = self
                .backend
                .request(&self.backend.url("audio/transcriptions"))
                .multipart(form)
                .send()
                .await
                .map_err(|e| VoiceError::Backend(format!("could not reach asr: {e}")))?;
            let status = response.status();
            if !status.is_success() {
                return Err(Backend::refuse(status, response).await);
            }
            let body: serde_json::Value =
                response.json().await.map_err(|e| VoiceError::Backend(format!("asr answered nonsense: {e}")))?;
            let text = body
                .get("text")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| VoiceError::Backend("asr answered without a `text` field".to_owned()))?
                .trim()
                .to_owned();
            Ok(Transcript {
                text,
                language: body
                    .get("language")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| self.language.clone()),
                is_final: true,
            })
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use agentd_core::voice::AudioFormat;
    #[test]
    fn the_upload_extension_matches_the_bytes() {
        assert_eq!(AudioFormat::Webm.extension(), "webm");
        assert_eq!(AudioFormat::Mp3.extension(), "mp3");
        assert_eq!(AudioFormat::Opus.mime(), "audio/ogg");
    }
    #[tokio::test]
    async fn an_empty_recording_never_reaches_the_network() {
        let asr = HttpAsr::new(Backend::new("http://127.0.0.1:1/v1", "whisper", None), None);
        let clip = Clip { format: AudioFormat::Webm, sample_rate_hz: 0, channels: 0, bytes: Vec::new() };
        let error = asr.transcribe(clip).await.expect_err("empty must fail");
        assert!(matches!(error, VoiceError::BadAudio(_)), "{error:?}");
    }
}
