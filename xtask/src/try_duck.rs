//! The whole thing, once: simulated duck, both pictures, the panel, and fake models when no key is
//! configured.
//!
//! It runs three things that are normally separate — MuJoCo behind `robotd`, the panel as a
//! browser can see it, and (with `--ears`) the ears — against one wall clock, so what a person
//! clicks is what the daemon is doing at that moment.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::process;

#[derive(clap::Args)]
pub struct Try {
    /// The panel's address.
    #[arg(long, default_value = "127.0.0.1:8770")]
    addr: String,
    /// Also start the ears: the wake word, then the microphone through the page.
    #[arg(long)]
    ears: bool,
    /// Stop what `up` started instead of starting it.
    #[arg(long)]
    down: bool,
}

struct Run {
    root: PathBuf,
    state: PathBuf,
    addr: String,
    pids: PathBuf,
    config: PathBuf,
}

pub fn run(root: &Path, options: Try) -> Result<()> {
    let state = std::env::temp_dir().join("agentd-try");
    let run = Run {
        root: root.to_path_buf(),
        pids: state.join("try.pids"),
        config: state.join("agentd.toml"),
        state,
        addr: options.addr,
    };
    std::fs::create_dir_all(&run.state)?;
    if options.down {
        return run.down();
    }
    run.up(options.ears)
}

impl Run {
    fn up(&self, ears: bool) -> Result<()> {
        // Running twice is the normal case (a changed binary, a crashed body), so refuse to guess
        // and ask for an explicit down instead of leaving two bodies fighting for port 7801.
        if let Ok(text) = std::fs::read_to_string(&self.pids) {
            if let Some(pid) = text
                .lines()
                .next()
                .and_then(|l| l.trim().parse::<u32>().ok())
            {
                if process::alive(pid) {
                    bail!("already running; cargo xtask try --down first");
                }
            }
        }
        for binary in ["agentd", "fake-robotd"] {
            let path = self.binary(binary);
            anyhow::ensure!(
                path.is_file(),
                "missing {} — build it with: cargo build --features web,fake",
                path.display()
            );
        }

        // `camera=true` renders the head camera, `media=true` adds a third-person view and starts
        // mediad.
        say("starting the simulator (this takes ~20 s: MuJoCo, then robotd, then it stands up)");
        let mut sim = self.xtask()?;
        let status = sim
            .args(["sim", "--set", "camera=true", "--set", "media=true", "up"])
            .status()?;
        if !status.success() {
            bail!("the simulator did not come up; cargo xtask sim status for the reason");
        }

        self.write_config()?;

        let env = self.capture(&["sim", "env"])?;
        let socket = value_of(&env, "SOCK").context("sim env printed no SOCK")?;
        let tof = value_of(&env, "TOF").context("sim env printed no TOF")?;
        let mode = self.capture(&["sim", "get", "mode"])?.trim().to_owned();
        let view = self
            .capture(&["sim", "get", "ports.view"])?
            .trim()
            .to_owned();
        say(format!("wire: {mode} · socket: {socket}"));
        say(format!("starting the panel on http://{}", self.addr));

        // No `export`, no `env`: the panel is told which file to read and which sockets to open.
        let mut panel = Command::new(self.binary("agentd"));
        panel
            .args(["--config", &self.config.display().to_string()])
            .args(["--socket", &socket])
            .args(["--tof", &tof])
            .args(["serve", "--web", "--addr", &self.addr]);
        if !view.is_empty() {
            panel.args(["--view", &format!("127.0.0.1:{view}")]);
        }
        self.spawn(panel, "panel")?;

        if !wait_for_http(&self.addr, "/api/status", 100) {
            bail!(
                "the panel did not answer; see {}",
                self.state.join("panel.log").display()
            );
        }
        // A duck that is still standing up answers every command with `not_homed`, so the panel
        // being up is not the duck being ready. Wait for the state the tools actually gate on.
        if !wait_for_body(&self.addr, "homed=yes", 150) {
            say(
                "warning: the duck is not homed yet (it may still be standing up); commands will wait",
            );
        }
        say(format!("ready: http://{}", self.addr));

        if ears {
            self.start_ears(&socket, &tof)?;
        }

        say("say 往前走半米 / 停 / 站起来 — or drag the model settings open and use a real one");
        say(format!(
            "logs: {}  {}",
            self.state.join("panel.log").display(),
            Path::new(&std::env::var("HOME").unwrap_or_default())
                .join(".cache/agentd-sim")
                .display()
        ));
        say("stop: cargo xtask try --down");
        Ok(())
    }

