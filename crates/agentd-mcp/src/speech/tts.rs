use agentd_core::voice::{AudioFormat, BoxFuture, Clip, ClipStream, StreamMeta, Tts, VoiceError};

use super::Backend;
use super::stream::{LOOKAHEAD, siphon, speakable};

/// Text → speech, against `POST {base}/audio/speech`.
#[derive(Debug, Clone)]
pub struct HttpTts {
    pub(super) backend: Backend,
    pub(super) voice: String,
    format: String,
    /// What a bare PCM stream is sampled at. Containers carry their own rate; a stream of
    /// `s16le` samples does not, and a player that guesses plays a chipmunk.
    sample_rate: u32,
}

impl HttpTts {
    pub fn new(backend: Backend, voice: impl Into<String>, format: impl Into<String>) -> Self {
        Self {
            backend,
            voice: voice.into(),
            format: format.into(),
            sample_rate: 24_000,
        }
    }

    /// The same mouth, with the rate its streams are actually sampled at.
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
            // Trust the header over the request: servers quietly upgrade to a better container
            // when the voice they were asked for cannot produce the one requested, and playing
            // MP3 as WAV is silence at best.
            let declared = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(AudioFormat::from_mime);
            let bytes = crate::fetch::capped(response, "the speech server")
                .await
                .map_err(VoiceError::Backend)?
                .to_vec();
            if bytes.is_empty() {
                return Err(VoiceError::Backend("tts returned no audio".to_owned()));
            }
            let format = declared
                .or_else(|| AudioFormat::from_mime(&self.format))
                .unwrap_or(AudioFormat::Mp3);
            Ok(Clip {
                format,
                // Containers carry their own rate; only bare PCM needs this and this backend
                // never returns bare PCM.
                sample_rate_hz: 0,
                channels: 0,
                bytes,
            })
        })
    }

    /// The sentence in pieces, and the sentences after it pipelined behind it.
    ///
    /// Two different latencies are at stake. The first is the transport: a server that streams
    /// hands back its first eighty milliseconds while it is still synthesising the rest, and
    /// waiting for the whole clip throws that away. The second is the one that survives a server
    /// which *does not* stream — Qwen3-TTS emits one blob after the last frame, 18 s for a long
    /// paragraph — and that one is fixed by splitting the answer into clauses and synthesising
    /// them one after another: the player is already speaking clause one while clause two is
    /// still being generated.
    fn speak_stream(&self, text: String) -> BoxFuture<'_, Result<ClipStream, VoiceError>> {
        Box::pin(async move {
            let pieces = speakable(&text);
            let Some(first) = pieces.first() else {
                return Err(VoiceError::BadAudio("nothing to say".to_owned()));
            };
            // The first request is made before the body starts, so a server that is not there is
            // a 500 the page can show, not a stream that ends in silence.
            let open = self.open(first).await?;
            let (tx, chunks) = tokio::sync::mpsc::channel(8);
            let me = self.clone();
            let rest = pieces[1..].to_vec();
            tokio::spawn(async move {
                // Two clauses in flight, not one. The speech server answers each request in
                // about its own duration — a two-second clause takes two and a half — so a
                // strictly serial producer falls behind playback after the second clause and the
                // listener hears a gap. Measured against Qwen3-TTS: two concurrent clauses take
                // 2.9 s where two sequential ones take 5.2 s.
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
                            // The listener hung up: nobody wants the next sentence.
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
                meta: StreamMeta {
                    format: AudioFormat::Pcm16,
                    sample_rate_hz: self.sample_rate,
                    channels: 1,
                },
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
        assert_eq!(
            AudioFormat::from_mime("audio/webm;codecs=opus"),
            Some(AudioFormat::Webm)
        );
        assert_eq!(AudioFormat::from_mime("audio/ogg"), Some(AudioFormat::Opus));
        assert_eq!(AudioFormat::from_mime("text/plain"), None);
    }

    #[tokio::test]
    async fn a_dead_endpoint_says_so_instead_of_hanging() {
        let tts = HttpTts::new(Backend::new("http://127.0.0.1:1/v1", "m", None), "v", "wav");
        // Port 1 is reserved and refuses immediately; the point is that the failure is a
        // sentence about the server rather than a panic or a 30-second wait.
        let error = tts.speak("hello".into()).await.expect_err("must fail");
        assert!(matches!(error, VoiceError::Backend(_)), "{error:?}");
        assert!(error.is_transient());
    }
}
