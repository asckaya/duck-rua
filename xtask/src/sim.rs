//! One duck, simulated: MuJoCo physics on one side, the real `robotd` on the other.
//!
//! The body is `sim/microduck_sim` — vendored upstream code, Apache-2.0, with our third-person view
//! added. The daemon is `robotd --sim`, which is the real daemon with the servo bus replaced by a
//! socket: control loop, policies, safety, fall detection, odometry and the whole IPC surface are
//! the code that runs on a real duck.
//!
//! `daemon/microduck-feetech-src/scripts/duck-sim up` is the full arrangement (configd, updaterd,
//! sounds, several ducks) and is the right tool on Linux. Two upstream bugs keep it — and this
//! command's `robotd` — from building on macOS at the pinned commit:
//!
//!   * `configd/src/wifi_ssh.rs:57` calls `libc::CLOCK_BOOTTIME`, which does not exist on Darwin;
//!   * `robotctl/src/main.rs:4730` builds a `SkillDef` without `phase_end`/`phase_period`, anywhere.
//!
//! Neither is on the path between the agent and the robot, so `setup` builds only robotd (+ mediad
//! for the camera). Both bugs are worth reporting upstream; they are not ours to paper over.
//!
//! Parameters live in `sim/config.toml`: one file, one place to see what a stack is made of.
//! `-c FILE` reads a different file; `--set key=value` changes one setting for one run. Nothing is
//! read from the environment.

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::process::{self, Daemon};

/// Where the MJCF lives when the config leaves `scenes` blank.
const SCENES_SUFFIX: &str = "src/mjlab_microduck/robot/microduck";

