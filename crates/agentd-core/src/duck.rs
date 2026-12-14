use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use duck_ipc_proto::code;
use duck_ipc_proto::vetbook::Vetbook;
use duck_ipc_proto::{
    API_VERSION, AutonomyParams, Call, ChoraleParams, ChoralePieces, ChoraleResult, DoParams, EnableParams,
    FlashlightParams, HeadParams, HealthResult, HelloParams, HelloResult, IntentResult, LaserTrackParams,
    LaserTrackResult, LoadPolicyParams, LookParams, LookResult, ModeResult, ModelResult, MouthParams, MoveParams,
    PadBindingsResult, PoliciesResult, PoseParams, RebootMotorsParams, RobotState, SetModeParams, SkillNameParams,
    SkillParams, SkillsResult, SoccerParams, SoundParams, SoundTag, SubscribeParams, SubscribeResult, ThereminParams,
    ThereminResult, VolumeParams, VolumeResult,
};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::guard::{Facts, Guard};
use crate::ipc::{Event, IpcError, RpcClient};
use crate::map::Map;
use crate::tof::Tof;

const PAD_GRACE: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone)]
pub struct DuckOptions {
    pub client: String,
    pub state_hz: u32,
    pub poll_interval: Duration,
    pub guard: Guard,
    pub tof: Option<Tof>,
    pub map: Option<Map>,
}

impl Default for DuckOptions {
    fn default() -> Self {
        Self {
            client: format!("agentd-{}", std::process::id()),
            state_hz: 25,
            poll_interval: Duration::from_secs(2),
            guard: Guard::default(),
            tof: None,
            map: None,
        }
    }
}

/// What this daemon speaks, learnt from its own answers rather than from a version number.
///
/// Every params type is `deny_unknown_fields` on the daemon: a member the build does not know
/// is refused with [`code::INVALID_PARAMS`] naming it, a method it does not have with
/// [`code::METHOD_NOT_FOUND`]. Both are asked at connect, with calls that cannot move the robot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Speaks {
    /// The `api_version` the daemon answered `hello` with.
    pub api: u32,
    /// `robot.volume` / `robot.setVolume`, api 66.
    pub volume: bool,
    /// `robot.do`'s `command` member, api 76.
    pub do_command: bool,
    /// `robot.setSkill`'s `command` member, api 77. The one that cannot be probed — the call
    /// writes a skill — so it starts true and the first refusal teaches it.
    pub skill_command: bool,
}

impl Default for Speaks {
    fn default() -> Self {
        // A daemon not yet asked is assumed to speak everything: a needless refusal costs a
        // turn, a missing capability costs the tool.
        Self { api: 0, volume: true, do_command: true, skill_command: true }
    }
}

/// The skill name the probe aims at. It cannot exist, so the only answer it can provoke is the
/// one being asked for: whether the daemon understands `command` at all.
const PROBE: &str = "agentd probe";

#[derive(Debug, Clone)]
pub struct Duck {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    link: Mutex<Arc<Link>>,
    watches: Watches,
    subscribed: Mutex<SubscribeResult>,
    options: DuckOptions,
    socket: Option<std::path::PathBuf>,
    shared: Shared,
    dirty: Arc<AtomicBool>,
}

impl Inner {
    fn rpc(&self) -> Arc<RpcClient> {
        Arc::clone(&self.link.lock().unwrap().rpc)
    }
}

