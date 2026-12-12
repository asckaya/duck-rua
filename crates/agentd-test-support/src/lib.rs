//! A fake `robotd`: the real wire protocol, in memory, with no robot behind it.
//!
//! This is level 1 of the three-tier simulator. It exists so the client, the guards and the
//! skills can be exercised on a laptop before anything physical is touched — and so the tests
//! do not depend on a socket path, a permissions setup, or a duck somebody else is using.
//!
//! What it deliberately does *not* simulate: policy dynamics, balance, real friction. Its
//! kinematics are a unicycle, which converges under any sane controller. Passing here proves
//! the wiring, the framing, the deadman and the guard order — **not** that the duck walks
//! straight. That claim needs level 2 (`robotd --sim` + MuJoCo) and belongs there.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentd_core::{Duck, DuckOptions};
use duck_ipc_proto::{
    API_VERSION, Call, HealthResult, MoveParams, PoliciesResult, Request, Response,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use tokio_util::codec::{FramedRead, LinesCodec};

/// The daemon's own figure. If this drifts, the fake is lying about the robot it stands in
/// for, which is exactly the failure a fake is worst at.
const DEADMAN: Duration = Duration::from_millis(500);
const TICK: Duration = Duration::from_millis(20);

#[derive(Debug, Clone)]
pub struct FakeOptions {
    pub homed: bool,
    /// The `[policy] enabled` bit: false is a duck that no `robot.do` will drive.
    pub enabled: bool,
    pub sitting: bool,
    /// A policy change that failed, as `robot.policies` would report it.
    pub change_error: Option<String>,
    pub fallen: bool,
    pub pack_volts: f64,
    /// Start with `autonomous` on, as a duck that boots into its own program does.
    pub autonomous: bool,
    /// Raw requests, kept only while [`Control::start_recording`] has been called.
    ///
    /// The fake plant walks for any command, so a test that only looks at the outcome cannot
    /// tell a law with a dead-band floor from one without. This is how the law itself is
    /// asserted.
    pub recorded: Vec<MoveParams>,
    pub recording: bool,
    /// The smallest twist this fake duck's gait will actually walk, in m/s (and rad/s for yaw).
    ///
    /// Without it the plant honours any nonzero command, which makes it a better robot than the
    /// real one: here a 0.10 m/s request walks 0.10 m/s, while the real gait stands still below
    /// about 0.18. That gap is how a `goto` can report success and move 2.5 cm. Set this to model
    /// the dead band; leave it `None` for the ideal plant most tests want.
    pub gait_floor: Option<f64>,
    pub skills: Vec<String>,
    /// Names `robot.do` answers to that are not in the table, the way the daemon drives
    /// `sit_toggle` itself. `robot.policies` does not list these; `robot.skills` does.
    pub built_in: Vec<String>,
    /// How much simulated time one wall-clock tick buys. `1.0` is real time; `20.0` is a training
    /// episode that walks a metre in a twentieth of the wall clock.
    ///
    /// A plant with no physics has nothing to get wrong when time is compressed: the unicycle
    /// integrates exactly, and a job that measures simulated seconds finishes sooner without
    /// behaving differently. It is not a claim that a real duck can be sped up.
    pub speed: f64,
}

impl Default for FakeOptions {
    fn default() -> Self {
        Self {
            homed: true,
            enabled: true,
            sitting: false,
            change_error: None,
            fallen: false,
            pack_volts: 7.6,
            autonomous: false,
            recorded: Vec::new(),
            recording: false,
            gait_floor: None,
            built_in: Vec::new(),
            speed: 1.0,
            skills: vec![
                // The list a duck in the field answers to. `sit_toggle`, `stand_up` and
                // `ground_pick` are names that only look plausible; a fake that agreed with them
                // would make the test that matters — that an unknown skill is refused — pass by
                // accident.
                "roller_spin".into(),
                "roller_stand".into(),
                "roulade".into(),
                "kick_left".into(),
                "kick_right".into(),
                "standup".into(),
                "sidekick_v3".into(),
            ],
        }
    }
}

/// A handle on the fake's world, for a test that needs to change it mid-run.
#[derive(Debug, Clone)]
pub struct Control {
    sim: Arc<Mutex<Sim>>,
    /// When true the daemon keeps the socket open but stops publishing state, the way a
    /// `robotd` that has wedged on the servo bus looks from the outside.
    mute: Arc<std::sync::atomic::AtomicBool>,
}

impl Control {
    /// Stop (or resume) publishing `robot.state`.
    ///
    /// The one failure the fake could not produce before: a link that is up, answers calls, and
    /// still delivers nothing. It is how a controller discovers that "no news" has to become
    /// `no_telemetry` rather than "the duck is standing still".
    pub fn silence(&self, quiet: bool) {
        self.mute.store(quiet, std::sync::atomic::Ordering::Release);
    }

    /// Remember every non-zero twist the client asks for from now on.
    pub fn start_recording(&self) {
        let mut sim = self.sim.lock().unwrap();
        sim.recorded.clear();
        sim.recording = true;
    }

    /// Every non-zero twist recorded since [`Self::start_recording`].
    pub fn requests(&self) -> Vec<MoveParams> {
        self.sim.lock().unwrap().recorded.clone()
    }

    pub fn set_fallen(&self, fallen: bool) {
        self.sim.lock().unwrap().fallen = fallen;
    }

    pub fn set_homed(&self, homed: bool) {
        self.sim.lock().unwrap().homed = homed;
    }

    pub fn set_pack_volts(&self, volts: f64) {
        self.sim.lock().unwrap().volts = volts;
    }

    /// A person picks up the pad. Real `padd` keeps sending its own twist at 50 Hz, so the
    /// daemon sees a live source and no deadman — which is the state `agentd` must yield to.
    pub fn pad_takeover(&self, holding: bool) {
        self.sim.lock().unwrap().pad = holding;
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.sim.lock().unwrap().enabled = enabled;
    }

    pub fn enabled(&self) -> bool {
        self.sim.lock().unwrap().enabled
    }

    /// Every skill the client ran since the fake started, with its command.
    pub fn dos(&self) -> Vec<(String, Option<[f64; 3]>)> {
        self.sim.lock().unwrap().dos.clone()
    }

    pub fn heads(&self) -> Vec<duck_ipc_proto::HeadParams> {
        self.sim.lock().unwrap().heads.clone()
    }

    /// The duck is switched to its own program, the way an NFC tag or the app does it.
    pub fn set_autonomous(&self, active: bool) {
        self.sim.lock().unwrap().autonomous = active;
    }

    /// Another client (`autod`, the console, a phone) takes the wheels and keeps them warm.
    ///
    /// The fake reproduces the thing that matters: `move.source` names somebody who is not us
    /// and whose twist is still inside the deadman window, so its slot is live.
    pub fn drive_from(&self, client: Option<&str>) {
        self.sim.lock().unwrap().foreign = client.map(str::to_owned);
    }

    /// Where the duck thinks it is, in the odometry frame.
    pub fn pose(&self) -> ([f64; 3], f64) {
        let sim = self.sim.lock().unwrap();
        (sim.pos, sim.yaw)
    }

    /// What the daemon last actually applied — after its own clamps. A test asserting on
    /// `requested` instead would pass while the duck stood still.
    pub fn applied(&self) -> MoveParams {
        self.sim.lock().unwrap().applied
    }
}

fn wrap(mut angle: f64) -> f64 {
    const TAU: f64 = std::f64::consts::TAU;
    angle %= TAU;
    if angle > std::f64::consts::PI {
        angle -= TAU;
    } else if angle <= -std::f64::consts::PI {
        angle += TAU;
    }
    angle
}

#[derive(Debug)]
struct Sim {
    t: f64,
    pos: [f64; 3],
    yaw: f64,
    cmd: MoveParams,
    cmd_at: Option<Instant>,
    applied: MoveParams,
    limited_by: Vec<String>,
    fallen: bool,
    homed: bool,
    enabled: bool,
    sitting: bool,
    /// Every `robot.do`, with the command it carried, in the order they arrived.
    dos: Vec<(String, Option<[f64; 3]>)>,
    /// Every `robot.head` target, in order.
    heads: Vec<duck_ipc_proto::HeadParams>,
    change_error: Option<String>,
    volts: f64,
    pad: bool,
    /// `RobotState::autonomous`: the duck is obeying `autod` rather than a remote.
    autonomous: bool,
    /// A client that is neither us nor the pad, holding the slot the way `autod` does.
    foreign: Option<String>,
    /// Every non-zero request, while a test is watching the law rather than the outcome.
    recorded: Vec<MoveParams>,
    recording: bool,
    /// Below this twist the gait does not walk slowly, it stands still. `None` is the ideal plant.
    gait_floor: Option<f64>,
    /// Simulated seconds bought by one wall-clock tick; see [`FakeOptions::speed`].
    speed: f64,
    source: Option<String>,
    client: Option<String>,
    skills: Vec<String>,
    built_in: Vec<String>,
}

impl Sim {
    fn new(options: &FakeOptions) -> Self {
        Self {
            t: 0.0,
            pos: [0.0, 0.0, 0.12],
            yaw: 0.0,
            cmd: MoveParams::default(),
            cmd_at: None,
            applied: MoveParams::default(),
            limited_by: Vec::new(),
            fallen: options.fallen,
            homed: options.homed,
            enabled: options.enabled,
            sitting: options.sitting,
            dos: Vec::new(),
            heads: Vec::new(),
            change_error: options.change_error.clone(),
            volts: options.pack_volts,
            pad: false,
            autonomous: options.autonomous,
            foreign: None,
            recorded: Vec::new(),
            recording: false,
            gait_floor: options.gait_floor,
            speed: options.speed.max(f64::MIN_POSITIVE),
            source: None,
            client: None,
            skills: options.skills.clone(),
            built_in: options.built_in.clone(),
        }
    }

    /// One control tick: decide what the daemon would apply, then integrate it.
    ///
    /// The clamp order mirrors `robotd`'s, because the guards above depend on seeing the same
    /// refusals in the same field.
    fn step(&mut self, dt: f64) {
        self.t += dt;
        let moving =
            self.cmd.vx.abs() > 0.0 || self.cmd.vy.abs() > 0.0 || self.cmd.vyaw.abs() > 0.0;
        if self.recording && moving && self.recorded.len() < 4096 {
            self.recorded.push(self.cmd);
        }

        if self.pad {
            // `padd` refreshes its own zero twist every tick while the pad is held.
            self.cmd_at = Some(Instant::now());
            self.source = Some("padd".to_owned());
            self.cmd = MoveParams::default();
        }
        if let Some(name) = self.foreign.clone() {
            // `autod` and the console keep their slot warm at 50 Hz while they are acting, so
            // the deadman never expires underneath them.
            self.cmd_at = Some(Instant::now());
            self.source = Some(name);
            self.cmd = MoveParams {
                vx: 0.0,
                vy: 0.0,
                vyaw: 0.0,
            };
        }

        let fresh = self.cmd_at.is_some_and(|at| at.elapsed() < DEADMAN);
        self.limited_by.clear();

        self.applied = if !fresh {
            self.limited_by.push("deadman".to_owned());
            MoveParams::default()
        } else if self.fallen {
            self.limited_by.push("fallen".to_owned());
            MoveParams::default()
        } else if !self.homed {
            self.limited_by.push("not-homed".to_owned());
            MoveParams::default()
        } else {
            self.cmd
        };

        // A gait with a dead band does not walk slowly; it does not walk. Anything below the
        // floor is a duck standing still, which is the failure a naive controller cannot see.
        if let Some(floor) = self.gait_floor {
            let below = |v: f64| v != 0.0 && v.abs() < floor;
            if below(self.applied.vx) || below(self.applied.vy) || below(self.applied.vyaw) {
                self.applied = MoveParams {
                    vx: 0.0,
                    vy: 0.0,
                    vyaw: 0.0,
                };
                if !self.limited_by.iter().any(|s| s == "gait_floor") {
                    self.limited_by.push("gait_floor".to_owned());
                }
            }
        }

        let (sin, cos) = self.yaw.sin_cos();
        let (vx, vy) = (self.applied.vx, self.applied.vy);
        self.pos[0] += (cos * vx - sin * vy) * dt;
        self.pos[1] += (sin * vx + cos * vy) * dt;
        self.yaw = wrap(self.yaw + self.applied.vyaw * dt);

        // A duck on its feet drains; this is only so a long test sees the number move.
        self.volts = (self.volts - 0.000_02 * dt).max(5.0);
    }

    fn state(&self) -> Value {
        json!({
            "t": self.t,
            "move": {
                "requested": [self.cmd.vx, self.cmd.vy, self.cmd.vyaw],
                "applied": [self.applied.vx, self.applied.vy, self.applied.vyaw],
                "source": self.source,
                "limited_by": self.limited_by,
            },
            "head": [0.0, 0.0, 0.0, 0.0],
            "policy": if self.homed { "walk" } else { "held" },
            "autonomous": self.autonomous,
            "safety": {
                "fallen": self.fallen,
                "limp": false,
                "gravity": if self.fallen { [0.0, -1.0, 0.0] } else { [0.0, 0.0, -1.0] },
            },
            "loop": { "hz": 50.0, "missed": 0 },
            "joints": [0.0, 0.0, 0.0, 0.0],
            "targets": [0.0, 0.0, 0.0, 0.0],
            "odom": { "position": self.pos, "yaw": self.yaw },
            "t_ns": (self.t * 1e9) as u64,
        })
    }

    fn policies(&self) -> PoliciesResult {
        serde_json::from_value(json!({
            "mode": "walk",
            "enabled": self.enabled,
            "slots": [],
            "change_error": self.change_error,
            "skills": self.skills,
            "homed": self.homed,
            "sitting": self.sitting,
        }))
        .expect("fake policies")
    }

    fn skill_table(&self) -> duck_ipc_proto::SkillsResult {
        serde_json::from_value(json!({
            "skills": self.skills.iter().map(|name| json!({ "name": name })).collect::<Vec<_>>(),
            "built_in": self.built_in,
        }))
        .expect("fake skills")
    }

    /// Two buttons, one of them changed by hand: enough to name the shape without pretending
    /// this fake has a real pad behind it.
    fn bindings(&self) -> duck_ipc_proto::PadBindingsResult {
        serde_json::from_value(json!({
            "bindings": [
                { "button": "a", "skill": "sit_toggle", "overridden": false },
                { "button": "b", "skill": "roulade", "overridden": true },
                { "button": "x", "skill": "", "overridden": true },
            ],
        }))
        .expect("fake bindings")
    }

    fn health(&self) -> HealthResult {
        serde_json::from_value(json!({
            "healthy": true,
            "degraded": false,
            "reason": null,
            "battery": { "volts": self.volts, "percent": 80.0 },
            "pwm": 885,
        }))
        .expect("fake health")
    }
}

/// Write the answers somebody has to send. Kept apart from the loop so no lock is held across
/// an `await` — the fake serialises every frame like the real daemon does, and a mutex across
/// a write is how a fake develops its own deadlock.
mod mapd;

pub use mapd::{MapControl, MapOptions, spawn_mapd};

/// One frame on the wire: compact JSON, no newline (the writer adds it).
fn frame_json(frame: &impl serde::Serialize) -> String {
    serde_json::to_string(frame).expect("a frame the fake built must serialise")
}

enum Out {
    Line(String),
}

/// Start a fake and connect a real [`Duck`] to it over an in-memory duplex.
///
/// The client is the production one. A test that pokes the fake directly would be testing the
/// fake.
pub async fn spawn(options: FakeOptions) -> (Duck, Control) {
    spawn_with(options, DuckOptions::default()).await
}

/// Same fake, with the client side configured too.
///
/// The guard's thresholds are part of the client, not of the robot, so a test about a threshold
/// has to set it here — shortening `pad_handback` is the difference between a test and a sleep.
pub async fn spawn_with(options: FakeOptions, duck: DuckOptions) -> (Duck, Control) {
    let sim = Arc::new(Mutex::new(Sim::new(&options)));
    let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = Control {
        sim: Arc::clone(&sim),
        mute: Arc::clone(&mute),
    };

    let (client_side, robot_side) = tokio::io::duplex(1 << 16);
    tokio::spawn(serve(robot_side, Arc::clone(&sim), Arc::clone(&mute)));

    let duck = Duck::connect(
        client_side,
        DuckOptions {
            client: "agentd-test".to_owned(),
            // Fast polling: a test that waits two seconds to learn the duck is homed spends
            // its life asleep.
            poll_interval: Duration::from_millis(40),
            ..duck
        },
    )
    .await
    .expect("fake handshake");

    (duck, control)
}

/// Serve one connection until it ends.
///
/// Awaiting this is what lets a test take the socket away and put it back: a task that awaits
/// here owns the stream, so aborting the task is a daemon exiting.
pub async fn serve_connection<S>(stream: S, options: FakeOptions)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let sim = Arc::new(Mutex::new(Sim::new(&options)));
    let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
    serve(stream, sim, mute).await;
}

