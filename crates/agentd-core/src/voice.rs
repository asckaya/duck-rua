use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Pcm16,
    Wav,
    Opus,
    Webm,
    Mp3,
}

impl AudioFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Pcm16 => "audio/pcm",
            Self::Wav => "audio/wav",
            Self::Opus => "audio/ogg",
            Self::Webm => "audio/webm",
            Self::Mp3 => "audio/mpeg",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Pcm16 => "pcm",
            Self::Wav => "wav",
            Self::Opus | Self::Webm => "webm",
            Self::Mp3 => "mp3",
        }
    }

    pub fn from_mime(mime: &str) -> Option<Self> {
        let mime = mime.split(';').next().unwrap_or(mime).trim().to_ascii_lowercase();
        match mime.as_str() {
            "audio/webm" | "video/webm" => Some(Self::Webm),
            "audio/ogg" | "application/ogg" | "audio/opus" => Some(Self::Opus),
            "audio/wav" | "audio/wave" | "audio/x-wav" => Some(Self::Wav),
            "audio/mpeg" | "audio/mp3" => Some(Self::Mp3),
            "audio/l16" | "audio/pcm" => Some(Self::Pcm16),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct Clip {
    pub format: AudioFormat,
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clip")
            .field("format", &self.format)
            .field("sample_rate_hz", &self.sample_rate_hz)
            .field("channels", &self.channels)
            .field("bytes", &format_args!("{}B", self.bytes.len()))
            .finish()
    }
}

impl Clip {
    pub fn duration_secs(&self) -> Option<f64> {
        match self.format {
            AudioFormat::Pcm16 => {
                let frame = 2 * u32::from(self.channels);
                (frame > 0 && self.sample_rate_hz > 0)
                    .then(|| self.bytes.len() as f64 / f64::from(frame * self.sample_rate_hz))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub is_final: bool,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum VoiceError {
    #[error("no speech backend configured ({0})")]
    Unavailable(&'static str),
    #[error("speech backend failed: {0}")]
    Backend(String),
    #[error("audio no client could use: {0}")]
    BadAudio(String),
}

impl VoiceError {
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Backend(_))
    }
}

pub trait Asr: Send + Sync {
    fn name(&self) -> &'static str;

    fn available(&self) -> bool {
        true
    }

    fn transcribe(&self, clip: Clip) -> BoxFuture<'_, Result<Transcript, VoiceError>>;
}

pub trait Tts: Send + Sync {
    fn name(&self) -> &'static str;

    fn available(&self) -> bool {
        true
    }

    fn speak(&self, text: String) -> BoxFuture<'_, Result<Clip, VoiceError>>;

    fn speak_stream(&self, text: String) -> BoxFuture<'_, Result<ClipStream, VoiceError>> {
        Box::pin(async move {
            let clip = self.speak(text).await?;
            let meta = ClipStream::meta_of(&clip);
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            let _ = tx.send(Ok(clip.bytes)).await;
            Ok(ClipStream { meta, chunks: rx })
        })
    }
}

pub struct ClipStream {
    pub meta: StreamMeta,
    pub chunks: tokio::sync::mpsc::Receiver<Result<Vec<u8>, VoiceError>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamMeta {
    pub format: AudioFormat,
    pub sample_rate_hz: u32,
    pub channels: u8,
}

impl ClipStream {
    fn meta_of(clip: &Clip) -> StreamMeta {
        StreamMeta { format: clip.format, sample_rate_hz: clip.sample_rate_hz, channels: clip.channels }
    }
}

impl std::fmt::Debug for ClipStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipStream").field("meta", &self.meta).finish()
    }
}

#[derive(Clone)]
pub struct Voice {
    pub asr: Arc<dyn Asr>,
    pub tts: Arc<dyn Tts>,
    pub speaker: Option<Arc<crate::speaker::Speaker>>,
}

impl std::fmt::Debug for Voice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Voice")
            .field("asr", &self.asr.name())
            .field("tts", &self.tts.name())
            .field("speaker", &self.speaker.as_ref().and_then(|s| s.describe()))
            .finish()
    }
}

impl Voice {
    pub fn silent() -> Self {
        Self { asr: Arc::new(Silent), tts: Arc::new(Silent), speaker: None }
    }

    pub fn new(asr: Arc<dyn Asr>, tts: Arc<dyn Tts>) -> Self {
        Self { asr, tts, speaker: None }
    }

    #[must_use]
    pub fn with_speaker(mut self, speaker: crate::speaker::Speaker) -> Self {
        self.speaker = speaker.is_set().then(|| Arc::new(speaker));
        self
    }

    pub fn capability(&self) -> Capability {
        Capability {
            asr: self.asr.available(),
            tts: self.tts.available(),
            asr_backend: self.asr.name().to_owned(),
            tts_backend: self.tts.name().to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Capability {
    pub asr: bool,
    pub tts: bool,
    pub asr_backend: String,
    pub tts_backend: String,
}

#[derive(Debug, Clone, Copy)]
pub struct Silent;

impl Asr for Silent {
    fn name(&self) -> &'static str {
        "none"
    }

    fn available(&self) -> bool {
        false
    }

    fn transcribe(&self, _clip: Clip) -> BoxFuture<'_, Result<Transcript, VoiceError>> {
        Box::pin(async { Err(VoiceError::Unavailable("asr")) })
    }
}

impl Tts for Silent {
    fn name(&self) -> &'static str {
        "none"
    }

    fn available(&self) -> bool {
        false
    }

    fn speak(&self, _text: String) -> BoxFuture<'_, Result<Clip, VoiceError>> {
        Box::pin(async { Err(VoiceError::Unavailable("tts")) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_silent_robot_says_so_instead_of_hanging() {
        let voice = Voice::silent();
        let error = voice.tts.speak("hello".to_owned()).await.unwrap_err();
        assert!(matches!(error, VoiceError::Unavailable("tts")));
        assert!(!error.is_transient(), "a missing backend must not be retried");

        let cap = voice.capability();
        assert!(!cap.tts && !cap.asr);
        assert_eq!(cap.tts_backend, "none");
    }

    #[test]
    fn pcm_duration_is_arithmetic_and_containers_are_not() {
        let pcm = Clip { format: AudioFormat::Pcm16, sample_rate_hz: 16_000, channels: 1, bytes: vec![0; 32_000] };
        assert_eq!(pcm.duration_secs(), Some(1.0));

        let opus = Clip { format: AudioFormat::Opus, ..pcm };
        assert_eq!(opus.duration_secs(), None, "a container's size is not its length");
    }
}