    fn down(&self) -> Result<()> {
        let text = std::fs::read_to_string(&self.pids).unwrap_or_default();
        let pids: Vec<u32> = text.lines().filter_map(|l| l.trim().parse().ok()).collect();
        if pids.is_empty() {
            say("nothing was running");
        }
        for pid in pids.into_iter().filter(|pid| process::alive(*pid)) {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
        let _ = std::fs::remove_file(&self.pids);
        let _ = self.xtask()?.args(["sim", "down"]).status();
        say("stopped");
        Ok(())
    }

    /// A model, if nobody configured one, plus the two settings that belong to this run rather than
    /// to whichever file was on disk.
    fn write_config(&self) -> Result<()> {
        let user = std::env::var("XDG_CONFIG_HOME")
            .map_or_else(
                |_| PathBuf::from(std::env::var("HOME").unwrap_or_default()),
                PathBuf::from,
            )
            .join("agentd/agentd.toml");
        let configured = std::fs::read_to_string(&user)
            .map(|text| text.contains("[llm]"))
            .unwrap_or(false);

        let mut document = if configured {
            let text = std::fs::read_to_string(&user)?;
            toml::from_str(&text).unwrap_or(toml::Value::Table(Default::default()))
        } else {
            say("no model configured: using the keyword fake so the chain is still visible");
            for (script, port, log) in [
                ("fake-llm.py", "8899", "fake-llm"),
                ("fake-speech.py", "8898", "fake-speech"),
            ] {
                let mut command = Command::new("python3");
                command
                    .arg(self.root.join("scripts").join(script))
                    .args(["--port", port]);
                self.spawn(command, log)?;
            }
            toml::from_str(
                "[llm]\nbase = \"http://127.0.0.1:8899/v1\"\nmodel = \"fake\"\n\n\
                 [asr]\nbase = \"http://127.0.0.1:8898/v1\"\nmodel = \"fake\"\n\n\
                 [tts]\nbase = \"http://127.0.0.1:8898/v1\"\nmodel = \"fake\"\n",
            )?
        };

        // The mouth is the page's speaker, and `listen` reaches the microphone through the panel.
        set(
            &mut document,
            "tts",
            "play",
            &format!(
                "curl -sS --data-binary @- http://{}/api/play?rate={{rate}}&channels={{channels}}",
                self.addr
            ),
        )?;
        set(
            &mut document,
            "wake",
            "panel",
            &format!("http://{}", self.addr),
        )?;
        std::fs::write(&self.config, toml::to_string(&document)?)
            .with_context(|| format!("writing {}", self.config.display()))?;
        Ok(())
    }

    fn start_ears(&self, socket: &str, tof: &str) -> Result<()> {
        let agentd = self.binary("agentd");
        if Command::new(&agentd)
            .args(["listen", "--help"])
            .output()
            .is_err()
        {
            bail!(
                "this binary was built without `wake`: cargo build -p agentd --features web,think,mcp,wake"
            );
        }
        let cache = self.root.join(".cache");
        let kws = cache.join("kws");
        let vad = cache.join("vad");
        let sherpa = cache.join("sherpa");
        let (stem, library) = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => (
                "sherpa-onnx-v2.0.4-onnxruntime-1.17.1-osx-arm64-shared",
                "DYLD_LIBRARY_PATH",
            ),
            ("linux", "aarch64") => (
                "sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib",
                "LD_LIBRARY_PATH",
            ),
            (os, arch) => bail!("--ears has no sherpa-onnx build for {os} {arch}"),
        };
        let libdir = sherpa.join(stem).join("lib");
        if !libdir.is_dir() {
            say("fetching the sherpa-onnx libraries (14 MB)");
            std::fs::create_dir_all(&sherpa)?;
            let tarball = sherpa.join(format!("{stem}.tar.bz2"));
            let url = format!(
                "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/{stem}.tar.bz2"
            );
            fetch(&url, &tarball)?;
            untar(&tarball, &sherpa)?;
        }
        if !kws.join("encoder.onnx").is_file() {
            say("fetching the spotter (32.7 MB)");
            std::fs::create_dir_all(&kws)?;
            let tarball =
                cache.join("sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2");
            fetch(
                "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2",
                &tarball,
            )?;
            let unpack = std::env::temp_dir().join(format!("kws-{}", std::process::id()));
            untar(&tarball, &unpack)?;
            let from = unpack.join("sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01");
            for (source, target) in [
                (
                    "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                    "encoder.onnx",
                ),
                (
                    "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                    "decoder.onnx",
                ),
                (
                    "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
                    "joiner.onnx",
                ),
                ("tokens.txt", "tokens.txt"),
            ] {
                std::fs::copy(from.join(source), kws.join(target))
                    .with_context(|| format!("copying {source}"))?;
            }
            let _ = std::fs::remove_dir_all(&unpack);
        }
        if !vad.join("silero_vad.onnx").is_file() {
            say("fetching the voice activity model (0.6 MB)");
            std::fs::create_dir_all(&vad)?;
            fetch(
                "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
                &vad.join("silero_vad.onnx"),
            )?;
        }

        say("starting the ears: say the wake word");
        let mut listen = Command::new(&agentd);
        listen
            .env(library, &libdir)
            .args(["--config", &self.config.display().to_string()])
            .args(["--socket", socket])
            .args(["--tof", tof])
            .args(["listen"])
            .args(["--model", &kws.display().to_string()])
            .args([
                "--keywords",
                &self
                    .root
                    .join("deploy/wake-keywords.txt")
                    .display()
                    .to_string(),
            ])
            .args(["--vad", &vad.join("silero_vad.onnx").display().to_string()])
            .args(["--panel", &format!("http://{}", self.addr)]);
        self.spawn(listen, "listen")
    }

