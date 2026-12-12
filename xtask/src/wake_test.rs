//! Does the wake word hear the wake word — and nothing else?
//!
//! The hard part of a keyword spotter is not the true positives, it is the false ones: a word
//! that fires on "往前走吧" is a word that turns a conversation into a robot. So this makes a
//! batch of sentences with the speech server that already runs here, resamples them the way a
//! microphone would deliver them, and asks `agentd wake` about each one.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use serde_json::json;

use crate::process;

#[derive(clap::Args)]
pub struct WakeTest {
    /// The spotter's four files (default: the `[wake]` section of the settings).
    #[arg(short, long)]
    model: Option<PathBuf>,
    /// One `x iǎo y ā @小鸭` per line.
    #[arg(short, long)]
    keywords: Option<PathBuf>,
    /// Speech server (default: the `[tts]` section of the settings).
    #[arg(short, long)]
    base: Option<String>,
    /// Where the recordings are kept (default: a temporary directory).
    #[arg(short, long)]
    out: Option<PathBuf>,
    /// The voice activity model for that turn (default: `[vad]` model).
    #[arg(short, long)]
    vad: Option<PathBuf>,
    /// Also run one whole turn against this duck's socket (see `docs/wake.md`).
    #[arg(short, long)]
    socket: Option<PathBuf>,
    /// The depth socket for that turn.
    #[arg(short, long)]
    tof: Option<PathBuf>,
}

/// What a duck hears in a kitchen: the word alone, the word inside a sentence, and four things
/// that are not the word but start with the same syllables or the same rhythm.
const SENTENCES: &[(&str, &str, bool)] = &[
    ("alone", "小鸭。", true),
    ("sentence", "小鸭，往前走两步。", true),
    ("greeting", "你好小鸭。", true),
    ("twice", "小鸭小鸭。", true),
    ("other", "你好，小青蛙。", false),
    ("weather", "今天天气不错。", false),
    ("forward", "往前走吧。", false),
    ("name", "小丫，你来一下。", true),
];

pub fn run(root: &Path, options: WakeTest) -> Result<()> {
    let settings = Settings::load();
    let model = options
        .model
        .or_else(|| settings.string("wake.model").map(PathBuf::from));
    let keywords = options
        .keywords
        .or_else(|| settings.string("wake.keywords").map(PathBuf::from));
    let (Some(model), Some(keywords)) = (model, keywords) else {
        give_up(
            "wake-test: no model or keywords; pass --model and --keywords",
            2,
        );
    };
    // A keywords path written relative to the repository root is accepted too.
    let keywords = match keywords.is_file() || !root.join(&keywords).is_file() {
        true => keywords,
        false => root.join(&keywords),
    };

    let base = options
        .base
        .or_else(|| settings.string("tts.base"))
        .unwrap_or_default();
    let voice = settings
        .string("tts.voice")
        .unwrap_or_else(|| "vivian".to_owned());
    let spoken = settings.string("tts.model").unwrap_or_default();
    let out = options
        .out
        .unwrap_or_else(|| std::env::temp_dir().join("agentd-wake-test"));
    std::fs::create_dir_all(&out)?;

    let agentd = agentd_binary(root).unwrap_or_else(|| {
        give_up(
            "wake-test: no agentd; cargo build -p agentd --features wake",
            2,
        )
    });
    let library = sherpa_library(&agentd);
    if !Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
    {
        give_up(
            "wake-test: ffmpeg is how a 24 kHz wav becomes a 16 kHz one",
            2,
        );
    }

    println!("wake-test: {}", model.display());
    println!("  words: {}", words(&keywords));
    println!("  voice: {voice}, recordings in {}", out.display());

    let duck = Duck {
        agentd: &agentd,
        library: &library,
        model: &model,
        keywords: &keywords,
        vad: options.vad.as_deref(),
        out: &out,
        base: &base,
        spoken: &spoken,
        voice: &voice,
    };
    let mut wrong = 0;
    for (label, text, wanted) in SENTENCES {
        if duck.judge(label, text, *wanted).is_err() {
            wrong += 1;
        }
    }
    if wrong > 0 {
        give_up(
            &format!("wake-test: {wrong} of {} wrong", SENTENCES.len()),
            1,
        );
    }
    println!(
        "wake-test: {} of {} right",
        SENTENCES.len(),
        SENTENCES.len()
    );

    // The word by itself is half the question. The other half is what happens next: a sentence
    // through the microphone, into the transcriber, into the model, out through the tools. That is
    // one `listen` turn replayed from the recording — the simulator is what makes it safe, because
    // "往前走两步" really does walk.
    let Some(socket) = options.socket else {
        return Ok(());
    };
    println!("\nwake-test: one turn against {}", socket.display());
    let turn = duck.listen(&socket, options.tof.as_deref(), &pad(&out, "sentence")?)?;
    if turn.contains("→ ") {
        println!("wake-test: the turn used a tool");
    } else {
        give_up(
            "wake-test: the turn heard the word and replied, but touched nothing",
            1,
        );
    }

    // The other half of the word by itself: it is a call, so it is answered — and the answer is
    // not a transcription of the name's own tail.
    println!("\nwake-test: the word on its own");
    let call = duck.listen(&socket, options.tof.as_deref(), &pad(&out, "alone")?)?;
    if call.contains("no question in what was heard") {
        give_up("wake-test: the word alone was not treated as a call", 1);
    }
    println!("wake-test: the word alone was a call");
    Ok(())
}

