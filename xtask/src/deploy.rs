//! Install `agentd` on the duck.
//!
//! It writes exactly two things — `~/agentd/bin/agentd` and `~/.config/agentd/agentd.toml` (mode
//! 0600) — and with `wake` in the features also `~/agentd/lib/*.so`, `~/agentd/models/kws/` and
//! `~/agentd/models/vad/`.
//!
//! Steps: build aarch64 → read the duck's state → test the endpoints from the duck → copy the
//! binary, the settings and (with `wake`) the libraries and models → `--version` → `observe`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

#[derive(clap::Args)]
pub struct Deploy {
    /// What goes on the duck. `wake` changes the target, because sherpa-onnx is glibc's.
    #[arg(long, default_value = "web,think,mcp")]
    features: String,
    /// Print the steps and change nothing.
    #[arg(long)]
    dry_run: bool,
    /// Test the endpoints from the duck, and stop there.
    #[arg(long)]
    check_only: bool,
    /// The duck, as `ssh` knows it.
    #[arg(long, default_value = "duck")]
    duck: String,
}

struct Run<'a> {
    root: &'a Path,
    duck: String,
    features: String,
    dry_run: bool,
    check_only: bool,
}

pub fn run(root: &Path, options: Deploy) -> Result<()> {
    let run = Run {
        root,
        duck: options.duck,
        features: options.features,
        dry_run: options.dry_run,
        check_only: options.check_only,
    };
    run.deploy()
}

