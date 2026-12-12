//! `wake` and `listen`: the ears, the words, one turn of thinking, and the mouth.

use std::process::ExitCode;

use anyhow::Context;

use crate::{connect, expand, settings};

/// Is this recording the wake word? A desk test for the model and the keywords file.
pub(crate) fn wake(
    file: &std::path::Path,
    wav: &std::path::Path,
    model: Option<std::path::PathBuf>,
    keywords: Option<std::path::PathBuf>,
    threshold: Option<f32>,
    score: Option<f32>,
    asked: bool,
) -> anyhow::Result<ExitCode> {
    let config = settings(file);
    let wake = config.wake;
    let model = model.unwrap_or_else(|| expand(&wake.model));
    let keywords = keywords.unwrap_or_else(|| expand(&wake.keywords));
    let text = std::fs::read_to_string(&keywords)
        .with_context(|| format!("read {}", keywords.display()))?;

    let mut ears = agentd_wake::Ears::open(
        &model,
        &text,
        threshold.unwrap_or(wake.threshold),
        score.unwrap_or(wake.score),
        wake.threads,
    )
    .map_err(|error| anyhow::anyhow!(error))?;

    let (samples, rate) = agentd_wake::read_wav(wav).map_err(|error| anyhow::anyhow!(error))?;
    if rate != agentd_wake::SAMPLE_RATE {
        anyhow::bail!(
            "{} is {rate} Hz, and the spotter was trained at {} Hz: \
             ffmpeg -i {0} -ar {} -ac 1 -c:a pcm_s16le",
            wav.display(),
            agentd_wake::SAMPLE_RATE,
            agentd_wake::SAMPLE_RATE,
        );
    }

    let seconds = samples.len() as f64 / f64::from(agentd_wake::SAMPLE_RATE);
    let started = std::time::Instant::now();
    let answer = ears.listen_all(&samples);
    // Where the seconds went, when you need to know whether the model or the glue is slow.
    if tracing(asked) {
        let spent = started.elapsed();
        eprintln!(
            "trace: {:.2} s wall for {seconds:.2} s of audio (rtf {:.2}); {} accepts took {} ms, {} decodes took {} ms, {} samples fed",
            spent.as_secs_f64(),
            spent.as_secs_f64() / seconds,
            ears.stats.accepts,
            ears.stats.accept_ns / 1_000_000,
            ears.stats.decodes,
            ears.stats.decode_ns / 1_000_000,
            ears.stats.fed_samples,
        );
    }
    match answer {
        Some((word, at)) => println!(
            "{}",
            serde_json::json!({"wav": wav.display().to_string(), "heard": word, "at_s": at, "seconds": seconds})
        ),
        None => println!(
            "{}",
            serde_json::json!({"wav": wav.display().to_string(), "heard": null, "seconds": seconds})
        ),
    }
    Ok(ExitCode::SUCCESS)
}

/// How loud a 100 ms chunk has to be to count as somebody talking, in the i16 domain.
///
/// A quiet room on the duck's microphone reads a few hundred; a voice a metre away reads
/// thousands. This is not a voice activity detector — it is how a sentence is known to have
/// ended, and being wrong in the quiet direction only means recording a little more room tone.
/// A fresh `arecord` per turn. While the model is thinking nothing reads the pipe, so a device
/// held open across that gap hands the next turn a backlog of the room's older noise.
fn open_mic(
    replay: &mut Option<std::path::PathBuf>,
    device: &str,
    panel: Option<&str>,
    rate: u32,
) -> anyhow::Result<Microphone> {
    match replay.take() {
        Some(path) => Microphone::from_wav(&path, rate),
        None => match panel {
            Some(url) => Microphone::from_panel(url),
            None => Microphone::open(device, rate),
        },
    }
}