/// The parts of a run that do not change from sentence to sentence.
struct Duck<'a> {
    agentd: &'a Path,
    library: &'a Option<PathBuf>,
    model: &'a Path,
    keywords: &'a Path,
    vad: Option<&'a Path>,
    out: &'a Path,
    base: &'a str,
    spoken: &'a str,
    voice: &'a str,
}

impl Duck<'_> {
    fn judge(&self, label: &str, text: &str, wanted: bool) -> Result<()> {
        let wav = self.speak(label, text)?;
        let mut command = Command::new(self.agentd);
        command
            .arg("wake")
            .arg(&wav)
            .arg("--model")
            .arg(self.model)
            .arg("--keywords")
            .arg(self.keywords);
        process::library_path(&mut command, self.library);
        let output = command.output()?;
        if !output.status.success() {
            println!(
                "  ERROR {label:<10} “{text}” → {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
            return Err(anyhow::anyhow!("the spotter refused"));
        }
        let heard = serde_json::from_slice::<serde_json::Value>(&output.stdout)
            .ok()
            .and_then(|value| {
                value
                    .get("heard")
                    .and_then(|h| h.as_str())
                    .map(str::to_owned)
            });
        let shown = heard.clone().unwrap_or_else(|| "nothing".to_owned());
        if heard.is_some() == wanted {
            println!("  ok    {label:<10} “{text}” → {shown}");
            return Ok(());
        }
        println!(
            "  WRONG {label:<10} “{text}” → {shown} (wanted {})",
            if wanted { "the word" } else { "nothing" }
        );
        Err(anyhow::anyhow!("wrong"))
    }

    /// The recording, fetched from the speech server once and resampled the way a microphone
    /// would deliver it.
    fn speak(&self, label: &str, text: &str) -> Result<PathBuf> {
        let wav = self.out.join(format!("{label}.wav"));
        if std::fs::metadata(&wav).is_ok_and(|metadata| metadata.len() > 0) {
            return Ok(wav);
        }
        let request = self.out.join(format!("{label}.json"));
        std::fs::write(
            &request,
            json!({
                "model": self.spoken,
                "voice": self.voice,
                "input": text,
                "response_format": "wav",
            })
            .to_string(),
        )?;
        let raw = self.out.join(format!("{label}.24"));
        let status = Command::new("curl")
            .args(["-fsS", "-X", "POST"])
            .arg(format!("{}/audio/speech", self.base))
            .args(["-H", "content-type: application/json", "-d"])
            .arg(format!("@{}", request.display()))
            .arg("-o")
            .arg(&raw)
            .status()
            .context("curl is not on the path")?;
        let _ = std::fs::remove_file(&request);
        anyhow::ensure!(status.success(), "the speech server refused “{text}”");
        resample(&raw, &wav)?;
        let _ = std::fs::remove_file(&raw);
        Ok(wav)
    }

    fn listen(&self, socket: &Path, tof: Option<&Path>, recording: &Path) -> Result<String> {
        let mut command = Command::new(self.agentd);
        command.arg("--socket").arg(socket);
        if let Some(tof) = tof {
            command.arg("--tof").arg(tof);
        }
        command
            .arg("listen")
            .arg("--model")
            .arg(self.model)
            .arg("--keywords")
            .arg(self.keywords)
            .arg("--recording")
            .arg(recording);
        if let Some(vad) = self.vad {
            command.arg("--vad").arg(vad);
        }
        process::library_path(&mut command, self.library);
        let output = command.output()?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        for line in text.lines() {
            println!("  | {line}");
        }
        Ok(text)
    }
}

