//! The robot's own mouth: a command that reads PCM on stdin and plays it.
//!
//! # Why a command and not an ALSA binding
//!
//! The sound card on this board is already spoken for — `xiaozhi` opens `duck_playback`, a
//! `dmix` device declared in `/etc/asound.conf` precisely so that two processes can be heard at
//! once. `agentd` therefore has no business owning the PCM, and linking `libasound` would pin the
//! binary to one platform for a job `aplay` already does: read samples on stdin, hand them to the
//! hardware, exit.
//!
//! So the deployment names the command, and this module is the pipe:
//!
//! ```toml
//! [tts]
//! play = "aplay -q -D duck_playback -t raw -f S16_LE -r {rate} -c {channels}"
//! ```
//!
//! `{rate}` and `{channels}` are substituted from the stream's own metadata, because a raw PCM
//! stream carries no header and guessing turns a voice into a chipmunk. An empty `play` means the
//! robot has no mouth: the words still reach the page, which plays them in the browser.
//!
//! # Why the pipe is the point
//!
//! The speech server streams a sentence as it is synthesised (see [`Tts::speak_stream`]). Writing
//! each chunk into the player's stdin as it arrives means the first syllable is audible while the
//! rest of the sentence is still being made — the same trick the browser side uses, except that
//! here it is the duck's own speaker.

use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;

use crate::voice::{AudioFormat, StreamMeta, Tts, VoiceError};

/// How long a sentence may take to come out before the player is treated as stuck.
///
/// Generous on purpose: a three-second sentence through a `dmix` device that another process is
/// also writing to can queue behind it, and killing a player mid-word is worse than a slow word.
const PATIENCE: Duration = Duration::from_secs(120);

/// What came out, for a caller that wants to say so in a log or a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spoken {
    /// Bytes of audio handed to the player.
    pub bytes: usize,
    /// Wall time from the first chunk to the player exiting.
    pub took: Duration,
}

/// A player command, or the absence of one.
///
/// `Clone` because it is read from a `Voice` that tools hold; the words are a handful of strings
/// and cloning them is cheaper than the lock that would otherwise be needed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Speaker {
    words: Vec<String>,
}

impl Speaker {
    /// Parse a command line. Whitespace separates words, and there is no shell: a config file
    /// that could run `sh -c` would be a config file that is code.
    pub fn new(template: &str) -> Self {
        let words: Vec<String> = template
            .split_whitespace()
            .map(std::string::ToString::to_string)
            .collect();
        Self { words }
    }

    /// A robot with no speaker. The page is then the only place a sentence can be heard.
    pub fn none() -> Self {
        Self { words: Vec::new() }
    }

    pub fn is_set(&self) -> bool {
        !self.words.is_empty()
    }

    /// The command as configured, for `/api/status` and for the log line at startup.
    pub fn describe(&self) -> Option<String> {
        self.is_set().then(|| self.words.join(" "))
    }

    /// The argument vector for one stream, with the placeholders filled in.
    pub fn argv(&self, meta: StreamMeta) -> Vec<String> {
        self.words
            .iter()
            .map(|word| {
                word.replace("{rate}", &meta.sample_rate_hz.to_string())
                    .replace("{channels}", &meta.channels.to_string())
            })
            .collect()
    }

