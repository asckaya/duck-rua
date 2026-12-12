//! Speech in, speech out — as two ports, not as an audio stack.
//!
//! # Why this is a port and not an implementation
//!
//! On this robot the sound card already belongs to somebody: the xiaozhi process opens
//! `duck_capture` / `duck_playback` through its own `ALSA_CONFIG_PATH` (see
//! `board/xiaozhi/alsa-xiaozhi.conf`, whose first line says so). A second process opening the
//! same PCM is not a tuning problem, it is a different robot. So `agentd` never touches ALSA:
//! it produces and consumes [`Clip`]s, and whoever owns the speaker plays them.
//!
//! That single rule is what makes "run it on the board or call it over the network" a
//! deployment choice rather than a rewrite. Today the board runs *only* wake-word spotting
//! locally (`sherpa-onnx` `KeywordSpotter`, int8, 2 threads); ASR and TTS are both server-side,
//! reached over a WebSocket that the xiaozhi client already holds. Nothing here assumes that
//! stays true.
//!
//! # The asymmetry that matters
//!
//! Input and output have different failure modes, and pretending otherwise is what makes voice
//! agents feel broken:
//!
//! - **ASR is push.** Interim transcripts arrive while the person is still talking; the agent
//!   loop must never block on a microphone. So a caller pushes [`Transcript`]s in and looks at
//!   `is_final` rather than awaiting a function.
//! - **TTS is fire-and-forget.** A duck that is walking to a target must not stop walking
//!   because it started a sentence. [`Tts::speak`] returns audio for the *owning* process to
//!   play; nothing in the motion path waits for it.
//!
//! Both are `dyn`-safe on purpose: which backend runs is a config decision made at startup, and
//! a trait object is the smallest thing that expresses that. The `BoxFuture` alias below is
//! hand-rolled for the same reason — `async fn` in a trait is not object-safe, and pulling in
//! `async-trait` (a proc macro, an allocation, and a `#[async_trait]` on every impl) to save
//! nine lines would be the tail wagging the dog.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// A boxed future. `Send` because every backend is an HTTP client.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the bytes are. Explicit rather than a MIME string: a `Vec<u8>` whose format is a
/// comment is how audio ends up played as the wrong thing, quietly, at the wrong speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    /// Signed 16-bit little-endian, interleaved.
    Pcm16,
    /// RIFF/WAVE container.
    Wav,
    /// Ogg-encapsulated Opus — what the xiaozhi link carries.
    Opus,
    /// WebM/Opus — what a browser's `MediaRecorder` produces by default.
    Webm,
    /// MPEG audio, the format most speech servers hand back.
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

    /// The file extension a multipart upload should carry.
    ///
    /// Servers sniff this to pick a decoder, so it has to match the bytes rather than the
    /// container the sender happened to name.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pcm16 => "pcm",
            Self::Wav => "wav",
            Self::Opus | Self::Webm => "webm",
            Self::Mp3 => "mp3",
        }
    }

    /// Guess from a `Content-Type`, because that is all a browser tells us.
    ///
    /// The parameters are stripped first: Chrome sends `audio/webm;codecs=opus`, and a naive
    /// prefix match on the whole string lands on nothing — which would throw away a recording
    /// somebody had already spoken into.
    pub fn from_mime(mime: &str) -> Option<Self> {
        let mime = mime
            .split(';')
            .next()
            .unwrap_or(mime)
            .trim()
            .to_ascii_lowercase();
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

/// A block of audio, with enough metadata to be played correctly by somebody else.
#[derive(Clone)]
pub struct Clip {
    pub format: AudioFormat,
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Clip {
    /// Never print the samples: a 3-second clip is 96 kB of integers in a log line.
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
    /// Seconds of audio, or `None` for a container whose length is not derivable from its size.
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

/// One ASR result. Partial results carry `is_final: false` and are allowed to be wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    /// BCP-47 where the backend knows it. Absent means "not detected", never "English".
    pub language: Option<String>,
    /// Whether the backend will revise this any further.
    pub is_final: bool,
}

impl Transcript {
    pub fn finalised(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            language: None,
            is_final: true,
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum VoiceError {
    /// No backend is configured. Not a fault: a duck with no TTS is a legitimate build.
    #[error("no speech backend configured ({0})")]
    Unavailable(&'static str),
    #[error("speech backend failed: {0}")]
    Backend(String),
    #[error("audio no client could use: {0}")]
    BadAudio(String),
}

impl VoiceError {
    /// Whether retrying could plausibly work. A missing backend never will, and a caller that
    /// retries it forever is a caller that burns a battery to learn nothing.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Backend(_))
    }
}

/// Speech → text.
pub trait Asr: Send + Sync {
    /// A short name for diagnostics — `observe` reports it so a model knows whose ears it has.
    fn name(&self) -> &'static str;

    /// Whether this backend can actually do anything. A configured-but-broken backend says
    /// `true`: it exists, it is just failing, and the two are different things to report.
    fn available(&self) -> bool {
        true
    }

    fn transcribe(&self, clip: Clip) -> BoxFuture<'_, Result<Transcript, VoiceError>>;
}

/// Text → speech.
///
/// The returned [`Clip`] is *handed back*, not played here. Playing it means owning the
/// playback device, and that is somebody else's job on this robot.
pub trait Tts: Send + Sync {
    fn name(&self) -> &'static str;

    fn available(&self) -> bool {
        true
    }

    fn speak(&self, text: String) -> BoxFuture<'_, Result<Clip, VoiceError>>;

    /// The same sentence, in the order it becomes audible.
    ///
    /// A speech server that streams hands back the first eighty milliseconds while it is still
    /// synthesising the rest, and a caller that waits for the whole clip throws that away: a
    /// three-second answer arrives as three seconds of silence and then a sentence. The default
    /// wraps [`Tts::speak`], so a backend that cannot stream still satisfies the port — it just
    /// delivers one chunk.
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

/// Audio arriving in pieces, plus the one thing a player has to know before the first sample.
///
/// `chunks` yields `Err` at most once, and only for a failure *after* the headers — a server
/// that never answered is the `Err` from the call, not something arriving later. It ends when
/// the sentence does.
pub struct ClipStream {
    pub meta: StreamMeta,
    pub chunks: tokio::sync::mpsc::Receiver<Result<Vec<u8>, VoiceError>>,
}

/// Format of a stream. Separate from [`Clip`] because a streaming container has no length and a
/// caller that reaches for `bytes` here is a caller that wanted the buffered port instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamMeta {
    pub format: AudioFormat,
    pub sample_rate_hz: u32,
    pub channels: u8,
}

impl ClipStream {
    fn meta_of(clip: &Clip) -> StreamMeta {
        StreamMeta {
            format: clip.format,
            sample_rate_hz: clip.sample_rate_hz,
            channels: clip.channels,
        }
    }
}

impl std::fmt::Debug for ClipStream {
    /// The receiver is not printable in any useful way, and a peek at the samples never is.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipStream")
            .field("meta", &self.meta)
            .finish()
    }
}

/// Both ports, wired to whatever the deployment chose, plus the robot's own speaker.
///
/// The speaker is part of the pairing rather than a separate tool because the two are only
/// useful together: a box that can make speech and has nowhere to put it is a box that talks
/// into the browser, and a speaker with no synthesiser has nothing to play.
#[derive(Clone)]
pub struct Voice {
    pub asr: Arc<dyn Asr>,
    pub tts: Arc<dyn Tts>,
    /// `None` when the deployment named no player. Then the page is the only place a sentence
    /// is heard, which is what a laptop running the panel wants.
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
    /// A robot that can hear nothing and say nothing. The agent loop, the tools and the skills
    /// are all still correct with this — which is the point of having it.
    pub fn silent() -> Self {
        Self {
            asr: Arc::new(Silent),
            tts: Arc::new(Silent),
            speaker: None,
        }
    }

    pub fn new(asr: Arc<dyn Asr>, tts: Arc<dyn Tts>) -> Self {
        Self {
            asr,
            tts,
            speaker: None,
        }
    }

    /// The same ears and mouth, with somewhere on this robot to play the sentences.
    #[must_use]
    pub fn with_speaker(mut self, speaker: crate::speaker::Speaker) -> Self {
        self.speaker = speaker.is_set().then(|| Arc::new(speaker));
        self
    }

    /// Whether a sentence would come out of *this* robot rather than out of a browser.
    pub fn speaks_here(&self) -> bool {
        self.speaker.is_some() && self.tts.available()
    }

    /// What to report to the model, so it does not offer to talk and then fail.
    pub fn capability(&self) -> Capability {
        Capability {
            asr: self.asr.available(),
            tts: self.tts.available(),
            asr_backend: self.asr.name().to_owned(),
            tts_backend: self.tts.name().to_owned(),
        }
    }
}

/// Whether speech exists, in the shape `observe` publishes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Capability {
    pub asr: bool,
    pub tts: bool,
    /// Owned, not `&'static str`: an observation is serialised and read back by other
    /// processes, and a borrowed name would make that impossible for no gain.
    pub asr_backend: String,
    pub tts_backend: String,
}

/// The do-nothing backend. Answers every call with a clear refusal rather than silence, so
/// "the model said nothing" and "there is no speaker" are distinguishable in a log.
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
        assert!(
            !error.is_transient(),
            "a missing backend must not be retried"
        );

        let cap = voice.capability();
        assert!(!cap.tts && !cap.asr);
        assert_eq!(cap.tts_backend, "none");
    }

    #[test]
    fn pcm_duration_is_arithmetic_and_containers_are_not() {
        let pcm = Clip {
            format: AudioFormat::Pcm16,
            sample_rate_hz: 16_000,
            channels: 1,
            bytes: vec![0; 32_000],
        };
        assert_eq!(pcm.duration_secs(), Some(1.0));

        let opus = Clip {
            format: AudioFormat::Opus,
            ..pcm
        };
        assert_eq!(
            opus.duration_secs(),
            None,
            "a container's size is not its length"
        );
    }
}