/// Blocks until the wake word is said.
async fn wait_for_word(
    ears: &mut agentd_wake::Ears,
    mic: &mut Microphone,
    trace: bool,
) -> anyhow::Result<String> {
    let mut mark = std::time::Instant::now();
    let mut chunks = 0u64;

    loop {
        let chunk = mic.chunk().await?;
        if chunk.is_empty() {
            anyhow::bail!("the recording ended before the wake word");
        }
        chunks += 1;
        if trace && chunks.is_multiple_of(50) {
            let spent = mark.elapsed().as_secs_f64();
            eprintln!(
                "trace: {chunks} chunks in {spent:.1} s ({:.1}/s); {} accepts {} ms, {} decodes \
                 {} ms, {} samples",
                f64::from(u32::try_from(chunks).unwrap_or(u32::MAX)) / spent.max(0.001),
                ears.stats.accepts,
                ears.stats.accept_ns / 1_000_000,
                ears.stats.decodes,
                ears.stats.decode_ns / 1_000_000,
                ears.stats.fed_samples,
            );
            mark = std::time::Instant::now();
        }
        let samples = chunk
            .iter()
            .map(|&sample| f32::from(sample) / 32768.0)
            .collect::<Vec<_>>();
        if let Some(word) = ears.listen(&samples) {
            return Ok(word);
        }
    }
}

/// The words in a sentence, or `None` when there were none worth sending to a model.
async fn hear_one(voice: &agentd_core::voice::Voice, samples: &[i16], rate: u32) -> Option<String> {
    use agentd_core::voice::{AudioFormat, Clip};

    let seconds = samples.len() as f64 / f64::from(rate);
    if seconds < 0.3 {
        return None;
    }
    let clip = Clip {
        format: AudioFormat::Pcm16,
        sample_rate_hz: rate,
        channels: 1,
        bytes: wav(samples, rate),
    };
    match voice.asr.transcribe(clip).await {
        Ok(transcript) => {
            let said = transcript.text.trim().to_owned();
            (!said.is_empty()).then_some(said)
        }
        Err(error) => {
            println!("  (unclear: {error})");
            None
        }
    }
}

/// One turn of thinking, then the same mouth saying it.
/// One whole exchange: what was heard, in; the answer, out of the mouth.
/// What the panel is told about a turn, when the microphone came from it.
///
/// A page has no way to know that a word was heard unless the ear says so: it sent raw samples
/// and it is not in the call. These are the four moments that make the turn legible — the word,
/// the sentence, the answer, and the sound of it.
struct Reporter {
    url: Option<String>,
    client: reqwest::Client,
}

impl Reporter {
    fn new(panel: Option<&str>) -> Self {
        Self {
            url: panel.map(|url| format!("{}/api/heard", url.trim_end_matches('/'))),
            client: reqwest::Client::new(),
        }
    }

    async fn tell(&self, event: serde_json::Value) {
        let Some(url) = &self.url else {
            return;
        };
        if let Err(error) = self.client.post(url).json(&event).send().await {
            eprintln!("  (the panel did not take {}: {error})", event["kind"]);
        }
    }
}

/// A sentence can end on a joining word — "我们去前台然后" — and a person who stops there has not
/// finished asking. The words at the end of a sentence are the cheapest turn detector there is: no
/// second model, no semantics, just the list of words that cannot end a thought.
const JOINING: [&str; 24] = [
    "然后", "就是", "那个", "这个", "因为", "所以", "但是", "不过", "而且", "还有", "比如", "以及",
    "接着", "并且", "如果", "虽然", "再", "和", "跟", "把", "让", "给", "对", "and",
];

/// How long the ear keeps listening past a segment that stopped on a joining word.
const JOIN_WINDOW_MS: u64 = 1_500;

fn unfinished(said: &str) -> bool {
    let trimmed = said.trim_end_matches(['。', '，', '、', '！', '!', '.', ' ', '\n']);
    JOINING.iter().any(|word| trimmed.ends_with(word))
}

/// The microphone a turn can still ask for the rest of the sentence, when it stopped mid-thought.
struct Continuation<'a> {
    mic: &'a mut Microphone,
    detector: &'a mut agentd_wake::vad::Detector,
    rate: u32,
    trace: bool,
}