    /// Synthesise a sentence and play it here.
    ///
    /// Fails rather than staying silent when the sentence is not playable as raw PCM: a server
    /// answering `audio/mpeg` is a server that ignored `response_format`, and piping MP3 frames
    /// into `aplay -t raw` is a burst of noise, not speech.
    pub async fn say(&self, tts: &dyn Tts, text: String) -> Result<Spoken, VoiceError> {
        if !self.is_set() {
            return Err(VoiceError::Unavailable("speaker"));
        }
        if !tts.available() {
            return Err(VoiceError::Unavailable("tts"));
        }
        let mut stream = tts.speak_stream(text).await?;
        let meta = stream.meta;
        if meta.format != AudioFormat::Pcm16 {
            return Err(VoiceError::BadAudio(format!(
                "the speaker plays raw PCM, and the server streamed {}",
                meta.format.mime()
            )));
        }

        let argv = self.argv(meta);
        let mut child = tokio::process::Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                VoiceError::Backend(format!("{} could not start: {error}", argv[0]))
            })?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| VoiceError::Backend("the player has no stdin".to_owned()))?;
        // The player's complaints are read concurrently: a pipe nobody drains fills up and blocks
        // the child, which looks exactly like a speaker that never finishes.
        let complaints = child.stderr.take().map(|mut stderr| {
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt as _;
                let mut said = String::new();
                let _ = stderr.read_to_string(&mut said).await;
                said
            })
        });

        let started = Instant::now();
        let mut bytes = 0usize;
        let mut wrote = Ok(());
        while let Some(chunk) = stream.chunks.recv().await {
            match chunk {
                Ok(samples) => {
                    bytes += samples.len();
                    if let Err(error) = stdin.write_all(&samples).await {
                        wrote = Err(VoiceError::Backend(format!(
                            "the player stopped listening after {bytes} bytes: {error}"
                        )));
                        break;
                    }
                }
                Err(error) => {
                    wrote = Err(error);
                    break;
                }
            }
        }
        // Closing stdin is what tells `aplay` the sentence is over; without it the player waits
        // for samples that will never come.
        drop(stdin);
        let waited = tokio::time::timeout(PATIENCE, child.wait()).await;
        let said = match complaints {
            Some(handle) => handle.await.unwrap_or_default(),
            None => String::new(),
        };
        if let Err(error) = wrote {
            let _ = child.start_kill();
            return Err(error);
        }
        match waited {
            Ok(Ok(status)) if status.success() => Ok(Spoken {
                bytes,
                took: started.elapsed(),
            }),
            Ok(Ok(status)) => Err(VoiceError::Backend(format!(
                "the player exited {status}{}",
                tail(&said)
            ))),
            Ok(Err(error)) => Err(VoiceError::Backend(format!("the player failed: {error}"))),
            Err(_) => {
                let _ = child.start_kill();
                Err(VoiceError::Backend(format!(
                    "the player was still going after {} s{}",
                    PATIENCE.as_secs(),
                    tail(&said)
                )))
            }
        }
    }
}

