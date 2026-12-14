use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentd_core::{Duck, DuckOptions};
use duck_ipc_proto::{API_VERSION, Call, HealthResult, MoveParams, PoliciesResult, Request, Response};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use tokio_util::codec::{FramedRead, LinesCodec};

const DEADMAN: Duration = Duration::from_millis(500);
const TICK: Duration = Duration::from_millis(20);

#[derive(Debug, Clone)]
pub struct FakeOptions {
    pub homed: bool,
    pub enabled: bool,
    pub sitting: bool,
    pub change_error: Option<String>,
    pub fallen: bool,
    pub pack_volts: f64,
    pub autonomous: bool,
    pub recorded: Vec<MoveParams>,
    pub recording: bool,
    pub gait_floor: Option<f64>,
    pub skills: Vec<String>,
    pub built_in: Vec<String>,
    pub speed: f64,
    pub x: f64,
    pub y: f64,
    pub yaw: f64,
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
            x: 0.0,
            y: 0.0,
            yaw: 0.0,
            skills: vec![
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

#[derive(Debug, Clone)]
pub struct Control {
    sim: Arc<Mutex<Sim>>,
    mute: Arc<std::sync::atomic::AtomicBool>,
}

impl Control {
    pub fn silence(&self, quiet: bool) {
        self.mute.store(quiet, std::sync::atomic::Ordering::Release);
    }

    pub fn start_recording(&self) {
        let mut sim = self.sim.lock().unwrap();
        sim.recorded.clear();
        sim.recording = true;
    }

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

    pub fn pad_takeover(&self, holding: bool) {
        self.sim.lock().unwrap().pad = holding;
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.sim.lock().unwrap().enabled = enabled;
    }

    pub fn enabled(&self) -> bool {
        self.sim.lock().unwrap().enabled
    }

    pub fn dos(&self) -> Vec<(String, Option<[f64; 3]>)> {
        self.sim.lock().unwrap().dos.clone()
    }

    pub fn heads(&self) -> Vec<duck_ipc_proto::HeadParams> {
        self.sim.lock().unwrap().heads.clone()
    }

    pub fn set_autonomous(&self, active: bool) {
        self.sim.lock().unwrap().autonomous = active;
    }

    pub fn drive_from(&self, client: Option<&str>) {
        self.sim.lock().unwrap().foreign = client.map(str::to_owned);
    }

    pub fn pose(&self) -> ([f64; 3], f64) {
        let sim = self.sim.lock().unwrap();
        (sim.pos, sim.yaw)
    }

    pub fn applied(&self) -> MoveParams {
        self.sim.lock().unwrap().applied
    }

    /// The `(slot, path)` pairs the policy writer was asked for, in order.
    pub fn loads(&self) -> Vec<(String, Option<String>)> {
        self.sim.lock().unwrap().loads.clone()
    }

    /// Every `robot.setSkill` that arrived, so a test can assert the parameters and not only the
    /// sentence the tool said back.
    pub fn writes(&self) -> Vec<duck_ipc_proto::SkillParams> {
        self.sim.lock().unwrap().writes.clone()
    }

    pub fn removals(&self) -> Vec<String> {
        self.sim.lock().unwrap().removals.clone()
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
    dos: Vec<(String, Option<[f64; 3]>)>,
    heads: Vec<duck_ipc_proto::HeadParams>,
    change_error: Option<String>,
    volts: f64,
    pad: bool,
    autonomous: bool,
    foreign: Option<String>,
    recorded: Vec<MoveParams>,
    recording: bool,
    gait_floor: Option<f64>,
    speed: f64,
    source: Option<String>,
    client: Option<String>,
    skills: Vec<String>,
    built_in: Vec<String>,
    /// What the policy and skill writers were asked for, so a test can assert what crossed the
    /// wire rather than only what the tool said back.
    loads: Vec<(String, Option<String>)>,
    writes: Vec<duck_ipc_proto::SkillParams>,
    removals: Vec<String>,
}

impl Sim {
    fn new(options: &FakeOptions) -> Self {
        Self {
            t: 0.0,
            pos: [options.x, options.y, 0.12],
            yaw: options.yaw,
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
            loads: Vec::new(),
            writes: Vec::new(),
            removals: Vec::new(),
        }
    }

    fn step(&mut self, dt: f64) {
        self.t += dt;
        let moving = self.cmd.vx.abs() > 0.0 || self.cmd.vy.abs() > 0.0 || self.cmd.vyaw.abs() > 0.0;
        if self.recording && moving && self.recorded.len() < 4096 {
            self.recorded.push(self.cmd);
        }

        if self.pad {
            self.cmd_at = Some(Instant::now());
            self.source = Some("padd".to_owned());
            self.cmd = MoveParams::default();
        }
        if let Some(name) = self.foreign.clone() {
            self.cmd_at = Some(Instant::now());
            self.source = Some(name);
            self.cmd = MoveParams { vx: 0.0, vy: 0.0, vyaw: 0.0 };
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

        if let Some(floor) = self.gait_floor {
            let below = |v: f64| v != 0.0 && v.abs() < floor;
            if below(self.applied.vx) || below(self.applied.vy) || below(self.applied.vyaw) {
                self.applied = MoveParams { vx: 0.0, vy: 0.0, vyaw: 0.0 };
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

mod mapd;

pub use mapd::{MapControl, MapOptions, spawn_mapd};

fn frame_json(frame: &impl serde::Serialize) -> String {
    serde_json::to_string(frame).expect("a frame the fake built must serialise")
}

enum Out {
    Line(String),
}

pub async fn spawn(options: FakeOptions) -> (Duck, Control) {
    spawn_with(options, DuckOptions::default()).await
}

pub async fn spawn_with(options: FakeOptions, duck: DuckOptions) -> (Duck, Control) {
    let sim = Arc::new(Mutex::new(Sim::new(&options)));
    let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = Control { sim: Arc::clone(&sim), mute: Arc::clone(&mute) };

    let (client_side, robot_side) = tokio::io::duplex(1 << 16);
    tokio::spawn(serve(robot_side, Arc::clone(&sim), Arc::clone(&mute)));

    let duck = Duck::connect(
        client_side,
        DuckOptions { client: "agentd-test".to_owned(), poll_interval: Duration::from_millis(40), ..duck },
    )
    .await
    .expect("fake handshake");

    (duck, control)
}

pub async fn serve_connection<S>(stream: S, options: FakeOptions)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let sim = Arc::new(Mutex::new(Sim::new(&options)));
    let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
    serve(stream, sim, mute).await;
}

#[cfg(unix)]
pub async fn serve_unix(path: impl AsRef<std::path::Path>, options: FakeOptions) -> std::io::Result<Control> {
    let path = path.as_ref().to_path_buf();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&path);

    let listener = tokio::net::UnixListener::bind(&path)?;
    let sim = Arc::new(Mutex::new(Sim::new(&options)));
    let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = Control { sim: Arc::clone(&sim), mute: Arc::clone(&mute) };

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
                    let dt = TICK.as_secs_f64() * sim.speed;
                    sim.step(dt);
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

                let mut announce = None;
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
                            announce = Some(sim.state());
                            Ok(serde_json::to_value(duck_ipc_proto::SubscribeResult {
                                accepted: true,
                                walk: Some("walk.onnx".to_owned()),
                                skills: sim.skills.clone(),
                                ..Default::default()
                            }).unwrap())
                        }
                        Call::RobotPolicies => Ok(serde_json::to_value(sim.policies()).unwrap()),
                        Call::RobotSkills => Ok(serde_json::to_value(sim.skill_table()).unwrap()),
                        Call::RobotLoadPolicy(params) => {
                            sim.loads.push((params.slot.unwrap_or_default(), params.path));
                            Ok(serde_json::to_value(duck_ipc_proto::IntentResult::accepted()).unwrap())
                        }
                        Call::RobotSetSkill(params) => {
                            if !sim.skills.contains(&params.name) {
                                sim.skills.push(params.name.clone());
                            }
                            sim.writes.push(params);
                            Ok(serde_json::to_value(duck_ipc_proto::IntentResult::accepted()).unwrap())
                        }
                        Call::RobotRemoveSkill(params) => {
                            let answer = if sim.built_in.contains(&params.name) {
                                duck_ipc_proto::IntentResult {
                                    accepted: false,
                                    reason: Some(format!("`{}` is built in", params.name)),
                                }
                            } else {
                                sim.skills.retain(|name| name != &params.name);
                                sim.removals.push(params.name.clone());
                                duck_ipc_proto::IntentResult::accepted()
                            };
                            Ok(serde_json::to_value(answer).unwrap())
                        }
                        Call::PadBindings => Ok(serde_json::to_value(sim.bindings()).unwrap()),
                        Call::RobotHealth => Ok(serde_json::to_value(sim.health()).unwrap()),
                        Call::RobotStop => {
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
                if let Some(state) = announce
                    && out_tx
                        .send(Out::Line(frame_json(
                            &json!({"jsonrpc": "2.0", "method": "robot.state", "params": state}),
                        )))
                        .is_err()
                {
                    break;
                }
            }
        }
    }

    drop(out_tx);
    let _ = pump.await;
}