async fn turn(
    brain: &mut agentd_mcp::think::Brain,
    voice: &agentd_core::voice::Voice,
    samples: &[i16],
    word: &str,
    ears: &Reporter,
    more: &mut Continuation<'_>,
) -> Option<String> {
    let mut answer = None;
    let mut samples = samples.to_vec();
    let rate = more.rate;
    let ms = samples.len() as u64 * 1000 / u64::from(rate);
    if more.trace {
        eprintln!("trace: sentence {ms} ms of audio");
    }
    ears.tell(serde_json::json!({ "kind": "segment", "ms": ms }))
        .await;
    let mut heard = hear_one(voice, &samples, rate).await;
    if let Some(said) = heard.clone()
        && unfinished(&said)
    {
        if more.trace {
            eprintln!("trace: «{said}» ends on a joining word, listening for the rest");
        }
        if let Ok(Some(rest)) = more
            .mic
            .capture_follow(more.detector, JOIN_WINDOW_MS, more.trace)
            .await
        {
            samples.extend_from_slice(&rest);
            if let Some(whole) = hear_one(voice, &samples, rate).await {
                heard = Some(whole);
            }
        }
    }
    match heard {
        Some(said) => {
            // The name is the address, and recognition only hears what follows it: the segment
            // opens after the pause, so "小鸭，走两步" arrives as "走两步". Put the name back,
            // because a turn that answers a sentence without the person who said it reads like
            // the duck talking to itself.
            let said = if said.starts_with(word) {
                said
            } else {
                format!("{word}，{said}")
            };
            println!("  «{said}»");
            ears.tell(serde_json::json!({ "kind": "heard", "text": said }))
                .await;
            answer = speak_answer(brain, &said, ears).await;
        }
        None => {
            println!("  (no question in what was heard)");
            ears.tell(
                serde_json::json!({ "kind": "failure", "text": "there was sound, but no question in it" }),
            )
            .await;
        }
    }
    answer
}

/// The duck's answer to its own name: one fixed sentence, no model in the way.
async fn answer_to_the_name(voice: &agentd_core::voice::Voice, words: &str) {
    let words = words.trim();
    if words.is_empty() {
        return;
    }
    println!("  (answering \"{words}\")");
    let Some(speaker) = voice.speaker.clone() else {
        println!("  (no mouth: [tts] play is empty)");
        return;
    };
    match speaker.say(voice.tts.as_ref(), words.to_owned()).await {
        Ok(spoken) => println!(
            "  (said it: {} bytes, {} ms)",
            spoken.bytes,
            spoken.took.as_millis()
        ),
        Err(error) => println!("  (no sound: {error})"),
    }
}

/// One turn through the model. Returns the sentence to say, if the model said anything.
async fn speak_answer(
    brain: &mut agentd_mcp::think::Brain,
    said: &str,
    ears: &Reporter,
) -> Option<String> {
    let mut answer = None;
    brain
        .ask_with(said, |event| {
            println!("  {}", agentd_mcp::think::render(&event));
            if let agentd_mcp::think::Event::Reply(text) = event {
                answer = Some(text);
            }
        })
        .await;

    if let Some(answer) = &answer {
        ears.tell(serde_json::json!({ "kind": "reply", "text": answer }))
            .await;
    }
    answer
}

/// Say it, and stop the moment the ear hears the duck's name again.
///
/// There is no echo canceller here: the ear hears the speaker too, so a reply that contains the
/// name interrupts itself. That is the price of talking over each other without a reference
/// signal, and it is why `[wake] barge_in` can be turned off.
async fn said(result: Result<agentd_core::speaker::Spoken, agentd_core::voice::VoiceError>) {
    match result {
        Ok(_) => {}
        Err(error) => println!("  (could not say it: {error})"),
    }
}

async fn say_it(
    voice: &agentd_core::voice::Voice,
    answer: &str,
    ears: &Reporter,
) -> Result<agentd_core::speaker::Spoken, agentd_core::voice::VoiceError> {
    let Some(speaker) = voice.speaker.clone() else {
        return Err(agentd_core::voice::VoiceError::Unavailable(
            "no speaker: [tts] play is empty",
        ));
    };
    let spoken = speaker.say(voice.tts.as_ref(), answer.to_owned()).await?;
    println!(
        "  (finished speaking, {} bytes, {} ms)",
        spoken.bytes,
        spoken.took.as_millis()
    );
    ears.tell(serde_json::json!({
        "kind": "spoke",
        "bytes": spoken.bytes,
        "ms": spoken.took.as_millis() as u64,
    }))
    .await;
    Ok(spoken)
}

/// `--trace` turns on the counters that say where the seconds went: the only way to tell "the model
/// decodes too often" from "the reader spins".
fn tracing(asked: bool) -> bool {
    asked
}

/// Where the samples come from: a device, or a file that stands in for one.
///
/// The file is not a testing afterthought. Everything after the wake word — the silence that
/// ends an utterance, the transcriber, the model, the speaker — can only be checked by feeding
/// it a sentence, and a person sitting in front of a microphone is not a test.
enum Source {
    Device {
        child: tokio::process::Child,
        out: tokio::process::ChildStdout,
    },
    Recording {
        samples: Vec<i16>,
        at: usize,
    },
    /// A browser's microphone, relayed by the panel at `/api/mic`: the same 16 kHz mono signed
    /// 16-bit samples, only over HTTP instead of ALSA.
    Panel {
        chunks: tokio::sync::mpsc::Receiver<Vec<i16>>,
    },
}