/// The last thing the player said, on one line — enough to know why, short enough for a log.
fn tail(said: &str) -> String {
    let line = said
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    if line.is_empty() {
        String::new()
    } else {
        format!(": {}", line.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::{Clip, ClipStream, Transcript};

    /// A backend that hands back exactly the chunks it was built with.
    struct Fixed {
        meta: StreamMeta,
        chunks: Vec<&'static [u8]>,
    }

    impl Tts for Fixed {
        fn name(&self) -> &'static str {
            "fixed"
        }

        fn speak(&self, _text: String) -> crate::voice::BoxFuture<'_, Result<Clip, VoiceError>> {
            Box::pin(async { Err(VoiceError::Unavailable("buffered")) })
        }

        fn speak_stream(
            &self,
            _text: String,
        ) -> crate::voice::BoxFuture<'_, Result<ClipStream, VoiceError>> {
            let meta = self.meta;
            let chunks = self.chunks.clone();
            Box::pin(async move {
                let (tx, rx) = tokio::sync::mpsc::channel(4);
                tokio::spawn(async move {
                    for piece in chunks {
                        if tx.send(Ok(piece.to_vec())).await.is_err() {
                            return;
                        }
                    }
                });
                Ok(ClipStream { meta, chunks: rx })
            })
        }
    }

    fn pcm(rate: u32, channels: u8) -> StreamMeta {
        StreamMeta {
            format: AudioFormat::Pcm16,
            sample_rate_hz: rate,
            channels,
        }
    }

    /// The words a config file writes are the argv the player gets, with the two numbers a raw
    /// stream cannot carry filled in.
    #[test]
    fn the_rate_and_the_channels_reach_the_command() {
        let speaker =
            Speaker::new("aplay -q -D duck_playback -t raw -f S16_LE -r {rate} -c {channels}");
        let argv = speaker.argv(pcm(24_000, 1));
        assert_eq!(
            args(&argv),
            "aplay -q -D duck_playback -t raw -f S16_LE -r 24000 -c 1"
        );
        // A different sentence can be a different rate; nothing is cached.
        assert_eq!(
            args(&speaker.argv(pcm(48_000, 2))),
            "aplay -q -D duck_playback -t raw -f S16_LE -r 48000 -c 2"
        );
    }

    /// No command is a robot with no mouth, which is a legitimate build rather than a fault.
    #[test]
    fn an_empty_command_is_no_speaker_at_all() {
        let speaker = Speaker::new("   ");
        assert!(!speaker.is_set());
        assert_eq!(speaker.describe(), None);
        assert_eq!(args(&speaker.argv(pcm(24_000, 1))), "");
    }

    /// The samples arrive, in order, and the player is told the sentence ended.
    #[tokio::test]
    async fn the_samples_are_what_the_player_reads() {
        let path = std::env::temp_dir().join(format!("agentd-speaker-{}.pcm", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let speaker = Speaker::new(&format!("tee {}", path.display()));
        let tts = Fixed {
            meta: pcm(24_000, 1),
            chunks: vec![&[1, 2, 3, 4], &[5, 6]],
        };

        let spoken = speaker.say(&tts, "hello".to_owned()).await.expect("said");
        assert_eq!(spoken.bytes, 6);
        assert_eq!(std::fs::read(&path).expect("file"), vec![1, 2, 3, 4, 5, 6]);
        let _ = std::fs::remove_file(&path);
    }

    /// A server that ignored `response_format` is refused by name instead of played as noise.
    #[tokio::test]
    async fn a_container_the_player_cannot_read_is_refused() {
        let speaker = Speaker::new("tee /dev/null");
        let tts = Fixed {
            meta: StreamMeta {
                format: AudioFormat::Mp3,
                sample_rate_hz: 24_000,
                channels: 1,
            },
            chunks: vec![&[0xff, 0xfb]],
        };
        match speaker.say(&tts, "hello".to_owned()).await {
            Err(VoiceError::BadAudio(said)) => assert!(said.contains("audio/mpeg"), "{said}"),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    /// A player that exits without reading says so, with the reason it printed.
    #[tokio::test]
    async fn a_player_that_refuses_says_why() {
        let speaker = Speaker::new("false");
        let tts = Fixed {
            meta: pcm(24_000, 1),
            chunks: vec![&[0u8; 480]],
        };
        match speaker.say(&tts, "hello".to_owned()).await {
            Err(error) => {
                let said = error.to_string();
                assert!(said.contains("exited"), "{said}");
            }
            Ok(spoken) => panic!("expected a failure, got {spoken:?}"),
        }
    }

    /// The same two ports, asked for a sentence when nothing was ever configured.
    #[tokio::test]
    async fn no_command_is_an_error_a_caller_can_read() {
        let tts = Fixed {
            meta: pcm(24_000, 1),
            chunks: vec![],
        };
        match Speaker::none().say(&tts, "hello".to_owned()).await {
            Err(VoiceError::Unavailable("speaker")) => {}
            other => panic!("expected `speaker` to be missing, got {other:?}"),
        }
    }

    fn args(words: &[String]) -> String {
        words.join(" ")
    }

    /// The trait is object-safe and the fake satisfies the port, which is the only reason the
    /// tests above can express "a server that streams".
    #[test]
    fn the_fake_is_a_backend() {
        let tts: Box<dyn Tts> = Box::new(Fixed {
            meta: pcm(24_000, 1),
            chunks: vec![],
        });
        assert_eq!(tts.name(), "fixed");
        assert!(tts.available());
        let _: Option<Transcript> = None;
    }
}
