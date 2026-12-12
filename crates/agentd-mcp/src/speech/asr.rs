use agentd_core::voice::{Asr, BoxFuture, Clip, Transcript, VoiceError};

use super::Backend;

/// Speech → text, against `POST {base}/audio/transcriptions`.
#[derive(Debug)]
pub struct HttpAsr {
    backend: Backend,
    language: Option<String>,
}

impl HttpAsr {
    pub fn new(backend: Backend, language: Option<String>) -> Self {
        Self {
            backend,
            language: language.filter(|value| !value.trim().is_empty()),
        }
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
                .map_err(|error| VoiceError::BadAudio(format!("{error}")))?;
            let mut form = reqwest::multipart::Form::new()
                .text("model", self.backend.model.clone())
                // `json` rather than `verbose_json`: the timings are a fleet-monitoring feature
                // and the extra fields double the size of every reply.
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
                .map_err(|error| VoiceError::Backend(format!("could not reach asr: {error}")))?;
            let status = response.status();
            if !status.is_success() {
                let body = crate::fetch::capped(response, "the speech server")
                    .await
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or_default();
                return Err(Backend::failure(status, body));
            }
            let body: serde_json::Value = response
                .json()
                .await
                .map_err(|error| VoiceError::Backend(format!("asr answered nonsense: {error}")))?;
            let text = body
                .get("text")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    VoiceError::Backend("asr answered without a `text` field".to_owned())
                })?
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
        let clip = Clip {
            format: AudioFormat::Webm,
            sample_rate_hz: 0,
            channels: 0,
            bytes: Vec::new(),
        };
        let error = asr.transcribe(clip).await.expect_err("empty must fail");
        assert!(matches!(error, VoiceError::BadAudio(_)), "{error:?}");
    }
}