/// 16 kHz mono capture, one chunk at a time.
struct Microphone {
    source: Source,
    /// The last `PREROLL_MS` of audio, so the detector can hear a sentence start.
    ///
    /// A detector that is handed a stream mid-word waits for the next onset, which cuts the
    /// beginning of the question. Feeding it the half second before the hit gives it the onset
    /// the speaker actually made.
    recent: std::collections::VecDeque<i16>,
}

/// How much audio in front of the wake word the detector gets.
const PREROLL_MS: usize = 1_500;

impl Microphone {
    /// Listen through the page at `url` rather than an ALSA device.
    fn from_panel(url: &str) -> anyhow::Result<Self> {
        use base64::Engine;
        use tokio::sync::mpsc;

        let (tx, chunks) = mpsc::channel(8);
        let address = format!("{}/api/mic", url.trim_end_matches('/'));
        tokio::spawn(async move {
            let relay = async {
                let response = reqwest::Client::new().get(&address).send().await?;
                let response = response.error_for_status()?;
                let mut body = response;
                let mut lines = String::new();
                let mut carry: Vec<i16> = Vec::new();
                while let Some(piece) = body.chunk().await? {
                    lines.push_str(&String::from_utf8_lossy(&piece));
                    while let Some(end) = lines.find('\n') {
                        let line: String = lines.drain(..=end).collect();
                        let Some(payload) = line.trim_end().strip_prefix("data: ") else {
                            continue;
                        };
                        let Ok(event) = serde_json::from_str::<serde_json::Value>(payload) else {
                            continue;
                        };
                        let Some(pcm) = event.get("pcm").and_then(|p| p.as_str()) else {
                            continue;
                        };
                        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(pcm)
                        else {
                            continue;
                        };
                        carry.extend(
                            bytes
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .map(|pair| i16::from_le_bytes(*pair)),
                        );
                        while carry.len() >= agentd_wake::CHUNK {
                            let rest = carry.split_off(agentd_wake::CHUNK);
                            if tx.send(std::mem::replace(&mut carry, rest)).await.is_err() {
                                return Ok::<(), anyhow::Error>(());
                            }
                        }
                    }
                }
                Ok(())
            };
            if let Err(error) = relay.await {
                eprintln!("panel: {address}: {error}");
            }
            drop(tx);
        });

        Ok(Self {
            source: Source::Panel { chunks },
            recent: std::collections::VecDeque::new(),
        })
    }

