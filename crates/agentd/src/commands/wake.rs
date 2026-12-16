use std::process::ExitCode;

use anyhow::Context;

use crate::{connect, expand, settings};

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
    let text = std::fs::read_to_string(&keywords).with_context(|| format!("read {}", keywords.display()))?;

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
        None => {
            println!("{}", serde_json::json!({"wav": wav.display().to_string(), "heard": null, "seconds": seconds}))
        }
    }
    Ok(ExitCode::SUCCESS)
}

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

async fn wait_for_word(ears: &mut agentd_wake::Ears, mic: &mut Microphone, trace: bool) -> anyhow::Result<String> {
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
        let samples = chunk.iter().map(|&sample| f32::from(sample) / 32768.0).collect::<Vec<_>>();
        if let Some(word) = ears.listen(&samples) {
            return Ok(word);
        }
    }
}

async fn hear_one(voice: &agentd_core::voice::Voice, samples: &[i16], rate: u32) -> Option<String> {
    use agentd_core::voice::{AudioFormat, Clip};

    let seconds = samples.len() as f64 / f64::from(rate);
    if seconds < 0.3 {
        return None;
    }
    let clip = Clip { format: AudioFormat::Pcm16, sample_rate_hz: rate, channels: 1, bytes: wav(samples, rate) };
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

const JOINING: [&str; 24] = [
    "然后", "就是", "那个", "这个", "因为", "所以", "但是", "不过", "而且", "还有", "比如", "以及", "接着", "并且",
    "如果", "虽然", "再", "和", "跟", "把", "让", "给", "对", "and",
];

const JOIN_WINDOW_MS: u64 = 1_500;

fn unfinished(said: &str) -> bool {
    let trimmed = said.trim_end_matches(['。', '，', '、', '！', '!', '.', ' ', '\n']);
    JOINING.iter().any(|word| trimmed.ends_with(word))
}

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
    ears.tell(serde_json::json!({ "kind": "segment", "ms": ms })).await;
    let mut heard = hear_one(voice, &samples, rate).await;
    if let Some(said) = heard.clone()
        && unfinished(&said)
    {
        if more.trace {
            eprintln!("trace: «{said}» ends on a joining word, listening for the rest");
        }
        if let Ok(Some(rest)) = more.mic.capture_follow(more.detector, JOIN_WINDOW_MS, more.trace).await {
            samples.extend_from_slice(&rest);
            if let Some(whole) = hear_one(voice, &samples, rate).await {
                heard = Some(whole);
            }
        }
    }
    match heard {
        Some(said) => {
            let said = if said.starts_with(word) { said } else { format!("{word}，{said}") };
            println!("  «{said}»");
            ears.tell(serde_json::json!({ "kind": "heard", "text": said })).await;
            answer = speak_answer(brain, &said, ears).await;
        }
        None => {
            println!("  (no question in what was heard)");
            ears.tell(serde_json::json!({ "kind": "failure", "text": "there was sound, but no question in it" })).await;
        }
    }
    answer
}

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
        Ok(spoken) => println!("  (said it: {} bytes, {} ms)", spoken.bytes, spoken.took.as_millis()),
        Err(error) => println!("  (no sound: {error})"),
    }
}

async fn speak_answer(brain: &mut agentd_mcp::think::Brain, said: &str, ears: &Reporter) -> Option<String> {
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
        ears.tell(serde_json::json!({ "kind": "reply", "text": answer })).await;
    }
    answer
}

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
        return Err(agentd_core::voice::VoiceError::Unavailable("no speaker: [tts] play is empty"));
    };
    let spoken = speaker.say(voice.tts.as_ref(), answer.to_owned()).await?;
    println!("  (finished speaking, {} bytes, {} ms)", spoken.bytes, spoken.took.as_millis());
    ears.tell(serde_json::json!({
        "kind": "spoke",
        "bytes": spoken.bytes,
        "ms": spoken.took.as_millis() as u64,
    }))
    .await;
    Ok(spoken)
}

fn tracing(asked: bool) -> bool {
    asked
}

enum Source {
    Device { child: tokio::process::Child, out: tokio::process::ChildStdout },
    Recording { samples: Vec<i16>, at: usize },
    Panel { chunks: tokio::sync::mpsc::Receiver<Vec<i16>> },
}