    fn binary(&self, name: &str) -> PathBuf {
        self.root.join("target/debug").join(name)
    }

    fn xtask(&self) -> Result<Command> {
        Ok(Command::new(std::env::current_exe()?))
    }

    fn capture(&self, args: &[&str]) -> Result<String> {
        let output = self.xtask()?.args(args).output().context("running xtask")?;
        anyhow::ensure!(
            output.status.success(),
            "cargo xtask {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    fn spawn(&self, mut command: Command, log: &str) -> Result<()> {
        let path = self.state.join(format!("{log}.log"));
        let file = std::fs::File::create(&path)?;
        let child = command
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file)
            .spawn()
            .with_context(|| format!("starting {log}"))?;
        let mut pids = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.pids)?;
        writeln!(pids, "{}", child.id())?;
        Ok(())
    }
}

fn set(document: &mut toml::Value, table: &str, key: &str, value: &str) -> Result<()> {
    let table = document
        .as_table_mut()
        .context("the settings are not a table")?
        .entry(table)
        .or_insert_with(|| toml::Value::Table(Default::default()))
        .as_table_mut()
        .context("the section is not a table")?;
    table.insert(key.to_owned(), toml::Value::String(value.to_owned()));
    Ok(())
}

fn value_of(environment: &str, name: &str) -> Option<String> {
    environment
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{name}=")).map(str::to_owned))
}

fn say(message: impl std::fmt::Display) {
    println!("== {message}");
}

/// The panel's own answer, over its own port: the readiness question is the one it asks itself.
fn http_get(addr: &str, path: &str) -> Result<String> {
    let mut stream = TcpStream::connect(addr).with_context(|| format!("connecting to {addr}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

fn wait_for_http(addr: &str, path: &str, tries: usize) -> bool {
    for _ in 0..tries {
        if http_get(addr, path).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

fn wait_for_body(addr: &str, needle: &str, tries: usize) -> bool {
    for _ in 0..tries {
        if http_get(addr, "/api/state").is_ok_and(|body| body.contains(needle)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

fn fetch(url: &str, path: &Path) -> Result<()> {
    if path.is_file() {
        return Ok(());
    }
    let status = Command::new("curl")
        .args(["-fsSL", "-o"])
        .arg(path)
        .arg(url)
        .status()
        .context("curl is not on the path")?;
    anyhow::ensure!(status.success(), "fetching {url} failed");
    Ok(())
}

fn untar(tarball: &Path, destination: &Path) -> Result<()> {
    std::fs::create_dir_all(destination)?;
    let status = Command::new("tar")
        .args(["-xjf"])
        .arg(tarball)
        .arg("-C")
        .arg(destination)
        .status()?;
    anyhow::ensure!(status.success(), "unpacking {} failed", tarball.display());
    Ok(())
}