#[derive(Debug)]
struct Link {
    rpc: Arc<RpcClient>,
    stop: CancellationToken,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.cancel();
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[derive(Debug)]
struct Watches {
    state: watch::Sender<Option<Arc<RobotState>>>,
    health: watch::Sender<Option<Arc<HealthResult>>>,
    policies: watch::Sender<Option<Arc<PoliciesResult>>>,
    skills: watch::Sender<Option<Arc<SkillsResult>>>,
    names: watch::Sender<Option<Arc<Vec<String>>>>,
    model: watch::Sender<Option<Arc<ModelResult>>>,
    vetbook: watch::Sender<Option<Arc<Vetbook>>>,
    bindings: watch::Sender<Option<Arc<PadBindingsResult>>>,
}

impl Watches {
    fn new() -> Self {
        Self {
            state: watch::channel(None).0,
            health: watch::channel(None).0,
            policies: watch::channel(None).0,
            skills: watch::channel(None).0,
            names: watch::channel(None).0,
            model: watch::channel(None).0,
            vetbook: watch::channel(None).0,
            bindings: watch::channel(None).0,
        }
    }
}

#[derive(Debug)]
struct Shared {
    pad_seen: Arc<Mutex<Option<Instant>>>,
    pad_live: Arc<AtomicBool>,
    last_frame: Arc<Mutex<Option<Instant>>>,
    speaks: Arc<Mutex<Speaks>>,
}

impl Shared {
    fn new() -> Self {
        Self {
            pad_seen: Arc::new(Mutex::new(None)),
            pad_live: Arc::new(AtomicBool::new(false)),
            last_frame: Arc::new(Mutex::new(None)),
            speaks: Arc::new(Mutex::new(Speaks::default())),
        }
    }
}

async fn open<S>(
    stream: S,
    options: &DuckOptions,
    watches: &Watches,
    shared: &Shared,
) -> Result<(Link, SubscribeResult), IpcError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let rpc = Arc::new(RpcClient::spawn(stream));

    let hello: HelloResult = rpc
        .call_as(Call::Hello(HelloParams { api_version: API_VERSION, client: Some(options.client.clone()) }))
        .await?;
    *shared.speaks.lock().unwrap() = probe(&rpc, hello.api_version).await;

    // The pumps must be listening before the subscribe reply: a daemon may push the first
    // `robot.state` right after answering, and an unread event is a 20 ms wait for the next tick.
    let stop = CancellationToken::new();
    let tasks = pumps(&rpc, &stop, options, watches, shared);
    let subscribed: SubscribeResult =
        match rpc.call_as(Call::RobotSubscribe(SubscribeParams { hz: Some(options.state_hz) })).await {
            Ok(subscribed) => subscribed,
            Err(error) => {
                stop.cancel();
                return Err(error);
            }
        };
    Ok((Link { rpc, stop, tasks }, subscribed))
}

/// Asks the daemon what it speaks, with two calls that cannot move it.
async fn probe(rpc: &Arc<RpcClient>, api: u32) -> Speaks {
    let volume = !matches!(
        rpc.call_as::<VolumeResult>(Call::RobotVolume).await,
        Err(IpcError::Refused(ref refusal)) if refusal.code == code::METHOD_NOT_FOUND
    );
    // An unknown skill name cannot run, so this asks only whether the daemon understands the
    // member: a build without it refuses the frame, a build with it the name.
    let do_command = !matches!(
        rpc.call_as::<IntentResult>(Call::RobotDo(DoParams { skill: PROBE.to_owned(), command: Some([0.0; 3]) }))
            .await,
        Err(IpcError::Refused(ref refusal))
            if refusal.code == code::INVALID_PARAMS && refusal.message.contains("unknown field `command`")
    );
    Speaks { api, volume, do_command, skill_command: true }
}

fn supervise(inner: std::sync::Weak<Inner>, path: std::path::PathBuf) {
    tokio::spawn(async move {
        loop {
            let Some(alive) = inner.upgrade() else {
                return;
            };
            let closed = alive.rpc().closed();
            drop(alive);
            closed.cancelled().await;

            let mut wait = Duration::from_millis(500);
            loop {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(Duration::from_secs(5));

                let Some(alive) = inner.upgrade() else {
                    return;
                };
                let Ok(stream) = tokio::net::UnixStream::connect(&path).await else {
                    continue;
                };
                match open(stream, &alive.options, &alive.watches, &alive.shared).await {
                    Ok((link, subscribed)) => {
                        *alive.subscribed.lock().unwrap() = subscribed;
                        *alive.link.lock().unwrap() = Arc::new(link);
                        tracing::info!(path = %path.display(), "robot socket is back");
                        break;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the robot socket accepted but did not answer");
                    }
                }
            }
        }
    });
}