struct Microphone {
    source: Source,
    recent: std::collections::VecDeque<i16>,
}

const PREROLL_MS: usize = 1_500;

impl Microphone {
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
                        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(pcm) else {
                            continue;
                        };
                        carry.extend(bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)));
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

        Ok(Self { source: Source::Panel { chunks }, recent: std::collections::VecDeque::new() })
    }

    fn open(device: &str, rate: u32) -> anyhow::Result<Self> {
        use tokio::process::Command;

        let device = if device.trim().is_empty() { "default" } else { device.trim() };
        let mut child = Command::new("arecord")
            .args(["-q", "-D", device, "-t", "raw", "-f", "S16_LE", "-r", &rate.to_string(), "-c", "1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("start arecord on `{device}` (is alsa-utils installed?)"))?;

        if let Some(err) = child.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    eprintln!("arecord: {line}");
                }
            });
        }

        let out = child.stdout.take().ok_or_else(|| anyhow::anyhow!("arecord gave no output to read"))?;
        Ok(Self { recent: std::collections::VecDeque::new(), source: Source::Device { child, out } })
    }

    fn from_wav(path: &std::path::Path, rate: u32) -> anyhow::Result<Self> {
        let (floats, found) = agentd_wake::read_wav(path).map_err(|error| anyhow::anyhow!(error))?;
        if found != rate as i32 {
            anyhow::bail!(
                "{} is {found} Hz, and the ears take {rate} Hz: \
                 ffmpeg -i {0} -ar {rate} -ac 1 -c:a pcm_s16le",
                path.display()
            );
        }
        let samples = floats.into_iter().map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
        Ok(Self { source: Source::Recording { samples, at: 0 }, recent: std::collections::VecDeque::new() })
    }

    fn remember(&mut self, chunk: &[i16]) {
        let keep = PREROLL_MS * 16; // 16 kHz
        self.recent.extend(chunk.iter().copied());
        while self.recent.len() > keep {
            self.recent.pop_front();
        }
    }

    async fn chunk_within(&mut self, budget_samples: usize) -> anyhow::Result<Option<Vec<i16>>> {
        let budget = std::time::Duration::from_millis((budget_samples / SAMPLES_PER_MS).max(1) as u64);
        match tokio::time::timeout(budget, self.chunk()).await {
            Err(_) => Ok(None),
            Ok(chunk) => chunk.map(Some),
        }
    }

    fn preroll(&self) -> Vec<i16> {
        self.recent.iter().copied().collect()
    }

    async fn chunk(&mut self) -> anyhow::Result<Vec<i16>> {
        use tokio::io::AsyncReadExt;

        match &mut self.source {
            Source::Recording { samples, at } => {
                let end = (*at + agentd_wake::CHUNK).min(samples.len());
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
                out.read_exact(&mut bytes).await.context("arecord stopped (it says why above)")?;
                let chunk: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
                self.remember(&chunk);
                Ok(chunk)
            }
        }
    }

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
                return Ok(tail.filter(|samples| samples.len() >= MIN_UTTERANCE).map(|s| to_i16(&s)));
            };
            if chunk.is_empty() {
                let tail = detector.flush();
                detector.reset();
                return Ok(tail.filter(|samples| samples.len() >= MIN_UTTERANCE).map(|s| to_i16(&s)));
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

#[allow(clippy::too_many_arguments)]
async fn follow_up(
    mic: &mut Microphone,
    detector: &mut agentd_wake::vad::Detector,
    brain: &mut agentd_mcp::think::Brain,
    voice: &agentd_core::voice::Voice,
    report: &Reporter,
    word: &str,
    rate: u32,
    follow_ms: u64,
    trace: bool,
) -> anyhow::Result<bool> {
    let Some(samples) = mic.capture_follow(detector, follow_ms, trace).await? else {
        detector.reset();
        return Ok(false);
    };
    detector.reset();
    let mut more = Continuation { mic, detector, rate, trace };
    if let Some(answer) = turn(brain, voice, &samples, word, report, &mut more).await {
        said(say_it(voice, &answer, report).await).await;
    }
    Ok(true)
}

const SAMPLES_PER_MS: usize = 16;

const MIN_UTTERANCE: usize = 4_000;

const HANG_MS: usize = 900;

#[derive(Debug)]
enum Heard {
    Question(Vec<i16>),
    Only,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Question,
    Only,
}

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
    if after >= MIN_QUESTION_MS * SAMPLES_PER_MS { Asked::Question } else { Asked::Only }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        if let Source::Device { child, .. } = &mut self.source {
            let _ = child.start_kill();
        }
    }
}