#[derive(clap::Args)]
pub struct Sim {
    /// The settings to read (default: sim/config.toml).
    #[arg(short = 'c', long)]
    config: Option<PathBuf>,
    /// Change one setting for this run, repeatable: --set ports.body=7900, --set media=true
    #[arg(long = "set", value_name = "KEY=VALUE")]
    sets: Vec<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// A python venv for MuJoCo, then build robotd, tofd and mediad.
    Setup,
    /// Body + robotd, headless; --set view=true for the MuJoCo window.
    Up,
    /// Stop everything this state directory holds.
    Down,
    /// What is running, next to what the settings asked for.
    Status,
    /// The exports an agent needs: eval "$(cargo xtask sim env)".
    Env,
    /// Every resolved setting.
    Config,
    /// Tail a log: robotd (default), body, fidelity, tofd, mediad, mapd.
    Log {
        #[arg(default_value = "robotd")]
        name: String,
    },
    /// The whole surface against the live stack: `sim/e2e.py`.
    E2e,
    /// Run the official `robotctl` against this stack: `cargo xtask sim ctl robot policy`,
    /// `ctl robot do sit_toggle`, `ctl monitor`.
    Ctl {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// One value, for another command that needs the same answer.
    Get { key: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Sim,
    Fidelity,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Mode::Sim => "sim",
            Mode::Fidelity => "fidelity",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    rl: String,
    daemons: String,
    scenes: String,
    state: String,
    python: String,
    mode: Mode,
    scene: String,
    view: bool,
    camera: bool,
    media: bool,
    walk: String,
    ports: Ports,
    fidelity: Fidelity,
    robot: Robot,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ports {
    body: u16,
    frame: u16,
    view: u16,
    media: u16,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fidelity {
    latency_ms: u32,
    scale: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Robot {
    policy_enabled: bool,
    audio_device: String,
    media_quality: String,
    media_source: String,
}

/// The settings, resolved: every path absolute, nothing left to work out later.
struct Stack {
    root: PathBuf,
    file: PathBuf,
    rl: PathBuf,
    daemons: PathBuf,
    scenes: PathBuf,
    state: PathBuf,
    python: PathBuf,
    /// The wire that is up, which is a fact about the machine rather than a setting.
    wire: Mode,
    scene: String,
    walk: Option<PathBuf>,
    view: bool,
    camera: bool,
    media: bool,
    ports: Ports,
    latency_ms: u32,
    scale: f64,
    robot: Robot,
}

impl Stack {
    fn load(root: &Path, file: Option<&Path>, sets: &[String]) -> Result<Stack> {
        let file = file.map_or_else(|| root.join("sim/config.toml"), Path::to_path_buf);
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("sim: no {}", file.display()))?;
        let mut document: toml::Value =
            toml::from_str(&text).with_context(|| format!("sim: {}", file.display()))?;
        for set in sets {
            let (key, raw) = set
                .split_once('=')
                .with_context(|| format!("sim: --set wants key=value, not '{set}'"))?;
            override_key(&mut document, key.trim(), raw)?;
        }
        let config: Config = document
            .try_into()
            .with_context(|| format!("sim: {}", file.display()))?;

        let sim = root.join("sim");
        // Two submodules, two roots: the daemons are one official repository, the robot model and
        // the training tree are the other.
        let daemons = resolve(root, &config.daemons);
        let rl = resolve(root, &config.rl);
        let scenes = match config.scenes.trim() {
            "" => rl.join(SCENES_SUFFIX),
            path => resolve(root, path),
        };
        let state = resolve(root, &config.state);
        let python = match config.python.trim() {
            "" => preferred_python(&sim, &rl),
            path => resolve(root, path),
        };
        let walk = match config.walk.trim() {
            "" => None,
            path => Some(resolve(root, path)),
        };

        // `mode = "fidelity"` puts a drifting wire in front of robotd; either way, what is running
        // is what `status`, `env` and `down` have to describe.
        let wire = if config.mode == Mode::Sim && process::is_socket(&state.join("fidelity.sock")) {
            Mode::Fidelity
        } else {
            config.mode
        };

        Ok(Stack {
            root: root.to_path_buf(),
            file,
            rl,
            daemons,
            scenes,
            state,
            python,
            wire,
            scene: config.scene,
            walk,
            view: config.view,
            camera: config.camera,
            media: config.media,
            ports: config.ports,
            latency_ms: config.fidelity.latency_ms,
            scale: config.fidelity.scale,
            robot: config.robot,
        })
    }

    fn sim(&self) -> PathBuf {
        self.root.join("sim")
    }

    fn robotd_socket(&self) -> PathBuf {
        self.state.join("duck.sock")
    }

    fn fidelity_socket(&self) -> PathBuf {
        self.state.join("fidelity.sock")
    }

    fn tofd_socket(&self) -> PathBuf {
        self.state.join("tofd.sock")
    }

    fn map_socket(&self) -> PathBuf {
        self.state.join("map.sock")
    }

    fn media_socket(&self) -> PathBuf {
        self.state.join("media.sock")
    }

    fn socket(&self) -> PathBuf {
        match self.wire {
            Mode::Sim => self.robotd_socket(),
            Mode::Fidelity => self.fidelity_socket(),
        }
    }

    fn policies(&self) -> PathBuf {
        self.state.join("policies")
    }

    /// `releases/<version>/` with `current` pointing at one of them, the layout a board has.
    fn current_policy(&self, name: &str) -> PathBuf {
        self.policies().join("current").join(name)
    }

    fn daemon_binary(&self, name: &str) -> PathBuf {
        self.daemons.join("target/debug").join(name)
    }

    fn log(&self, name: &str) -> PathBuf {
        self.state.join(format!("{name}.log"))
    }

    fn pidfile(&self, name: &str) -> PathBuf {
        self.state.join(format!("{name}.pid"))
    }
}

fn override_key(document: &mut toml::Value, key: &str, raw: &str) -> Result<()> {
    let parts: Vec<&str> = key.split('.').collect();
    let (name, parents) = parts.split_last().expect("a key has at least one part");
    let mut cursor = document;
    for parent in parents {
        cursor = cursor
            .get_mut(*parent)
            .with_context(|| format!("sim: no setting '{key}'"))?;
    }
    let slot = cursor
        .get_mut(*name)
        .with_context(|| format!("sim: no setting '{key}'"))?;
    *slot = coerce(slot, raw).with_context(|| format!("sim: --set {key}"))?;
    Ok(())
}

fn coerce(existing: &toml::Value, raw: &str) -> Result<toml::Value> {
    Ok(match existing {
        toml::Value::Boolean(_) => toml::Value::Boolean(match raw {
            "true" | "1" => true,
            "false" | "0" => false,
            other => bail!("'{other}' is true or false"),
        }),
        toml::Value::Integer(_) => toml::Value::Integer(
            raw.parse()
                .with_context(|| format!("'{raw}' is not a number"))?,
        ),
        toml::Value::Float(_) => toml::Value::Float(
            raw.parse()
                .with_context(|| format!("'{raw}' is not a number"))?,
        ),
        _ => toml::Value::String(raw.to_owned()),
    })
}

/// `~` in the file means the caller's home, as it does in a shell.
fn tilde(path: &str) -> String {
    let home = || std::env::var("HOME").unwrap_or_default();
    match path {
        "~" => home(),
        _ => match path.strip_prefix("~/") {
            Some(rest) => format!("{}/{}", home(), rest),
            None => path.to_owned(),
        },
    }
}

/// A relative path is read from the repository root, not from wherever the shell is.
fn resolve(root: &Path, path: &str) -> PathBuf {
    let path = PathBuf::from(tilde(path));
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}

fn preferred_python(sim: &Path, rl: &Path) -> PathBuf {
    let own = sim.join(".venv/bin/python");
    let upstream = rl.join(".venv/bin/python");
    if own.is_file() {
        own
    } else if upstream.is_file() {
        upstream
    } else {
        sim.join(".venv/bin/python")
    }
}

pub fn run(root: &Path, sim: Sim) -> Result<()> {
    let stack = Stack::load(root, sim.config.as_deref(), &sim.sets)?;
    match sim.command.unwrap_or(Command::Up) {
        Command::Setup => setup(&stack),
        Command::Up => up(&stack),
        Command::Down => {
            stack.stop();
            Ok(())
        }
        Command::Status => status(&stack),
        Command::Env => {
            println!("SOCK={}", stack.socket().display());
            println!("TOF={}", stack.tofd_socket().display());
            println!("MAP={}", stack.map_socket().display());
            Ok(())
        }
        Command::Config => {
            config(&stack);
            Ok(())
        }
        Command::E2e => e2e(&stack),
        Command::Ctl { args } => ctl(&stack, &args),
        Command::Log { name } => process::tail(&stack.log(&name), 40),
        Command::Get { key } => get(&stack, &key),
    }
}

fn say(message: impl std::fmt::Display) {
    eprintln!("== {message}");
}

fn setup(stack: &Stack) -> Result<()> {
    ensure_submodules(stack)?;
    let venv = stack.sim().join(".venv/bin/python");
    if !venv.is_file() && stack.python != venv {
        say(format!("creating {}", venv.display()));
        // `uv sync` reads sim/pyproject.toml and honours sim/uv.lock, so two machines get the same
        // mujoco. A requirements file would drift the moment nobody re-pins it.
        let status = Process::new("uv")
            .arg("sync")
            .current_dir(stack.sim())
            .status()
            .context("sim: uv is not installed — https://docs.astral.sh/uv/")?;
        anyhow::ensure!(status.success(), "sim: uv sync failed");
    }
    anyhow::ensure!(
        stack.daemons.is_dir(),
        "sim: no daemon checkout at {} (daemons = … in {})",
        stack.daemons.display(),
        stack.file.display()
    );

    say("building robotd (and mediad, for the camera, tofd for the head, mapd for the map)");
    build(&stack.daemons, &["build", "-p", "robotd"])?;
    if let Err(error) = build(&stack.daemons, &["build", "-p", "mapd"]) {
        say(format!(
            "mapd did not build — the map frame will be unavailable: {error:#}"
        ));
    }
    // The head's depth sensor is its own daemon (`tofd`, package `tof`) with its own socket.
    if build(&stack.daemons, &["build", "-p", "tof"]).is_err() {
        say("tofd did not build — the panel's depth grid will be empty");
    }
    match build(
        &stack.daemons,
        &["build", "-p", "mediad", "--features", "gstreamer"],
    ) {
        Ok(()) => say("mediad built"),
        Err(_) => {
            say("mediad did not build — the panel's head camera will be unavailable");
            say(if cfg!(target_os = "macos") {
                "  brew install gstreamer libnice-gstreamer"
            } else {
                "  apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev"
            });
        }
    }
    if let Err(error) = build(&stack.daemons, &["build", "-p", "robotctl"]) {
        say(format!(
            "robotctl did not build — `sim ctl` will be unavailable: {error:#}"
        ));
    }
    say("done. next: cargo xtask sim up");
    Ok(())
}

/// `mapd` is its own daemon on its own socket, like `tofd`: it reads the state stream and the
/// depth frames and answers `map.*`. `[map] enabled = true` in the generated params makes it map
/// from the start instead of waiting for autonomy.
fn start_mapd(stack: &Stack) -> Result<()> {
    let mapd = stack.daemon_binary("mapd");
    anyhow::ensure!(
        mapd.is_file(),
        "sim: no mapd at {} — run: cargo xtask sim setup",
        mapd.display()
    );
    say(format!("starting mapd on {}", stack.map_socket().display()));
    Daemon {
        program: &mapd,
        args: vec![
            "--config".into(),
            stack.state.join("robotd.toml").display().to_string(),
            "--socket".into(),
            stack.map_socket().display().to_string(),
            "--robot-socket".into(),
            stack.socket().display().to_string(),
            "--tof-socket".into(),
            stack.tofd_socket().display().to_string(),
            "--map".into(),
            stack.state.join("map.bin").display().to_string(),
        ],
        env: Vec::new(),
        cwd: None,
        log: stack.log("mapd"),
        pid: stack.pidfile("mapd"),
    }
    .start()?;
    Ok(())
}

/// The whole tool surface, against the stack that is already up: rest, wake, the seat, the map
/// frame, the head, a twist prefix, a place, and a reboot.
fn e2e(stack: &Stack) -> Result<()> {
    anyhow::ensure!(
        process::is_socket(&stack.socket()),
        "sim: nothing is listening at {} — `cargo xtask sim up` first",
        stack.socket().display()
    );
    // A map that remembers an earlier run's seat test starts lost, and a lost map answers
    // nothing: the e2e run begins from a fresh one so the map checks test the map, not the
    // history.
    process::stop_one(&stack.state, "mapd", &["mapd"]);
    let _ = std::fs::remove_file(stack.state.join("map.bin"));
    start_mapd(stack)?;
    anyhow::ensure!(
        process::wait_for_socket(&stack.map_socket()),
        "sim: mapd did not come back"
    );
    let status = Process::new("cargo")
        .args(["build", "-p", "agentd", "--features", "mcp"])
        .current_dir(&stack.root)
        .status()
        .context("sim: building agentd for the e2e run")?;
    anyhow::ensure!(status.success(), "sim: agentd did not build");
    let agentd = stack.root.join("target/debug/agentd");
    let status = Process::new("python3")
        .arg(stack.sim().join("e2e.py"))
        .args(["--agentd", &agentd.display().to_string()])
        .args(["--socket", &stack.socket().display().to_string()])
        .args(["--tof", &stack.tofd_socket().display().to_string()])
        .args(["--map", &stack.map_socket().display().to_string()])
        .args([
            "--camera-url",
            &format!("http://127.0.0.1:{}/frame", stack.ports.media),
        ])
        .status()
        .context("sim: running the e2e script")?;
    anyhow::ensure!(status.success(), "sim: e2e failed");
    Ok(())
}

/// The official client, pointed at this stack. It speaks the same IPC the tools do, so it is the
/// shortest way to the operations the tool surface keeps out: `policy`, `autonomous`, `monitor`.
fn ctl(stack: &Stack, args: &[String]) -> Result<()> {
    let robotctl = stack.daemon_binary("robotctl");
    anyhow::ensure!(
        robotctl.is_file(),
        "sim: no robotctl — run: cargo xtask sim setup"
    );
    let socket = stack.socket().display().to_string();
    let tof = stack.tofd_socket().display().to_string();
    let status = Process::new(&robotctl)
        .args(["--robot-socket", &socket])
        .args(["--tof-socket", &tof])
        .args(args)
        .status()
        .context("sim: running robotctl")?;
    anyhow::ensure!(status.success(), "sim: robotctl exited with {status}");
    Ok(())
}

/// The two official repositories a stack is made of, as the submodules that pin them: the daemons
/// (`robotd`, `tofd`, `mediad`, `mapd`) and the robot model beside the training tree (MJCF, meshes,
/// scenes). `git submodule update --init` is the only way in, so the pin is a commit in this
/// repository's history rather than a URL in a config file.
fn ensure_submodules(stack: &Stack) -> Result<()> {
    let paths = [
        stack.daemons.display().to_string(),
        stack.rl.display().to_string(),
    ];
    if paths
        .iter()
        .all(|path| Path::new(path).join(".git").exists())
    {
        return Ok(());
    }
    say("checking out the official submodules (vendor/microduck, vendor/microduck_rl)");
    let status = Process::new("git")
        .current_dir(&stack.root)
        .args(["submodule", "update", "--init", "--recursive"])
        .status()
        .context("sim: git is not installed")?;
    anyhow::ensure!(status.success(), "sim: git submodule update failed");
    for path in &paths {
        anyhow::ensure!(
            Path::new(path).join(".git").exists(),
            "sim: {path} is still empty after `git submodule update --init`"
        );
    }
    Ok(())
}

fn build(daemons: &Path, args: &[&str]) -> Result<()> {
    let status = Process::new("cargo")
        .args(args)
        .current_dir(daemons)
        .status()
        .with_context(|| format!("sim: cargo {} in {}", args.join(" "), daemons.display()))?;
    anyhow::ensure!(status.success(), "sim: cargo {} failed", args.join(" "));
    Ok(())
}

fn status(stack: &Stack) -> Result<()> {
    println!("mode     {}", stack.wire.label());
    println!("socket   {}", presence(&stack.socket()));
    println!("wire     {}", presence(&stack.fidelity_socket()));
    println!("tof      {}", presence(&stack.tofd_socket()));
    println!("map      {}", presence(&stack.map_socket()));
    println!(
        "body     {}",
        port_state(stack.ports.body, "listening on", "silent")
    );
    println!(
        "camera   {}",
        port_state(stack.ports.frame, "frames on", "off")
    );
    println!(
        "view     {}",
        port_state(stack.ports.view, "frames on", "off")
    );
    println!(
        "mediad   {}",
        port_state(stack.ports.media, "http on", "off")
    );
    if process::is_socket(&stack.socket()) {
        match process::rpc(&stack.socket(), "robot.health", None) {
            Ok(reply) => println!("{}", reply.chars().take(400).collect::<String>()),
            Err(error) => println!("{error:#}"),
        }
    }
    Ok(())
}

fn presence(socket: &Path) -> String {
    if process::is_socket(socket) {
        socket.display().to_string()
    } else {
        "absent".to_owned()
    }
}

fn port_state(port: u16, open: &str, closed: &str) -> String {
    if process::listening(port) {
        format!("{open} {port}")
    } else {
        closed.to_owned()
    }
}

fn config(stack: &Stack) {
    println!("file     {}", stack.file.display());
    println!("daemons  {}", stack.daemons.display());
    println!("rl       {}", stack.rl.display());
    println!("daemons  {}", stack.daemons.display());
    println!("scenes   {}", stack.scenes.display());
    println!("state    {}", stack.state.display());
    println!("python   {}", stack.python.display());
    println!("mode     {}", stack.wire.label());
    println!("scene    {}", stack.scene);
    println!(
        "walk     {}",
        stack.walk.as_ref().map_or_else(
            || "the official velstand".to_owned(),
            |p| p.display().to_string()
        )
    );
    println!("view     {}", stack.view);
    println!("camera   {}", stack.camera);
    println!("media    {}", stack.media);
    println!(
        "ports    body {} · frame {} · view {} · media {}",
        stack.ports.body, stack.ports.frame, stack.ports.view, stack.ports.media
    );
    println!(
        "fidelity latency {} ms · scale {}",
        stack.latency_ms, stack.scale
    );
    println!(
        "robot    policy {} · audio {} · media {}/{}",
        stack.robot.policy_enabled,
        stack.robot.audio_device,
        stack.robot.media_quality,
        stack.robot.media_source
    );
}

fn get(stack: &Stack, key: &str) -> Result<()> {
    match key {
        "mode" => println!("{}", stack.wire.label()),
        "scene" => println!("{}", stack.scene),
        "state" => println!("{}", stack.state.display()),
        "walk" => println!("{}", stack.walk_policy().display()),
        "ports.body" => println!("{}", stack.ports.body),
        "ports.frame" => println!("{}", stack.ports.frame),
        "ports.view" => println!("{}", stack.ports.view),
        "ports.media" => println!("{}", stack.ports.media),
        other => bail!("sim: no setting '{other}' — `config` prints them all"),
    }
    Ok(())
}

impl Stack {
    fn stop(&self) {
        let port = self.ports.body;
        let patterns = [
            format!("microduck_sim.body_server --port {port}"),
            format!("robotd --sim 127.0.0.1:{port}"),
            self.daemon_binary("mediad").display().to_string(),
            "sim/fidelity.py".to_owned(),
            format!(
                "{} --sim 127.0.0.1:{port}",
                self.daemon_binary("tofd").display()
            ),
        ];
        let sockets = [
            self.robotd_socket(),
            self.fidelity_socket(),
            self.tofd_socket(),
            self.media_socket(),
        ];
        let sockets: Vec<&Path> = sockets.iter().map(PathBuf::as_path).collect();
        process::stop_all(&self.state, &patterns, &sockets);
    }

    fn walk_policy(&self) -> PathBuf {
        self.walk
            .clone()
            .unwrap_or_else(|| self.current_policy("velstand.onnx"))
    }

    fn fetch_policies(&self) -> Result<()> {
        process::ensure_dir(&self.policies())?;
        if self.current_policy("velstand.onnx").is_file() {
            return Ok(());
        }
        // `seed-policies.sh` is the script a board runs, so this tests the layout a robot has.
        say("no policy set here — fetching the official one (needs the network once)");
        let seed = self.daemons.join("scripts/seed-policies.sh");
        let _ = Process::new("sh").arg(seed).arg(self.policies()).status();
        anyhow::ensure!(
            self.current_policy("velstand.onnx").is_file(),
            "sim: no current/velstand.onnx in {} — the fetch failed, and a duck without a gait only sits",
            self.policies().display()
        );
        Ok(())
    }

    fn robotd_toml(&self, walk: &Path) -> String {
        let current = self.policies().join("current");
        format!(
            "# Written by `cargo xtask sim up`, from sim/config.toml.\n\
             [policy]\n\
             enabled = {enabled}\n\
             # velstand walks and stands; there is no separate standing network.\n\
             walk = \"{walk}\"\n\
             stand = \"none\"\n\
             sitstand = \"{sitstand}\"\n\
             ground_pick = \"{ground_pick}\"\n\
             kick_left = \"{kick_left}\"\n\
             kick_right = \"{kick_right}\"\n\
             roulade = \"{roulade}\"\n\
             \n\
             [audio]\n\
             # No board codec here; robotd passes the device to aplay and logs the failure.\n\
             device = \"{audio}\"\n\
             \n\
             [emotions]\n\
             dir = \"{emotions}\"\n\
             \n\
             [map]\n\
             enabled = true\n\
             path = \"{map}\"\n\
             \n\
             [media]\n\
             # 640x360 at 30 matches the body's camera, which renders 640x360.\n\
             quality = \"{quality}\"\n\
             source = \"{source}\"\n",
            enabled = self.robot.policy_enabled,
            walk = walk.display(),
            sitstand = current.join("alpha_sitstand.onnx").display(),
            ground_pick = current.join("alpha_ground_pick.onnx").display(),
            kick_left = current.join("ball_kick_left.onnx").display(),
            kick_right = current.join("ball_kick_right.onnx").display(),
            roulade = current.join("roulade.onnx").display(),
            audio = self.robot.audio_device,
            emotions = self.daemons.join("robotd/emotions").display(),
            quality = self.robot.media_quality,
            source = self.robot.media_source,
            map = self.state.join("map.bin").display(),
        )
    }

    /// First twelve hex characters of the gait's hash: "which model is walking" is the first thing
    /// to check when it does not walk.
    fn hash_prefix(&self, path: &Path) -> String {
        for tool in ["shasum", "sha256sum"] {
            let mut command = Process::new(tool);
            if tool == "shasum" {
                command.args(["-a", "256"]);
            }
            let Ok(output) = command.arg(path).output() else {
                continue;
            };
            if let Some(hash) = String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .next()
            {
                return hash.chars().take(12).collect();
            }
        }
        "????????????".to_owned()
    }

    fn onnxruntime(&self) -> Result<PathBuf> {
        let venv = self
            .python
            .parent()
            .and_then(Path::parent)
            .unwrap_or(Path::new(""));
        let lib = venv.join("lib");
        let mut candidates = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&lib) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.starts_with("python3") {
                    continue;
                }
                let capi = entry.path().join("site-packages/onnxruntime/capi");
                let Ok(files) = std::fs::read_dir(&capi) else {
                    continue;
                };
                for file in files.flatten() {
                    let name = file.file_name().to_string_lossy().to_string();
                    if name.starts_with("libonnxruntime") {
                        candidates.push(file.path());
                    }
                }
            }
        }
        candidates.sort();
        candidates.into_iter().next().with_context(|| {
            format!(
                "sim: no onnxruntime beside {} — run: cargo xtask sim setup",
                self.python.display()
            )
        })
    }
}

fn up(stack: &Stack) -> Result<()> {
    anyhow::ensure!(
        stack.python.is_file(),
        "sim: no python at {} — run: cargo xtask sim setup",
        stack.python.display()
    );
    anyhow::ensure!(
        stack.daemons.is_dir(),
        "sim: no daemon checkout at {} (daemons = … in {})",
        stack.daemons.display(),
        stack.file.display()
    );
    let robotd = stack.daemon_binary("robotd");
    anyhow::ensure!(
        robotd.is_file(),
        "sim: no robotd — run: cargo xtask sim setup"
    );
    let mujoco = Process::new(&stack.python)
        .args(["-c", "import mujoco"])
        .status();
    anyhow::ensure!(
        matches!(&mujoco, Ok(status) if status.success()),
        "sim: {} has no mujoco — run: cargo xtask sim setup",
        stack.python.display()
    );

    stack.stop();
    process::ensure_dir(&stack.state)?;

    stack.fetch_policies()?;
    let walk = stack.walk_policy();
    anyhow::ensure!(
        walk.is_file(),
        "sim: walk = {} does not exist",
        walk.display()
    );
    say(format!(
        "gait {}  {}",
        stack.hash_prefix(&walk),
        walk.display()
    ));
    process::write_file(&stack.state.join("robotd.toml"), &stack.robotd_toml(&walk))?;

    start_body(stack)?;
    say("starting robotd");
    let onnx = stack.onnxruntime()?;
    Daemon {
        program: &robotd,
        args: vec![
            "--sim".into(),
            format!("127.0.0.1:{}", stack.ports.body),
            "--params".into(),
            stack.state.join("robotd.toml").display().to_string(),
            "--socket".into(),
            stack.robotd_socket().display().to_string(),
        ],
        env: vec![
            ("DUCK_RUNTIME_DIR".into(), stack.state.display().to_string()),
            ("ORT_DYLIB_PATH".into(), onnx.display().to_string()),
        ],
        cwd: None,
        log: stack.log("robotd"),
        pid: stack.pidfile("robotd"),
    }
    .start()?;
    anyhow::ensure!(
        process::wait_for_socket(&stack.robotd_socket()),
        "sim: robotd never created {} — see {}",
        stack.robotd_socket().display(),
        stack.log("robotd").display()
    );

    // The depth sensor reads the same body over its own socket: `--sim` makes `tofd` ask the
    // simulator for `{"op":"tof"}` instead of opening a SPI device, so the 8x8 it publishes is
    // ray-cast from the pose the duck is standing in.
    let tofd = stack.daemon_binary("tofd");
    if tofd.is_file() {
        say(format!(
            "starting tofd on {}",
            stack.tofd_socket().display()
        ));
        Daemon {
            program: &tofd,
            args: vec![
                "--sim".into(),
                format!("127.0.0.1:{}", stack.ports.body),
                "--socket".into(),
                stack.tofd_socket().display().to_string(),
            ],
            env: Vec::new(),
            cwd: None,
            log: stack.log("tofd"),
            pid: stack.pidfile("tofd"),
        }
        .start()?;
    } else {
        say(format!(
            "no tofd at {} — the depth grid will be empty (cargo xtask sim setup)",
            tofd.display()
        ));
    }

    start_mapd(stack)?;

    if stack.media {
        start_mediad(stack)?;
        // The last thing to arrive: `mediad` binds its routes, the body's renderer starts, and the
        // first frame follows. Waiting here is what keeps `see` right after `up` from racing a
        // pipeline that is still warming and reporting that as a broken camera.
        if wait_for_camera(stack.ports.media) {
            say("camera ready (a head frame decoded)");
        } else {
            say(format!(
                "warning: mediad is up but no frame decoded on 127.0.0.1:{} — see {}",
                stack.ports.media,
                stack.log("mediad").display()
            ));
        }
    }
    if stack.wire == Mode::Fidelity {
        // The wire is what makes the pose drift, so it is up before anything starts integrating —
        // including the stand-up below, which is the first thing that moves.
        say(format!(
            "putting a drifting wire between robotd and the client ({})",
            stack.fidelity_socket().display()
        ));
        let script = stack.sim().join("fidelity.py");
        Daemon {
            program: &stack.python,
            args: vec![
                script.display().to_string(),
                "--from".into(),
                stack.robotd_socket().display().to_string(),
                "--to".into(),
                stack.fidelity_socket().display().to_string(),
                "--latency-ms".into(),
                stack.latency_ms.to_string(),
                "--scale".into(),
                stack.scale.to_string(),
            ],
            env: Vec::new(),
            cwd: None,
            log: stack.log("fidelity"),
            pid: stack.pidfile("fidelity"),
        }
        .start()?;
        anyhow::ensure!(
            process::wait_for_socket(&stack.fidelity_socket()),
            "sim: the fidelity wire never came up — see {}",
            stack.log("fidelity").display()
        );
    }

    stand_up(stack);
    say(format!(
        "up ({}). try: cargo run -p agentd -- --socket {} observe",
        stack.wire.label(),
        stack.socket().display()
    ));
    Ok(())
}

/// The body is the only process that knows anything about physics, and it must be up before the
/// daemon's first `read`, because a failed exchange drops the socket for that tick.
fn start_body(stack: &Stack) -> Result<()> {
    let mut args: Vec<String> = vec![
        "-m".into(),
        "microduck_sim.body_server".into(),
        "--port".into(),
        stack.ports.body.to_string(),
        "--ducks".into(),
        "1".into(),
        "--keyframe".into(),
        "SIT".into(),
    ];
    let runner = body_runner(stack);
    if stack.view {
        say(format!(
            "starting the body on 127.0.0.1:{} with a window (view = true)",
            stack.ports.body
        ));
    } else {
        args.push("--headless".into());
        say(format!(
            "starting the body on 127.0.0.1:{} headless",
            stack.ports.body
        ));
    }
    args.extend(scene_args(stack)?);
    if stack.camera {
        args.extend([
            "--cameras".into(),
            "a".into(),
            "--frame-port".into(),
            stack.ports.frame.to_string(),
            "--camera-fps".into(),
            "30".into(),
        ]);
        say(format!(
            "head camera on 127.0.0.1:{} (camera = true)",
            stack.ports.frame
        ));
    }
    if stack.media {
        // One renderer for the panel's outside view; it needs nothing from `mediad`.
        args.extend(["--view-port".into(), stack.ports.view.to_string()]);
        say(format!("simulator view on 127.0.0.1:{}", stack.ports.view));
    }

    // `PYTHONPATH` rather than an install: the body is three files and a `-m`, and an editable
    // install would put a `.pth` in the venv for this command to keep track of.
    let sim = stack.sim();
    Daemon {
        program: &runner,
        args,
        env: vec![
            ("MICRODUCK_RL".into(), stack.rl.display().to_string()),
            ("PYTHONPATH".into(), sim.display().to_string()),
        ],
        cwd: Some(&sim),
        log: stack.log("body"),
        pid: stack.pidfile("body"),
    }
    .start()?;
    anyhow::ensure!(
        process::wait_for_port(stack.ports.body),
        "sim: the body never listened — see {}",
        stack.log("body").display()
    );
    Ok(())
}

/// MuJoCo's viewer has to own the main thread, which is what `mjpython` is for. Under plain
/// `python` it raises and silently falls back to headless, which looks exactly like "the window did
/// not open". On Linux the normal interpreter is enough.
fn body_runner(stack: &Stack) -> PathBuf {
    if !stack.view || !cfg!(target_os = "macos") {
        return stack.python.clone();
    }
    let beside = stack
        .python
        .parent()
        .map(|dir| dir.join("mjpython"))
        .filter(|path| path.is_file());
    match beside {
        Some(mjpython) => mjpython,
        None => {
            say(format!(
                "note: no mjpython beside {}, so the window may not open on macOS",
                stack.python.display()
            ));
            stack.python.clone()
        }
    }
}

/// An empty floor makes every walk look successful, so the default scene has a ball, a table, a
/// crate and a cone, laid over the upstream one. `scene = "empty"` keeps the bare floor.
fn scene_args(stack: &Stack) -> Result<Vec<String>> {
    if stack.scene == "empty" {
        return Ok(Vec::new());
    }
    let file = stack
        .sim()
        .join("scenes")
        .join(format!("{}.xml", stack.scene));
    anyhow::ensure!(
        file.is_file(),
        "sim: no {}/scenes/{}.xml (config says scene = '{}')",
        stack.sim().display(),
        stack.scene,
        stack.scene
    );
    if !stack.scenes.join("scene.xml").is_file() {
        say(format!(
            "note: no upstream scene at {}, so the floor stays empty",
            stack.scenes.display()
        ));
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&file)
        .with_context(|| format!("sim: reading {}", file.display()))?;
    let scene = stack.state.join(format!("scene_{}.xml", stack.scene));
    process::write_file(
        &scene,
        &text.replace("@SCENES@", &stack.scenes.display().to_string()),
    )?;
    say(format!("scene {}", stack.scene));
    Ok(vec!["--scene".into(), scene.display().to_string()])
}

fn start_mediad(stack: &Stack) -> Result<()> {
    let mediad = stack.daemon_binary("mediad");
    if !mediad.is_file() {
        say(format!(
            "no mediad at {} — skipping the camera (cargo xtask sim setup)",
            mediad.display()
        ));
        return Ok(());
    }
    // No `--rotate`: the default is the board's mount angle, and the body's simulated camera is
    // rolled to match it. The one consumer that cannot be told is a PNG in a browser, which is
    // turned in `snapshot::png`, once per request.
    say(format!(
        "starting mediad on 127.0.0.1:{} (media = true)",
        stack.ports.media
    ));
    Daemon {
        program: &mediad,
        args: vec![
            "--config".into(),
            stack.state.join("robotd.toml").display().to_string(),
            "--sim-camera".into(),
            format!("127.0.0.1:{}", stack.ports.frame),
            "--robot-socket".into(),
            stack.robotd_socket().display().to_string(),
            "--frame-socket".into(),
            stack.media_socket().display().to_string(),
            "--host".into(),
            "127.0.0.1".into(),
            "--web-port".into(),
            stack.ports.media.to_string(),
            "--no-remote".into(),
        ],
        env: Vec::new(),
        cwd: None,
        log: stack.log("mediad"),
        pid: stack.pidfile("mediad"),
    }
    .start()?;
    // First run scans ~270 plugins and can take minutes; it is not a failure, and saying so once is
    // cheaper than making the next person time it again.
    let cache = Path::new(&std::env::var("HOME").unwrap_or_default()).join(".cache/gstreamer-1.0");
    if !cache.is_dir() {
        say(
            "first run: mediad is scanning GStreamer's plugin registry, this can take a few minutes",
        );
    }
    Ok(())
}

/// Poll the snapshot route until it answers with a PNG, or give up after half a minute.
///
/// A hand-written GET rather than an HTTP client: this is one request to one known address on a
/// stack this process just started, and a dependency for that would be a dependency for a probe.
fn wait_for_camera(port: u16) -> bool {
    use std::io::{Read, Write};

    for _ in 0..60 {
        if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let request = format!(
                "GET /frame HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            );
            let mut head = [0u8; 12];
            if stream.write_all(request.as_bytes()).is_ok()
                && stream.read_exact(&mut head).is_ok()
                && &head == b"HTTP/1.1 200"
            {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

/// A freshly loaded policy holds the pose and every move is refused until the robot is told to
/// stand. `robot.enable` with `on`, not `robot.init`: init position-ramps to the home pose with
/// nothing balancing, which tips a duck that only stands while a policy drives it.
fn stand_up(stack: &Stack) {
    say("enabling the robot (it will stand itself up)");
    let _ = process::rpc(&stack.socket(), "robot.enable", Some(r#"{"on": true}"#));
    let mut height = None;
    for _ in 0..100 {
        height = process::trunk_height(stack.ports.body);
        // Trunk height, not gravity: a duck sitting on its bottom has a vertical trunk too, so
        // gravity alone calls a seated duck standing. STAND is 0.12, SIT is 0.07.
        if height.is_some_and(|z| z >= 0.1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    match height {
        Some(z) if z >= 0.1 => say(format!("standing (trunk {z:.3} m)")),
        other => {
            say(format!(
                "warning: it did not stand up (trunk {} m, standing is about 0.12) — see {}",
                other.map_or_else(|| "?".to_owned(), |z| format!("{z:.3}")),
                stack.log("body").display()
            ));
            let behind = std::fs::read_to_string(stack.log("body"))
                .map(|log| log.contains("behind real time"))
                .unwrap_or(false);
            if behind {
                say(
                    "the simulator is behind real time; the policy cannot balance at the wrong speed",
                );
            }
        }
    }
}