    fn open(device: &str, rate: u32) -> anyhow::Result<Self> {
        use tokio::process::Command;

        let device = if device.trim().is_empty() {
            "default"
        } else {
            device.trim()
        };
        let mut child = Command::new("arecord")
            .args([
                "-q",
                "-D",
                device,
                "-t",
                "raw",
                "-f",
                "S16_LE",
                "-r",
                &rate.to_string(),
                "-c",
                "1",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("start arecord on `{device}` (is alsa-utils installed?)"))?;

        // ALSA says "no such device" on stderr and then keeps running with silence, which is
        // indistinguishable from a quiet room unless somebody reads it.
        if let Some(err) = child.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    eprintln!("arecord: {line}");
                }
            });
        }

        let out = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("arecord gave no output to read"))?;
        Ok(Self {
            recent: std::collections::VecDeque::new(),
            source: Source::Device { child, out },
        })
    }

    /// A recording standing in for the microphone. It ends when the recording does.
    fn from_wav(path: &std::path::Path, rate: u32) -> anyhow::Result<Self> {
        let (floats, found) =
            agentd_wake::read_wav(path).map_err(|error| anyhow::anyhow!(error))?;
        if found != rate as i32 {
            anyhow::bail!(
                "{} is {found} Hz, and the ears take {rate} Hz: \
                 ffmpeg -i {0} -ar {rate} -ac 1 -c:a pcm_s16le",
                path.display()
            );
        }
        let samples = floats
            .into_iter()
            .map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect();
        Ok(Self {
            source: Source::Recording { samples, at: 0 },
            recent: std::collections::VecDeque::new(),
        })
    }

    /// Keep the tail of what has been heard, newest last.
    fn remember(&mut self, chunk: &[i16]) {
        let keep = PREROLL_MS * 16; // 16 kHz
        self.recent.extend(chunk.iter().copied());
        while self.recent.len() > keep {
            self.recent.pop_front();
        }
    }

    /// One chunk, or `None` when the budget runs out first.
    ///
    /// A device always delivers: silence is samples too. A panel stream only carries what the
    /// page posted, so a quiet room is a `GET /api/mic` that says nothing — waiting on it without
    /// a deadline is waiting forever.
    async fn chunk_within(&mut self, budget_samples: usize) -> anyhow::Result<Option<Vec<i16>>> {
        let budget =
            std::time::Duration::from_millis((budget_samples / SAMPLES_PER_MS).max(1) as u64);
        match tokio::time::timeout(budget, self.chunk()).await {
            Err(_) => Ok(None),
            Ok(chunk) => chunk.map(Some),
        }
    }

    /// What was said just before now.
    fn preroll(&self) -> Vec<i16> {
        self.recent.iter().copied().collect()
    }

    /// One chunk of samples. Blocks until the device has filled it.
    async fn chunk(&mut self) -> anyhow::Result<Vec<i16>> {
        use tokio::io::AsyncReadExt;

        match &mut self.source {
            Source::Recording { samples, at } => {
                let end = (*at + agentd_wake::CHUNK).min(samples.len());
                // An empty chunk is how a recording says "that was all of it". The caller that
                // is waiting for a wake word treats it as an error; the one recording a
                // sentence treats it as the end of the sentence, which is what it is.
                let chunk = samples[*at..end].to_vec();
                *at = end;
                self.remember(&chunk);
                Ok(chunk)
            }
            Source::Panel { chunks } => match chunks.recv().await {
                Some(chunk) => {
                    self.remember(&chunk);
                    Ok(chunk)
                }
                None => Ok(Vec::new()),
            },
            Source::Device { out, .. } => {
                let mut bytes = vec![0u8; agentd_wake::CHUNK * 2];
                out.read_exact(&mut bytes)
                    .await
                    .context("arecord stopped (it says why above)")?;
                let chunk: Vec<i16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| i16::from_le_bytes(*pair))
                    .collect();
                self.remember(&chunk);
                Ok(chunk)
            }
        }
    }

    /// Record until the voice activity detector says the sentence is over, and say which of the
    /// two things happened: a request, or the name on its own.
    ///
    /// Everything is counted in samples rather than seconds of wall clock: a replay delivers them
    /// as fast as the loop can take them, a microphone delivers them at 16 kHz, and the same
    /// numbers have to mean the same thing in both cases.
    ///
    /// The detector starts with the half second before the hit so it sees an onset: fed
    /// mid-word it waits for the next one and cuts the beginning of the request. That head start
    /// also means the first segment it closes is the name's own tail.
    async fn capture(
        &mut self,
        detector: &mut agentd_wake::vad::Detector,
        limit_ms: u64,
        trace: bool,
    ) -> anyhow::Result<Heard> {
        let limit = limit_ms as usize * SAMPLES_PER_MS;

        detector.reset();
        let preroll = self.preroll();
        let hit_at = preroll.len();
        let mut fed = hit_at;
        let mut sentence = detector.feed_from(&to_f32(&preroll));
        let mut hanging: Option<usize> = None;

        loop {
            if let Some(at) = hanging
                && fed >= at
            {
                detector.reset();
                return Ok(Heard::Only);
            }
            if let Some((start, samples)) = sentence.take() {
                match asked(start, &samples, hit_at, trace) {
                    Asked::Question => return Ok(Heard::Question(to_i16(&samples))),
                    // A breath between the name and the request looks exactly like the name and
                    // nothing else, so the sentence gets a moment to start before the duck calls
                    // this a greeting.
                    Asked::Only => hanging = Some(fed + HANG_MS * SAMPLES_PER_MS),
                }
            }
            if fed >= limit {
                detector.reset();
                return Ok(Heard::Only);
            }
            let Some(chunk) = self.chunk_within(limit - fed).await? else {
                let tail = detector.flush();
                detector.reset();
                return Ok(match tail {
                    Some(samples) if asked(0, &samples, hit_at, trace) == Asked::Question => {
                        Heard::Question(to_i16(&samples))
                    }
                    _ => Heard::Only,
                });
            };
            if chunk.is_empty() {
                // The audio ended mid-sentence: a recording that stops talking is still a
                // sentence. `start = 0` is the whole flushed tail, so `asked` measures it from
                // the beginning of what the detector still held.
                let tail = detector.flush();
                detector.reset();
                return Ok(match tail {
                    Some(samples) if asked(0, &samples, hit_at, trace) == Asked::Question => {
                        Heard::Question(to_i16(&samples))
                    }
                    _ => Heard::Only,
                });
            }
            fed += chunk.len();
            sentence = detector.feed_from(&to_f32(&chunk));
        }
    }

    /// Listen without a wake word in front: the window after a greeting.
    ///
    /// Nothing from before the greeting is in the microphone, so the first thing heard here is
    /// the person and not the duck's own voice.
    async fn capture_follow(
        &mut self,
        detector: &mut agentd_wake::vad::Detector,
        limit_ms: u64,
        trace: bool,
    ) -> anyhow::Result<Option<Vec<i16>>> {
        let limit = limit_ms as usize * SAMPLES_PER_MS;

        detector.reset();
        let mut fed = 0usize;
        loop {
            if fed >= limit {
                detector.reset();
                return Ok(None);
            }
            let Some(chunk) = self.chunk_within(limit - fed).await? else {
                let tail = detector.flush();
                detector.reset();
                return Ok(tail
                    .filter(|samples| samples.len() >= MIN_UTTERANCE)
                    .map(|s| to_i16(&s)));
            };
            if chunk.is_empty() {
                let tail = detector.flush();
                detector.reset();
                return Ok(tail
                    .filter(|samples| samples.len() >= MIN_UTTERANCE)
                    .map(|s| to_i16(&s)));
            }
            fed += chunk.len();
            let Some((start, samples)) = detector.feed_from(&to_f32(&chunk)) else {
                continue;
            };
            if trace {
                eprintln!(
                    "trace: window segment {} ms from {} ms",
                    samples.len() * 1000 / 16_000,
                    start * 1000 / 16_000
                );
            }
            if samples.len() >= MIN_UTTERANCE {
                return Ok(Some(to_i16(&samples)));
            }
        }
    }
}