/// A turn needs a tail of silence, or the last syllable is cut mid-stream.
fn pad(out: &Path, label: &str) -> Result<PathBuf> {
    let from = out.join(format!("{label}.wav"));
    let to = out.join(format!("{label}-long.wav"));
    let status = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-i"])
        .arg(&from)
        .args(["-af", "apad=pad_dur=1.0"])
        .arg(&to)
        .status()?;
    anyhow::ensure!(status.success(), "padding {} failed", from.display());
    Ok(to)
}

fn resample(from: &Path, to: &Path) -> Result<()> {
    let status = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-i"])
        .arg(from)
        .args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
        .arg(to)
        .status()?;
    anyhow::ensure!(status.success(), "resampling {} failed", from.display());
    Ok(())
}

fn agentd_binary(root: &Path) -> Option<PathBuf> {
    ["target/release/agentd", "target/debug/agentd"]
        .into_iter()
        .map(|path| root.join(path))
        .find(|path| path.is_file())
}

/// sherpa-onnx is a C library and `agentd` links it: on the duck it sits in `~/agentd/lib`, on a
/// laptop wherever it was unpacked. Neither `dyld` nor `ld.so` guesses.
fn sherpa_library(agentd: &Path) -> Option<PathBuf> {
    if let Ok(set) = std::env::var("SHERPA_ONNX_LIB_DIR") {
        let path = PathBuf::from(set);
        if path.is_dir() {
            return Some(path);
        }
    }
    let beside = agentd.parent()?.to_path_buf();
    [beside.join("../lib"), beside].into_iter().find(|path| {
        path.join("libsherpa-onnx-c-api.dylib").is_file()
            || path.join("libsherpa-onnx-c-api.so").is_file()
    })
}

/// The settings are the source of truth for the model, the words and the server: a test that
/// passes with paths nobody runs is a test of nothing.
struct Settings(toml::Value);

impl Settings {
    fn load() -> Self {
        let base = std::env::var("XDG_CONFIG_HOME").map_or_else(
            |_| PathBuf::from(std::env::var("HOME").unwrap_or_default()),
            PathBuf::from,
        );
        let text = std::fs::read_to_string(base.join("agentd/agentd.toml")).unwrap_or_default();
        Self(toml::from_str(&text).unwrap_or_else(|_| toml::Value::Table(Default::default())))
    }

    fn string(&self, path: &str) -> Option<String> {
        let (table, key) = path.split_once('.')?;
        self.0.get(table)?.get(key)?.as_str().map(str::to_owned)
    }
}

fn words(keywords: &Path) -> String {
    std::fs::read_to_string(keywords)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 2 is "you asked for something this cannot do", 1 is "the tool said no".
fn give_up(message: &str, code: i32) -> ! {
    eprintln!("{message}");
    std::process::exit(code);
}