fn pumps(
    rpc: &Arc<RpcClient>,
    stop: &CancellationToken,
    options: &DuckOptions,
    watches: &Watches,
    shared: &Shared,
) -> Vec<JoinHandle<()>> {
    let state_task = {
        let mut events = rpc.events();
        let stop = stop.clone();
        let pad_seen = Arc::clone(&shared.pad_seen);
        let pad_live = Arc::clone(&shared.pad_live);
        let last_frame = Arc::clone(&shared.last_frame);
        let state_tx = watches.state.clone();
        let died = rpc.closed();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    () = died.cancelled() => break,
                    event = events.recv() => match event {
                        Ok(Event::State(state)) => {
                            *last_frame.lock().unwrap() = Some(Instant::now());
                            let live = state.movement.source.as_deref() == Some("padd")
                                && !is_deadman(&state);
                            pad_live.store(live, Ordering::Release);
                            if live {
                                *pad_seen.lock().unwrap() = Some(Instant::now());
                            }
                            state_tx.send_replace(Some(state));
                        }
                        Ok(Event::Other { .. }) => {}
                        Ok(Event::Closed) => break,
                        Err(broadcast::error::RecvError::Lagged(missed)) => {
                            tracing::debug!(missed, "telemetry lagged");
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                }
            }
            pad_live.store(false, Ordering::Release);
        })
    };

    let poll_task = {
        let rpc = Arc::clone(rpc);
        let stop = stop.clone();
        let interval = options.poll_interval;
        let health_tx = watches.health.clone();
        let policies_tx = watches.policies.clone();
        let skills_tx = watches.skills.clone();
        let names_tx = watches.names.clone();
        let model_tx = watches.model.clone();
        let vetbook_tx = watches.vetbook.clone();
        let bindings_tx = watches.bindings.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    _ = ticker.tick() => {
                        let (health, policies, skills, vetbook, bindings) = tokio::join!(
                            rpc.call_as::<HealthResult>(Call::RobotHealth),
                            rpc.call_as::<PoliciesResult>(Call::RobotPolicies),
                            rpc.call_as::<SkillsResult>(Call::RobotSkills),
                            rpc.call_as::<Vetbook>(Call::RobotVetbook),
                            rpc.call_as::<PadBindingsResult>(Call::PadBindings),
                        );
                        if let Ok(bindings) = bindings {
                            bindings_tx.send_replace(Some(Arc::new(bindings)));
                        }
                        if model_tx.borrow().is_none() {
                            match rpc.call_as::<ModelResult>(Call::RobotModel).await {
                                Ok(model) => {
                                    model_tx.send_replace(Some(Arc::new(model)));
                                }
                                Err(error) => tracing::debug!(%error, "robot.model failed"),
                            }
                        }
                        match vetbook {
                            Ok(vetbook) => {
                                vetbook_tx.send_replace(Some(Arc::new(vetbook)));
                            }
                            Err(error) => tracing::debug!(%error, "robot.vetbook failed"),
                        }
                        match health {
                            Ok(health) => {
                                health_tx.send_replace(Some(Arc::new(health)));
                            }
                            Err(error) => tracing::debug!(%error, "robot.health failed"),
                        }
                        match policies {
                            Ok(policies) => {
                                policies_tx.send_replace(Some(Arc::new(policies)));
                            }
                            Err(error) => tracing::debug!(%error, "robot.policies failed"),
                        }
                        match skills {
                            Ok(skills) => {
                                names_tx.send_replace(Some(Arc::new(names_of(&skills))));
                                skills_tx.send_replace(Some(Arc::new(skills)));
                            }
                            Err(error) => tracing::debug!(%error, "robot.skills failed"),
                        }
                    }
                }
            }
        })
    };

    vec![state_task, poll_task]
}