/// How many 16 kHz samples make a millisecond.
const SAMPLES_PER_MS: usize = 16;

/// The shortest thing in the follow-up window that counts as a request: 250 ms, the same floor
/// the detector uses for speech.
const MIN_UTTERANCE: usize = 4_000;

/// How long the name on its own waits for a request to start before it counts as a call.
const HANG_MS: usize = 900;

/// What the microphone heard after the name.
#[derive(Debug)]
enum Heard {
    /// A request.
    Question(Vec<i16>),
    /// The name, and nothing else worth transcribing. A hit from the spotter is evidence that
    /// somebody spoke its name, so this is a call even when the detector found no speech of its
    /// own to measure.
    Only,
}

/// What a sentence after the wake word turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// The name and then the better part of a second of speech: a request.
    Question,
    /// The name on its own: a call.
    Only,
}

/// Was there more speech in this segment than the tail of the wake word?
///
/// The spotter reports a hit at the end of the syllables it matched, so anything within a few
/// hundred milliseconds of that point is still the name — its own tail, which a transcriber
/// turns into a word nobody said ("小鸭。" came back as "うん。"). A request has the better part
/// of a second of audio after the hit.
fn asked(start: i64, samples: &[f32], hit_at: usize, trace: bool) -> Asked {
    const MIN_QUESTION_MS: usize = 400;

    let started = usize::try_from(start.max(0)).unwrap_or(0);
    let after = (started + samples.len()).saturating_sub(hit_at);
    if trace {
        eprintln!(
            "trace: segment {} ms from {} ms, {} ms of it after the hit",
            samples.len() * 1000 / 16_000,
            started * 1000 / 16_000,
            after * 1000 / 16_000
        );
    }
    if after >= MIN_QUESTION_MS * SAMPLES_PER_MS {
        Asked::Question
    } else {
        Asked::Only
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        // `kill_on_drop` reaps it too, but a stopped `arecord` is what releases the device for
        // the next listening cycle; two are not allowed to fight over it.
        if let Source::Device { child, .. } = &mut self.source {
            let _ = child.start_kill();
        }
    }
}

/// The model side of the microphone: what the detector wants.
fn to_f32(samples: &[i16]) -> Vec<f32> {
    samples
        .iter()
        .map(|&sample| f32::from(sample) / 32768.0)
        .collect()
}