impl Run<'_> {
    fn deploy(&self) -> Result<()> {
        // musl by default: one file, no runtime at all. `wake` needs the two sherpa-onnx `.so`
        // files, which are glibc's and cannot be linked into a static binary, so that feature
        // changes the target and brings the libraries along.
        let wakes = self
            .features
            .split(',')
            .any(|feature| feature.trim() == "wake");
        let target = match wakes {
            true => "aarch64-unknown-linux-gnu",
            false => "aarch64-unknown-linux-musl",
        };
        let binary = self.root.join(format!("target/{target}/release/agentd"));
        let sherpa = self.root.join(".cache/sherpa");
        let kws = self.root.join(".cache/kws");
        let vad = self.root.join(".cache/vad");
        let libs = sherpa.join("sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib/lib");

        if !self.check_only {
            say(format!("building {target}"));
            self.build(target)?;
            if !self.dry_run {
                if let Ok(metadata) = std::fs::metadata(&binary) {
                    say(format!("{} bytes", metadata.len()));
                }
                if let Ok(file) = Command::new("file").arg(&binary).output() {
                    say(String::from_utf8_lossy(&file.stdout).trim());
                }
            }
        }

        // The libraries and the spotter are downloads, not sources: fetch them once, keep them
        // under `.cache/` (which is in `.gitignore`), and hand the paths to the copy step.
        if target != "aarch64-unknown-linux-musl" && !self.dry_run {
            if !libs.join("libsherpa-onnx-c-api.so").is_file() {
                say("fetching the sherpa-onnx libraries (13.6 MB)");
                std::fs::create_dir_all(&sherpa)?;
                let tarball =
                    sherpa.join("sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib.tar.bz2");
                fetch(
                    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib.tar.bz2",
                    &tarball,
                )?;
                untar(&tarball, &sherpa)?;
            }
            if !kws.join("encoder.onnx").is_file() {
                say("fetching the spotter (32.7 MB)");
                std::fs::create_dir_all(&kws)?;
                let tarball = self
                    .root
                    .join(".cache/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2");
                fetch(
                    "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2",
                    &tarball,
                )?;
                let unpack = std::env::temp_dir().join(format!("kws-{}", std::process::id()));
                untar(&tarball, &unpack)?;
                let stem = unpack.join("sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01");
                // The release ships two epochs and two precisions; int8 + epoch-12 is the pair
                // that fits in 5 MB and still hears the word on this CPU.
                for (from, to) in [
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
                    std::fs::copy(stem.join(from), kws.join(to))
                        .with_context(|| format!("copying {from}"))?;
                }
                let _ = std::fs::remove_dir_all(&unpack);
            }
            // 629 kB: the sentence ender, without which `listen` refuses to guess what a question
            // is.
            if !vad.join("silero_vad.onnx").is_file() {
                say("fetching the voice activity model (0.6 MB)");
                std::fs::create_dir_all(&vad)?;
                fetch(
                    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
                    &vad.join("silero_vad.onnx"),
                )?;
            }
        }

        say(format!("checking {}", self.duck));
        if self.dry_run {
            println!("   would: ssh {} true", self.duck);
        } else if self.ssh("true")?.is_none() {
            bail!(
                "cannot reach {}. Is the duck on, and is the VPN up?",
                self.duck
            );
        }
        self.say_remote(REPORT)?;
        self.endpoints()?;

        if self.check_only {
            return Ok(());
        }

        // Inside `$HOME` on purpose: no sudo, no `/opt`, nothing that a package manager or the OS
        // update owns, and a single directory to delete if this was a mistake.
        say(format!("copying to {}:~/agentd", self.duck));
        self.run_remote("mkdir -p ~/agentd/bin ~/.config/agentd")?;
        if self.dry_run {
            return self.finished();
        }

        self.copy(&binary, "~/agentd/bin/agentd.tmp")?;
        self.ssh(
            "mv ~/agentd/bin/agentd.tmp ~/agentd/bin/agentd && chmod 755 ~/agentd/bin/agentd",
        )?;
        if target != "aarch64-unknown-linux-musl" {
            say("copying the ears: three libraries, four spotter files, one vad model");
            self.ssh("mkdir -p ~/agentd/lib ~/agentd/models/kws ~/agentd/models/vad")?;
            for name in [
                "libonnxruntime.so",
                "libsherpa-onnx-c-api.so",
                "libsherpa-onnx-cxx-api.so",
            ] {
                self.copy(&libs.join(name), "~/agentd/lib/")?;
            }
            for name in ["encoder.onnx", "decoder.onnx", "joiner.onnx", "tokens.txt"] {
                self.copy(&kws.join(name), "~/agentd/models/kws/")?;
            }
            self.copy(
                &self.root.join("deploy/wake-keywords.txt"),
                "~/agentd/models/kws/keywords.txt",
            )?;
            self.copy(&vad.join("silero_vad.onnx"), "~/agentd/models/vad/")?;
        }
        // The config carries an API key, so it is 0600 and never world-readable.
        let config = settings_path();
        self.copy(&config, "~/.config/agentd/agentd.toml")?;
        self.ssh("chmod 600 ~/.config/agentd/agentd.toml")?;

        let local = first_16(&String::from_utf8_lossy(
            &Command::new("shasum")
                .args(["-a", "256"])
                .arg(&binary)
                .output()?
                .stdout,
        ));
        let remote = first_16(
            &self
                .ssh("sha256sum ~/agentd/bin/agentd")?
                .unwrap_or_default(),
        );
        say(format!("sha256 {remote} (local {local})"));
        if local != remote {
            bail!("the copy does not match; not running it");
        }

        say("running it there (read-only: --version and observe, no motion)");
        self.say_remote("~/agentd/bin/agentd --version")?;
        if self
            .ssh("~/agentd/bin/agentd --log warn observe 2>&1 | head -20")?
            .is_none()
        {
            say("observe failed; that is expected if robotd is asleep or the socket moved");
        }
        self.finished()
    }

    fn build(&self, target: &str) -> Result<()> {
        let features = &self.features;
        if self.dry_run {
            println!(
                "   would: cargo build --release --target {target} -p agentd --no-default-features --features {features}"
            );
            return Ok(());
        }
        let mut command = Command::new("cargo");
        command
            .current_dir(self.root)
            .args(["build", "--release", "--target", target])
            .args([
                "-p",
                "agentd",
                "--no-default-features",
                "--features",
                features,
            ]);
        if target.ends_with("musl") {
            // A login shell puts Homebrew's `cargo` ahead of rustup's, and Homebrew's has no rlib
            // for the musl target; the linker is the other half of that story.
            command.env("RUSTFLAGS", "-C linker=rust-lld");
        } else {
            // The glibc cross compiler comes from messense/macos-cross-toolchains; rustup only
            // brings the std for this target.
            let _ = Command::new("rustup")
                .args(["target", "add", target])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if Command::new("which")
                .arg("aarch64-linux-gnu-gcc")
                .output()
                .is_ok_and(|o| !o.status.success())
            {
                bail!(
                    "need aarch64-linux-gnu-gcc: brew install messense/macos-cross-toolchains/aarch64-unknown-linux-gnu"
                );
            }
            command
                .env(
                    "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER",
                    "aarch64-linux-gnu-gcc",
                )
                .env("SHERPA_ONNX_ARCHIVE_DIR", self.root.join(".cache/sherpa"));
        }
        let status = command.status().context("cargo is not on the path")?;
        anyhow::ensure!(status.success(), "the build failed");
        Ok(())
    }

    /// Can the duck reach the model endpoints? These are the duck's own IPs, not ours: the duck
    /// sits on 192.0.2.x and the models on 192.0.2.x, which is exactly the pair that may or may not
    /// route to each other.
    fn endpoints(&self) -> Result<()> {
        say("asking the duck to reach the model endpoints");
        let endpoints = endpoints();
        if endpoints.is_empty() {
            say("no endpoints in the settings");
            return Ok(());
        }
        for url in endpoints {
            if url.contains("127.0.0.1") || url.contains("localhost") {
                println!("   {url:<45} (the duck's own loopback, not tested from here)");
                continue;
            }
            print!("   {url:<45} ");
            let script = format!(
                "curl -s -o /dev/null -m 8 -w 'http %{{http_code}} in %{{time_total}}s\\n' '{url}/models' || echo 'unreachable'"
            );
            match self.ssh(&script)? {
                Some(text) => println!("{}", text.trim_end()),
                None => println!("unreachable"),
            }
        }
        Ok(())
    }

    fn finished(&self) -> Result<()> {
        println!(
            "\n== done. Nothing was enabled, nothing was replaced.
   The settings this wrote are at ~/.config/agentd/agentd.toml; pass
   `--config` to point a process somewhere else.
   To start the panel on the duck (every interface, so open the duck's own address):
       ssh {duck} 'setsid -f ~/agentd/bin/agentd serve --web >> ~/agentd/panel.log 2>&1'
       # http://<the duck's address>:8770
   To keep it to the duck itself, add --addr 127.0.0.1:8770 and forward the port:
       ssh -L 8770:127.0.0.1:8770 {duck}
   to undo everything:
       ssh {duck} 'rm -rf ~/agentd ~/.config/agentd'",
            duck = self.duck
        );
        Ok(())
    }

    fn copy(&self, from: &Path, to: &str) -> Result<()> {
        if self.dry_run {
            println!("   would: scp {} {}:{to}", from.display(), self.duck);
            return Ok(());
        }
        let status = Command::new("scp")
            .args(["-q", "-o", "ConnectTimeout=8"])
            .arg(from)
            .arg(format!("{}:{to}", self.duck))
            .status()
            .context("scp is not on the path")?;
        anyhow::ensure!(status.success(), "copying {} failed", from.display());
        Ok(())
    }

    fn run_remote(&self, script: &str) -> Result<Option<String>> {
        match self.dry_run {
            true => {
                println!("   would: ssh {} '{script}'", self.duck);
                Ok(Some(String::new()))
            }
            false => self.ssh(script),
        }
    }

    fn say_remote(&self, script: &str) -> Result<()> {
        if self.dry_run {
            println!("   would: ssh {} '{script}'", self.duck);
            return Ok(());
        }
        if let Some(text) = self.ssh(script)? {
            print!("{text}");
        }
        Ok(())
    }

    /// The script goes in on stdin, so quoting stops being a problem the moment it starts being
    /// one. `None` is a non-zero exit: some of these are questions, not commands.
    fn ssh(&self, script: &str) -> Result<Option<String>> {
        let mut child = Command::new("ssh")
            .args(["-o", "ConnectTimeout=8"])
            .arg(&self.duck)
            .arg("sh -s")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("ssh is not on the path")?;
        child
            .stdin
            .as_mut()
            .context("no stdin for ssh")?
            .write_all(script.as_bytes())?;
        let output = child.wait_with_output()?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(output.status.success().then_some(text))
    }
}