impl Drop for Inner {
    fn drop(&mut self) {
        if self.dirty.load(Ordering::Acquire) {
            let _ = self.rpc().notify(Call::RobotStop);
        }
    }
}

impl Duck {
    pub async fn connect<S>(stream: S, options: DuckOptions) -> Result<Self, IpcError>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
    {
        Self::start(stream, options, None).await
    }

    async fn start<S>(stream: S, options: DuckOptions, socket: Option<std::path::PathBuf>) -> Result<Self, IpcError>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
    {
        let watches = Watches::new();
        let shared = Shared::new();
        let (link, subscribed) = open(stream, &options, &watches, &shared).await?;

        let inner = Arc::new(Inner {
            link: Mutex::new(Arc::new(link)),
            watches,
            subscribed: Mutex::new(subscribed),
            socket,
            options,
            shared,
            dirty: Arc::new(AtomicBool::new(false)),
        });
        if let Some(path) = inner.socket.clone() {
            supervise(Arc::downgrade(&inner), path);
        }
        Ok(Self { inner })
    }

    #[cfg(unix)]
    pub async fn connect_unix(path: impl AsRef<std::path::Path>, options: DuckOptions) -> Result<Self, IpcError> {
        let path = path.as_ref().to_path_buf();
        let stream = tokio::net::UnixStream::connect(&path).await?;
        Self::start(stream, options, Some(path)).await
    }

    pub fn guard(&self) -> &Guard {
        &self.inner.options.guard
    }

    pub fn subscribed(&self) -> SubscribeResult {
        self.inner.subscribed.lock().unwrap().clone()
    }

    /// What the daemon on the other end speaks.
    pub fn speaks(&self) -> Speaks {
        *self.inner.shared.speaks.lock().unwrap()
    }

    /// Teaches [`Speaks::skill_command`] from the one refusal the probe cannot ask for.
    pub fn note_skill_command_refusal(&self, error: &IpcError) {
        let IpcError::Refused(refusal) = error else { return };
        if refusal.code == code::INVALID_PARAMS && refusal.message.contains("unknown field `command`") {
            self.inner.shared.speaks.lock().unwrap().skill_command = false;
        }
    }

    pub fn state(&self) -> Option<Arc<RobotState>> {
        self.inner.watches.state.borrow().clone()
    }

    pub fn with_state<R>(&self, f: impl FnOnce(&RobotState) -> R) -> Option<R> {
        self.inner.watches.state.borrow().as_ref().map(|state| f(state))
    }

    pub fn state_rx(&self) -> watch::Receiver<Option<Arc<RobotState>>> {
        self.inner.watches.state.subscribe()
    }

    pub fn health(&self) -> Option<Arc<HealthResult>> {
        self.inner.watches.health.borrow().clone()
    }

    pub fn policies(&self) -> Option<Arc<PoliciesResult>> {
        self.inner.watches.policies.borrow().clone()
    }

    pub fn policies_rx(&self) -> watch::Receiver<Option<Arc<PoliciesResult>>> {
        self.inner.watches.policies.subscribe()
    }

    pub fn homed(&self) -> Option<bool> {
        self.inner.watches.policies.borrow().as_ref().and_then(|p| p.homed)
    }

    pub fn skills(&self) -> Arc<Vec<String>> {
        self.inner.watches.names.borrow().clone().unwrap_or_default()
    }

    pub fn skills_rx(&self) -> watch::Receiver<Option<Arc<SkillsResult>>> {
        self.inner.watches.skills.subscribe()
    }

    /// Every skill with its file and timing — `skills()` is the names alone.
    pub fn skills_table(&self) -> Option<Arc<SkillsResult>> {
        self.inner.watches.skills.borrow().clone()
    }