/// Serve the fake on a real Unix socket, for anything that is not this process.
///
/// This is how the CLI, and later the MCP client, get tested against the real wire format on a
/// laptop: `agentd --socket <path> observe` cannot tell this apart from a duck. The socket is
/// removed on drop, so a test that panics does not leave a stale file that makes the next run
/// fail with the least helpful error there is.
#[cfg(unix)]
pub async fn serve_unix(
    path: impl AsRef<std::path::Path>,
    options: FakeOptions,
) -> std::io::Result<Control> {
    let path = path.as_ref().to_path_buf();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A leftover socket from a killed run would make `bind` fail with EADDRINUSE; removing it
    // is what the test wanted anyway.
    let _ = std::fs::remove_file(&path);

    let listener = tokio::net::UnixListener::bind(&path)?;
    let sim = Arc::new(Mutex::new(Sim::new(&options)));
    let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = Control {
        sim: Arc::clone(&sim),
        mute: Arc::clone(&mute),
    };

    tokio::spawn(async move {
        while let Ok((stream, _addr)) = listener.accept().await {
            let sim = Arc::clone(&sim);
            tokio::spawn(serve(stream, sim, Arc::clone(&mute)));
        }
        let _ = std::fs::remove_file(&path);
    });

    Ok(control)
}