/// What the duck is, before anything is copied onto it.
const REPORT: &str = r#"printf "   host %s  %s  %s\n" "$(hostname)" "$(uname -m)" "$(grep -oP '(?<=^VERSION_CODENAME=).*' /etc/os-release)"
printf "   uptime %s\n" "$(uptime | sed 's/.*up //;s/,.*//')"
printf "   free   %s\n" "$(free -m | awk '/^Mem:/{printf "%s MiB available", $7}')"
printf "   robotd socket: %s\n" "$(test -S /run/robotd.sock && echo present || echo MISSING)"
printf "   disk at \$HOME: %s free\n" "$(df -h "$HOME" | awk 'NR==2{print $4}')"
# `bin/agentd` and not `agentd`: this very command line contains the word, and a check that
# reports the ssh call itself as a running daemon is a check nobody reads twice.
if pgrep -f "bin/agentd" >/dev/null; then echo "   WARNING: agentd is already running here"; else echo "   no agentd running"; fi"#;

/// The settings are the source of truth for where the models are.
fn settings_path() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME").map_or_else(
        |_| PathBuf::from(std::env::var("HOME").unwrap_or_default()),
        PathBuf::from,
    );
    base.join("agentd/agentd.toml")
}

fn endpoints() -> Vec<String> {
    let text = std::fs::read_to_string(settings_path()).unwrap_or_default();
    let document: toml::Value =
        toml::from_str(&text).unwrap_or(toml::Value::Table(Default::default()));
    let mut found = Vec::new();
    collect(&document, &mut found);
    found.sort();
    found.dedup();
    found
}

fn collect(value: &toml::Value, into: &mut Vec<String>) {
    match value {
        toml::Value::Table(table) => {
            for (key, value) in table {
                match (key.as_str(), value) {
                    ("base" | "url", toml::Value::String(url)) if url.starts_with("http") => {
                        into.push(url.clone());
                    }
                    _ => collect(value, into),
                }
            }
        }
        toml::Value::Array(items) => items.iter().for_each(|item| collect(item, into)),
        _ => {}
    }
}

fn first_16(text: &str) -> String {
    text.trim().chars().take(16).collect()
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

fn say(message: impl std::fmt::Display) {
    println!("== {message}");
}