fn to_f32(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|&sample| f32::from(sample) / 32768.0).collect()
}

fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples.iter().map(|&sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
}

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

pub(crate) struct Listening {
    pub model: Option<std::path::PathBuf>,
    pub keywords: Option<std::path::PathBuf>,
    pub vad: Option<std::path::PathBuf>,
    pub device: Option<String>,
    pub once: bool,
    pub recording: Option<std::path::PathBuf>,
    pub panel: Option<String>,
    pub trace: bool,
}

pub(crate) async fn listen(
    socket: &std::path::Path,
    tof: &std::path::Path,
    map: &std::path::Path,
    file: &std::path::Path,
    ears: Listening,
) -> anyhow::Result<ExitCode> {
    let Listening { model, keywords, vad, device, once, recording, panel, trace } = ears;
    use std::sync::Arc;

    let config = settings(file);
    let wake = config.wake.clone();
    let device = device.unwrap_or_else(|| wake.device.clone());
    let panel = panel.or_else(|| (!wake.panel.trim().is_empty()).then(|| wake.panel.clone()));
    let model = model.unwrap_or_else(|| expand(&wake.model));
    let keywords = keywords.unwrap_or_else(|| expand(&wake.keywords));
    let text = std::fs::read_to_string(&keywords).with_context(|| format!("read {}", keywords.display()))?;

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
    let soul = agentd_config::load_soul(file).map_err(|error| anyhow::anyhow!(error))?;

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
    let mut brain = agentd_mcp::think::Brain::new(llm, tools, soul.as_deref());
    report.tell(serde_json::json!({ "kind": "closed", "why": "a new turn started" })).await;

    let once = once || recording.is_some();
    let mut replay = recording;

    loop {
        let replaying = replay.is_some();
        let mut mic = open_mic(&mut replay, &device, panel.as_deref(), wake.rate)?;
        let word = wait_for_word(&mut ears, &mut mic, trace).await?;
        println!("\n[{word}] says:");
        report.tell(serde_json::json!({ "kind": "word", "word": word })).await;

        let heard = mic.capture(&mut detector, config.vad.max_speech_ms, trace).await?;
        detector.reset();

        match heard {
            Heard::Question(samples) => {
                let mut more = Continuation { mic: &mut mic, detector: &mut detector, rate: wake.rate, trace };
                let answer = turn(&mut brain, &voice, &samples, &word, &report, &mut more).await;
                if let Some(answer) = answer {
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
                        let went_on = follow_up(
                            &mut mic,
                            &mut detector,
                            &mut brain,
                            &voice,
                            &report,
                            &word,
                            wake.rate,
                            wake.follow_ms,
                            trace,
                        )
                        .await?;
                        if !went_on {
                            println!("  (go on)");
                        }
                    }
                }
                drop(mic);
            }
            Heard::Only => {
                answer_to_the_name(&voice, &wake.greeting).await;
                if !replaying {
                    drop(mic);
                    mic = open_mic(&mut replay, &device, panel.as_deref(), wake.rate)?;
                }
                let went_on = follow_up(
                    &mut mic,
                    &mut detector,
                    &mut brain,
                    &voice,
                    &report,
                    &word,
                    wake.rate,
                    wake.follow_ms,
                    trace,
                )
                .await?;
                if !went_on {
                    drop(mic);
                    println!("  (it did not go on)");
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

    const HIT: usize = 9_600;

    #[test]
    fn the_tail_of_the_name_is_not_a_question() {
        let samples = vec![0.0f32; 10_944];
        assert_eq!(asked(0, &samples, HIT, false), Asked::Only);
    }

    #[test]
    fn a_sentence_after_the_name_is_a_question() {
        let samples = vec![0.0f32; 25_280];
        assert_eq!(asked(0, &samples, HIT, false), Asked::Question);
    }

    #[test]
    fn a_segment_that_starts_late_counts_only_its_own_audio() {
        let samples = vec![0.0f32; 8_000];
        assert_eq!(asked(16_000, &samples, HIT, false), Asked::Question);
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