/// Back to what an encoder and a WAV file want.
fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect()
}

/// A WAV around raw samples, so a person can play back what the duck heard.
fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// Where the ears listen and what they are listening with, as the command line said it.
pub(crate) struct Listening {
    pub model: Option<std::path::PathBuf>,
    pub keywords: Option<std::path::PathBuf>,
    pub vad: Option<std::path::PathBuf>,
    pub device: Option<String>,
    pub once: bool,
    pub recording: Option<std::path::PathBuf>,
    /// Where the microphone is, when it is a browser's: the panel's address.
    pub panel: Option<String>,
    pub trace: bool,
}

/// Listen for the wake word, then hold one conversation turn: ears, model, mouth.
pub(crate) async fn listen(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    file: &std::path::Path,
    ears: Listening,
) -> anyhow::Result<ExitCode> {
    let Listening {
        model,
        keywords,
        vad,
        device,
        once,
        recording,
        panel,
        trace,
    } = ears;
    use std::sync::Arc;

    let config = settings(file);
    let wake = config.wake.clone();
    let device = device.unwrap_or_else(|| wake.device.clone());
    let panel = panel.or_else(|| (!wake.panel.trim().is_empty()).then(|| wake.panel.clone()));
    let model = model.unwrap_or_else(|| expand(&wake.model));
    let keywords = keywords.unwrap_or_else(|| expand(&wake.keywords));
    let text = std::fs::read_to_string(&keywords)
        .with_context(|| format!("read {}", keywords.display()))?;

    let began = std::time::Instant::now();
    let mut ears = agentd_wake::Ears::open(&model, &text, wake.threshold, wake.score, wake.threads)
        .map_err(|error| anyhow::anyhow!(error))?;
    if trace {
        eprintln!("trace: ears opened in {:?}", began.elapsed());
    }

    let vad_model = vad.unwrap_or_else(|| expand(&config.vad.model));
    let mut detector = agentd_wake::vad::Detector::open(
        &vad_model,
        config.vad.threshold,
        config.vad.min_silence_ms as f32 / 1000.0,
        config.vad.min_speech_ms as f32 / 1000.0,
        config.vad.max_speech_ms as f32 / 1000.0,
    )
    .map_err(|error| anyhow::anyhow!(error))?;
    if trace {
        eprintln!("trace: vad opened in {:?}", began.elapsed());
    }

    let voice = agentd_mcp::speech::from_config(&config);
    if trace {
        eprintln!("trace: voice built in {:?}", began.elapsed());
    }
    if !voice.asr.available() {
        anyhow::bail!("the wake word has nothing to hand the words to: set [asr] base and model");
    }
    let llm = agentd_mcp::think::Llm::from_config(&config, None, None)
        .map_err(|error| anyhow::anyhow!("{error}"))?
        .ok_or_else(|| anyhow::anyhow!("no model: set [llm] base and model"))?;

    match &panel {
        Some(url) => println!(
            "listening for {} through the panel at {url}, thinking with {}",
            ears.words().join(", "),
            llm.describe()
        ),
        None => println!(
            "listening for {} on `{device}` at {} Hz, thinking with {}",
            ears.words().join(", "),
            wake.rate,
            llm.describe()
        ),
    }

    let report = Reporter::new(panel.as_deref());
    let duck = connect(socket, tof, map).await?;
    let tools = Arc::new(agentd_mcp::tools::Tools::new(
        duck,
        voice.clone(),
        agentd_panel::camera_from(&config.camera),
        agentd_core::Tof::open(tof),
    ));
    let mut brain = agentd_mcp::think::Brain::new(llm, tools);
    report
        .tell(serde_json::json!({ "kind": "closed", "why": "a new turn started" }))
        .await;

    // A recording is one turn by definition: replaying it in a loop would wake the duck forever
    // with the same sentence.
    let once = once || recording.is_some();
    let mut replay = recording;

    loop {
        let replaying = replay.is_some();
        let mut mic = open_mic(&mut replay, &device, panel.as_deref(), wake.rate)?;
        let word = wait_for_word(&mut ears, &mut mic, trace).await?;
        println!("\n[{word}] says:");
        report
            .tell(serde_json::json!({ "kind": "word", "word": word }))
            .await;

        let heard = mic
            .capture(&mut detector, config.vad.max_speech_ms, trace)
            .await?;
        detector.reset();

        match heard {
            Heard::Question(samples) => {
                let mut more = Continuation {
                    mic: &mut mic,
                    detector: &mut detector,
                    rate: wake.rate,
                    trace,
                };
                let answer = turn(&mut brain, &voice, &samples, &word, &report, &mut more).await;
                if let Some(answer) = answer {
                    // The floor is open while the duck talks: the name comes back as an
                    // interruption, and what follows it is the request. Replay cannot be
                    // interrupted — the file is the only thing the ear will ever hear.
                    let interrupted = if wake.barge_in && !replaying {
                        tokio::select! {
                            result = say_it(&voice, &answer, &report) => {
                                said(result).await;
                                None
                            }
                            word = wait_for_word(&mut ears, &mut mic, trace) => {
                                Some(word?)
                            }
                        }
                    } else {
                        said(say_it(&voice, &answer, &report).await).await;
                        None
                    };

                    if let Some(word) = interrupted {
                        println!("  (interrupted: {word})");
                        let asked = mic
                            .capture_follow(&mut detector, wake.follow_ms, trace)
                            .await?;
                        detector.reset();
                        match asked {
                            Some(samples) => {
                                let mut more = Continuation {
                                    mic: &mut mic,
                                    detector: &mut detector,
                                    rate: wake.rate,
                                    trace,
                                };
                                let answer =
                                    turn(&mut brain, &voice, &samples, &word, &report, &mut more)
                                        .await;
                                if let Some(answer) = answer {
                                    said(say_it(&voice, &answer, &report).await).await;
                                }
                            }
                            None => println!("  (go on)"),
                        }
                    }
                }
                drop(mic);
            }
            Heard::Only => {
                // Called by name. Answer, then hold the floor open: the request that follows is
                // part of the same call, not a new one.
                answer_to_the_name(&voice, &wake.greeting).await;
                if !replaying {
                    // A fresh pipe: the greeting itself is in the one being replaced.
                    drop(mic);
                    mic = open_mic(&mut replay, &device, panel.as_deref(), wake.rate)?;
                }
                let asked = mic
                    .capture_follow(&mut detector, wake.follow_ms, trace)
                    .await?;
                detector.reset();
                match asked {
                    Some(samples) => {
                        let mut more = Continuation {
                            mic: &mut mic,
                            detector: &mut detector,
                            rate: wake.rate,
                            trace,
                        };
                        let answer =
                            turn(&mut brain, &voice, &samples, &word, &report, &mut more).await;
                        if let Some(answer) = answer {
                            said(say_it(&voice, &answer, &report).await).await;
                        }
                    }
                    None => {
                        drop(mic);
                        println!("  (it did not go on)");
                    }
                }
            }
        }

        if once {
            break;
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::{Asked, asked, unfinished};

    /// 600 ms of pre-roll, so the hit sits at sample 9 600.
    const HIT: usize = 9_600;

    #[test]
    fn the_tail_of_the_name_is_not_a_question() {
        // A segment opened at 0 and closed 84 ms after the hit: "小鸭", then a breath.
        let samples = vec![0.0f32; 10_944];
        assert_eq!(asked(0, &samples, HIT, false), Asked::Only);
    }

    #[test]
    fn a_sentence_after_the_name_is_a_question() {
        // The same segment, but it kept going for 980 ms past the hit.
        let samples = vec![0.0f32; 25_280];
        assert_eq!(asked(0, &samples, HIT, false), Asked::Question);
    }

    #[test]
    fn a_segment_that_starts_late_counts_only_its_own_audio() {
        // Opened 400 ms after the hit, 500 ms long: 500 ms of speech after the name.
        let samples = vec![0.0f32; 8_000];
        assert_eq!(asked(16_000, &samples, HIT, false), Asked::Question);
        // The same length, but it began before the hit and most of it is the name.
        assert_eq!(asked(6_400, &samples, HIT, false), Asked::Only);
    }

    #[test]
    fn a_sentence_that_stops_on_a_joining_word_is_not_finished() {
        assert!(unfinished("我们去前台然后。"));
        assert!(unfinished("再往前走两步，然后"));
        assert!(unfinished("open the door and"));
    }

    #[test]
    fn a_sentence_that_stops_on_its_own_is_finished() {
        assert!(!unfinished("往前走两步。"));
        assert!(!unfinished("小鸭，你现在怎么样？"));
        assert!(!unfinished("然后呢"));
    }
}