    /// Ask the daemon now rather than reading the polled copy. What a tool that has just written
    /// an entry needs: the watch is refreshed on the poll interval, so a read straight after a
    /// write would otherwise answer with the state before it.
    pub async fn skills_now(&self) -> Result<SkillsResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotSkills).await
    }

    pub async fn policies_now(&self) -> Result<PoliciesResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotPolicies).await
    }

    pub async fn skills_settled(&self, patience: Duration) -> Arc<Vec<String>> {
        let mut rx = self.skills_rx();
        if rx.borrow().is_none() {
            let _ = tokio::time::timeout(patience, rx.wait_for(|s| s.is_some())).await;
        }
        drop(rx);
        self.skills()
    }

    pub fn pack_volts(&self) -> Option<f64> {
        self.inner.watches.health.borrow().as_ref().and_then(|h| h.battery.as_ref()).map(|b| b.volts)
    }

    pub fn pad_holding(&self, state: &RobotState) -> bool {
        if !self.inner.shared.pad_live.load(Ordering::Acquire) {
            return false;
        }
        let Some(at) = *self.inner.shared.pad_seen.lock().unwrap() else {
            return false;
        };
        let _ = state;
        at.elapsed() < PAD_GRACE
    }

    pub fn pad_released(&self) -> Option<Duration> {
        self.inner.shared.pad_seen.lock().unwrap().map(|at| at.elapsed())
    }

    pub fn frame_age(&self) -> Option<Duration> {
        self.inner.shared.last_frame.lock().unwrap().map(|at| at.elapsed())
    }

    pub fn is_closed(&self) -> bool {
        self.inner.rpc().is_closed()
    }

    pub fn other_driver(&self, state: &RobotState) -> bool {
        match state.movement.source.as_deref() {
            Some(name) if name != self.inner.options.client.as_str() && name != "padd" => !is_deadman(state),
            _ => false,
        }
    }

    pub fn model(&self) -> Option<Arc<ModelResult>> {
        self.inner.watches.model.borrow().clone()
    }

    pub fn vetbook(&self) -> Option<Arc<Vetbook>> {
        self.inner.watches.vetbook.borrow().clone()
    }

    pub fn bindings(&self) -> Option<Arc<PadBindingsResult>> {
        self.inner.watches.bindings.borrow().clone()
    }

    pub fn mode_name(&self) -> Option<String> {
        self.inner.watches.policies.borrow().as_ref().map(|policies| policies.mode.clone())
    }

    pub fn tof(&self) -> Option<&Tof> {
        self.inner.options.tof.as_ref()
    }

    pub fn map(&self) -> Option<&Map> {
        self.inner.options.map.as_ref()
    }

    pub fn front_m(&self, state: &RobotState) -> Option<f64> {
        let tof = self.tof()?;
        let model = self.model()?;
        let reading = tof.latest()?;
        crate::depth::front_m(state, &model, &reading, self.inner.options.guard.band)
    }

    pub fn facts_for<'a>(&self, state: &'a RobotState, front_m: Option<f64>) -> Facts<'a> {
        Facts {
            state,
            homed: self.homed(),
            enabled: self.inner.watches.policies.borrow().as_ref().map(|policies| policies.enabled),
            pack_volts: self.pack_volts(),
            front_m: front_m.or_else(|| self.front_m(state)),
            pad_holding: self.pad_holding(state),
            pad_released: self.pad_released(),
            autonomous: state.autonomous,
            other_driver: self.other_driver(state),
        }
    }

    pub fn move_by(&self, cmd: MoveParams) -> Result<(), IpcError> {
        self.inner.dirty.store(true, Ordering::Release);
        self.inner.rpc().notify(Call::RobotMove(cmd))
    }

    pub fn forget(&self) {
        self.inner.dirty.store(false, Ordering::Release);
    }

    pub fn stop(&self) -> Result<(), IpcError> {
        let sent = self.inner.rpc().notify(Call::RobotStop);
        if sent.is_ok() {
            self.inner.dirty.store(false, Ordering::Release);
        }
        sent
    }

    pub fn head(&self, head: HeadParams) -> Result<(), IpcError> {
        self.inner.rpc().notify(Call::RobotHead(head))
    }

    pub async fn look(&self, params: LookParams) -> Result<LookResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotLook(params)).await
    }

    pub fn say(&self, tag: SoundTag) -> Result<(), IpcError> {
        self.inner.rpc().notify(Call::RobotSound(SoundParams { tag, hold: None }))
    }

    pub async fn do_skill(&self, skill: &str, command: Option<[f64; 3]>) -> Result<IntentResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotDo(DoParams { skill: skill.to_owned(), command })).await
    }

    /// Run a different `.onnx` in one slot. The daemon writes the config entry and reloads
    /// itself, so there is no separate reload to forget; `"none"` empties the slot.
    pub async fn load_policy(&self, slot: &str, path: &str) -> Result<IntentResult, IpcError> {
        let params = LoadPolicyParams { slot: Some(slot.to_owned()), path: Some(path.to_owned()) };
        self.inner.rpc().call_as(Call::RobotLoadPolicy(params)).await
    }

    /// Add a skill, or change one that exists: one call, because the daemon owns both the file
    /// write and the reload that makes it live.
    pub async fn set_skill(&self, params: SkillParams) -> Result<IntentResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotSetSkill(params)).await
    }

    pub async fn remove_skill(&self, name: &str) -> Result<IntentResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotRemoveSkill(SkillNameParams { name: name.to_owned() })).await
    }

    pub async fn mode(&self) -> Result<ModeResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotMode).await
    }

    pub async fn set_mode(&self, mode: &str) -> Result<ModeResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotSetMode(SetModeParams { mode: mode.to_owned() })).await
    }

    pub async fn init(&self) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotInit).await
    }

    pub async fn enable(&self, on: bool) -> Result<IntentResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotEnable(EnableParams { on, toggle: false })).await
    }

    pub async fn reboot_motors(&self, ids: Vec<u8>) -> Result<IntentResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotRebootMotors(RebootMotorsParams { ids })).await
    }

    pub async fn relax(&self) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotRelax).await
    }

    pub async fn rest(&self) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotRest).await
    }

    pub async fn pose(&self, params: PoseParams) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotPose(params)).await
    }

    pub async fn mouth(&self, open: f64) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotMouth(MouthParams { open })).await
    }

    pub async fn flashlight(&self, params: FlashlightParams) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotFlashlight(params)).await
    }

    pub async fn autonomous(&self, active: bool) -> Result<IntentResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotAutonomous(AutonomyParams { active })).await
    }

    pub async fn soccer(&self, active: bool, autonomous: bool) -> Result<IntentResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotSoccer(SoccerParams { active, autonomous })).await
    }

    pub async fn theremin(&self, active: bool) -> Result<ThereminResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotTheremin(ThereminParams { active })).await
    }

    pub async fn chorale(&self, active: bool, piece: Option<u8>) -> Result<ChoraleResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotChorale(ChoraleParams { active, piece })).await
    }

    pub async fn chorale_pieces(&self) -> Result<ChoralePieces, IpcError> {
        self.inner.rpc().call_as(Call::RobotChoralePieces).await
    }

    pub async fn laser_track(&self, active: bool) -> Result<LaserTrackResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotLaserTrack(LaserTrackParams { active })).await
    }

    pub async fn volume(&self) -> Result<VolumeResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotVolume).await
    }

    pub async fn set_volume(&self, volume: u8) -> Result<VolumeResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotSetVolume(VolumeParams { volume })).await
    }
}

fn is_deadman(state: &RobotState) -> bool {
    state.movement.limited_by.iter().any(|reason| reason == "deadman")
}

fn names_of(skills: &SkillsResult) -> Vec<String> {
    let mut names: Vec<String> = skills.skills.iter().map(|s| s.name.clone()).collect();
    for name in &skills.built_in {
        if !names.iter().any(|known| known == name) {
            names.push(name.clone());
        }
    }
    names
}