async fn serve<S>(stream: S, sim: Arc<Mutex<Sim>>, mute: Arc<std::sync::atomic::AtomicBool>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = FramedRead::new(read, LinesCodec::new_with_max_length(1 << 20));

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Out>();
    // One writer, so two producers cannot interleave halves of a line.
    let pump = tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        while let Some(Out::Line(mut line)) = out_rx.recv().await {
            line.push('\n');
            if write.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut streaming_hz: Option<Option<u32>> = None;
    let mut ticks_since_push = 0_u32;

    loop {
        tokio::select! {
            biased;
            _ = ticker.tick() => {
                let frame = {
                    let mut sim = sim.lock().unwrap();
                    // Simulated seconds per tick, so `speed` compresses an episode without
                    // changing what the plant does.
                    let dt = TICK.as_secs_f64() * sim.speed;
                    sim.step(dt);
                    // Muted daemons keep the socket and keep answering calls, and publish
                    // nothing: the state of the world is "unknown", not "still".
                    match streaming_hz.filter(|_| !mute.load(std::sync::atomic::Ordering::Acquire)) {
                        Some(hz) => {
                            let decimate = match hz {
                                Some(hz) if hz > 0 => (50 / hz).max(1),
                                _ => 1,
                            };
                            ticks_since_push += 1;
                            if ticks_since_push >= decimate {
                                ticks_since_push = 0;
                                Some(json!({
                                    "jsonrpc": "2.0",
                                    "method": "robot.state",
                                    "params": sim.state(),
                                }))
                            } else {
                                None
                            }
                        }
                        None => None,
                    }
                };
                if let Some(frame) = frame
                    && out_tx.send(Out::Line(frame_json(&frame))).is_err()
                {
                    break;
                }
            }

            frame = reader.next() => {
                let Some(Ok(line)) = frame else { break };
                let Ok(request) = serde_json::from_str::<Request>(&line) else {
                    continue;
                };

                let id = request.id.clone();
                let Ok(call) = request.as_call() else {
                    if let Some(id) = id {
                        let reply = Response::err(
                            Some(id),
                            duck_ipc_proto::Error::new(-32601, "method not found"),
                        );
                        if out_tx.send(Out::Line(frame_json(&reply))).is_err() { break }
                    }
                    continue;
                };

                // The state machine first, while the lock is short and no await is in sight.
                let result: Result<Value, duck_ipc_proto::Error> = {
                    let mut sim = sim.lock().unwrap();
                    match call {
                        Call::Hello(params) => {
                            if params.api_version > API_VERSION {
                                Err(duck_ipc_proto::Error::new(
                                    -32602,
                                    format!("api {} is newer than {}", params.api_version, API_VERSION),
                                ))
                            } else {
                                sim.client = params.client.clone();
                                sim.source = params.client;
                                Ok(json!({ "api_version": API_VERSION }))
                            }
                        }
                        Call::RobotSubscribe(params) => {
                            streaming_hz = Some(params.hz);
                            ticks_since_push = 0;
                            Ok(serde_json::to_value(duck_ipc_proto::SubscribeResult {
                                accepted: true,
                                walk: Some("walk.onnx".to_owned()),
                                skills: sim.skills.clone(),
                                ..Default::default()
                            }).unwrap())
                        }
                        Call::RobotPolicies => Ok(serde_json::to_value(sim.policies()).unwrap()),
                        Call::RobotSkills => Ok(serde_json::to_value(sim.skill_table()).unwrap()),
                        Call::PadBindings => Ok(serde_json::to_value(sim.bindings()).unwrap()),
                        Call::RobotHealth => Ok(serde_json::to_value(sim.health()).unwrap()),
                        Call::RobotStop => {
                            // A stop claims the slot, exactly as it does on the robot: the slot is
                            // last-writer-wins, and a client that has just stopped the duck is
                            // the last writer. This is what makes `park` in `motion` worth
                            // writing — a refusal must not be a command.
                            sim.source = sim.client.clone();
                            sim.cmd = MoveParams::default();
                            sim.cmd_at = None;
                            Ok(Value::Null)
                        }
                        Call::RobotMove(cmd) => {
                            sim.source = sim.client.clone();
                            sim.cmd = cmd;
                            sim.cmd_at = Some(Instant::now());
                            Ok(Value::Null)
                        }
                        Call::RobotHead(params) => {
                            sim.heads.push(params);
                            Ok(Value::Null)
                        }
                        Call::RobotLook(params) => Ok(serde_json::to_value(
                            duck_ipc_proto::LookResult {
                                head: duck_ipc_proto::HeadParams {
                                    head_yaw: params.y.atan2(params.x),
                                    head_pitch: -params.z.atan2(params.x.hypot(params.y)),
                                    ..Default::default()
                                },
                                clamped: false,
                            },
                        ).unwrap()),
                        Call::RobotDo(params) => {
                            let built_in = sim.built_in.contains(&params.skill);
                            if !sim.skills.contains(&params.skill) && !built_in {
                                Err(duck_ipc_proto::Error::new(
                                    -32602,
                                    format!("unknown skill {:?}", params.skill),
                                ))
                            } else if !sim.enabled && !built_in {
                                Ok(json!({
                                    "accepted": false,
                                    "reason": "the policy is not driving",
                                }))
                            } else {
                                if params.skill == "sit_toggle" {
                                    sim.sitting = !sim.sitting;
                                    sim.homed = !sim.sitting;
                                }
                                sim.dos.push((params.skill.clone(), params.command));
                                Ok(json!({ "accepted": true }))
                            }
                        }
                        Call::RobotSound(_) => Ok(Value::Null),
                        Call::RobotMode => Ok(json!({ "mode": "walk" })),
                        Call::RobotSetMode(params) => {
                            if params.mode == "walk" || params.mode == "roller" {
                                Ok(json!({ "mode": params.mode }))
                            } else {
                                Err(duck_ipc_proto::Error::new(
                                    -32602,
                                    format!("no mode {:?}: this duck walks or rolls", params.mode),
                                ))
                            }
                        }
                        Call::RobotEnable(params) => {
                            sim.enabled = params.on;
                            Ok(json!({ "accepted": true }))
                        }
                        Call::RobotInit => {
                            sim.homed = true;
                            Ok(Value::Null)
                        }
                        Call::RobotRest => {
                            // The seat `robot.rest` leaves: only `sit_toggle` ends it.
                            sim.sitting = true;
                            sim.enabled = false;
                            sim.homed = false;
                            Ok(Value::Null)
                        }
                        Call::RobotRelax => {
                            sim.enabled = false;
                            Ok(Value::Null)
                        }
                        Call::RobotRebootMotors(_) => {
                            // The servos come back up when someone asks, not mid-reboot.
                            sim.enabled = false;
                            Ok(json!({ "accepted": true }))
                        }
                        Call::RobotVolume => Ok(json!({ "volume": 55, "applies": true })),
                        Call::RobotSetVolume(params) => {
                            Ok(json!({ "volume": params.volume, "applies": true }))
                        }
                        Call::RobotChoralePieces => Ok(json!({
                            "pieces": [
                                { "piece": 1, "name": "Samba", "downloaded": false, "parts": ["lead"] },
                                { "piece": 130, "name": "Twinkle", "downloaded": true, "parts": ["lead", "bass"] },
                            ],
                        })),
                        Call::RobotLaserTrack(_) => Ok(json!({ "accepted": true })),
                        Call::RobotPose(_) | Call::RobotMouth(_) | Call::RobotFlashlight(_) => {
                            Ok(Value::Null)
                        }
                        Call::RobotAutonomous(_) | Call::RobotSoccer(_) => {
                            Ok(json!({ "accepted": true }))
                        }
                        Call::RobotTheremin(_) => Ok(json!({ "accepted": true })),
                        Call::RobotChorale(_) => Ok(json!({
                            "accepted": false,
                            "reason": "this duck has not opted in to sing with others",
                        })),
                        other => Err(duck_ipc_proto::Error::new(
                            -32601,
                            format!("the fake does not implement {other:?}"),
                        )),
                    }
                };

                if let Some(id) = id {
                    let reply = match result {
                        Ok(value) => Response::ok(Some(id), &value),
                        Err(error) => Response::err(Some(id), error),
                    };
                    if out_tx.send(Out::Line(frame_json(&reply))).is_err() {
                        break;
                    }
                }
            }
        }
    }

    drop(out_tx);
    let _ = pump.await;
}
