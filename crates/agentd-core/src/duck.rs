use crate::guard::{Facts, Guard};
use crate::ipc::{Event, IpcError, RpcClient};
use crate::map::Map;
use crate::tof::Tof;
use duck_ipc_proto::vetbook::Vetbook;
use duck_ipc_proto::*;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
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
        Arc::clone(&self.link.lock().expect("robot link lock").rpc)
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
fn chan<T>() -> watch::Sender<Option<Arc<T>>> {
    watch::channel(None).0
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
            state: chan(),
            health: chan(),
            policies: chan(),
            skills: chan(),
            names: chan(),
            model: chan(),
            vetbook: chan(),
            bindings: chan(),
        }
    }
}
#[derive(Debug)]
struct Shared {
    pad_seen: Arc<Mutex<Option<Instant>>>,
    pad_live: Arc<AtomicBool>,
    last_frame: Arc<Mutex<Option<Instant>>>,
}
impl Shared {
    fn new() -> Self {
        Self {
            pad_seen: Arc::new(Mutex::new(None)),
            pad_live: Arc::new(AtomicBool::new(false)),
            last_frame: Arc::new(Mutex::new(None)),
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
    let _: HelloResult = rpc
        .call_as(Call::Hello(HelloParams { api_version: API_VERSION, client: Some(options.client.clone()) }))
        .await?;
    let stop = CancellationToken::new();
    let tasks = pumps(&rpc, &stop, options, watches, shared);
    // Subscribe only after the handshake; a refused subscription tears down pumps for this link.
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
                    Err(error) => tracing::warn!(%error, "the robot socket accepted but did not answer"),
                }
            }
        }
    });
}
fn record<T>(tx: &watch::Sender<Option<Arc<T>>>, result: Result<T, IpcError>, name: &str) {
    match result {
        Ok(value) => {
            tx.send_replace(Some(Arc::new(value)));
        }
        Err(error) => tracing::debug!(%error, "{name} failed"),
    }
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
        let (pad_seen, pad_live, last_frame) =
            (Arc::clone(&shared.pad_seen), Arc::clone(&shared.pad_live), Arc::clone(&shared.last_frame));
        let state_tx = watches.state.clone();
        let died = rpc.closed();
        tokio::spawn(async move {
            loop {
                tokio::select! { biased; () = stop.cancelled() => break, () = died.cancelled() => break, event = events.recv() => match event { Ok(Event::State(state)) => { *last_frame.lock().unwrap() = Some(Instant::now()); let live = state.movement.source.as_deref() == Some("padd") && !is_deadman(&state); pad_live.store(live, Ordering::Release); if live { *pad_seen.lock().unwrap() = Some(Instant::now()); } state_tx.send_replace(Some(state)); } Ok(Event::Other { .. }) => {} Ok(Event::Closed) => break, Err(broadcast::error::RecvError::Lagged(missed)) => tracing::debug!(missed, "telemetry lagged"), Err(broadcast::error::RecvError::Closed) => break, }, }
            }
            pad_live.store(false, Ordering::Release);
        })
    };
    let poll_task = {
        let rpc = Arc::clone(rpc);
        let stop = stop.clone();
        let interval = options.poll_interval;
        let (health_tx, policies_tx, skills_tx, names_tx, model_tx, vetbook_tx, bindings_tx) = (
            watches.health.clone(),
            watches.policies.clone(),
            watches.skills.clone(),
            watches.names.clone(),
            watches.model.clone(),
            watches.vetbook.clone(),
            watches.bindings.clone(),
        );
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! { biased; () = stop.cancelled() => break, _ = ticker.tick() => { let (health, policies, skills, vetbook, bindings) = tokio::join!( rpc.call_as::<HealthResult>(Call::RobotHealth), rpc.call_as::<PoliciesResult>(Call::RobotPolicies), rpc.call_as::<SkillsResult>(Call::RobotSkills), rpc.call_as::<Vetbook>(Call::RobotVetbook), rpc.call_as::<PadBindingsResult>(Call::PadBindings), ); record(&bindings_tx, bindings, "robot.bindings"); if model_tx.borrow().is_none() { record(&model_tx, rpc.call_as::<ModelResult>(Call::RobotModel).await, "robot.model"); } record(&vetbook_tx, vetbook, "robot.vetbook"); record(&health_tx, health, "robot.health"); record(&policies_tx, policies, "robot.policies"); if let Ok(skills) = skills { names_tx.send_replace(Some(Arc::new(names_of(&skills)))); skills_tx.send_replace(Some(Arc::new(skills))); } else if let Err(error) = skills { tracing::debug!(%error, "robot.skills failed"); } } }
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
    pub fn skills_table(&self) -> Option<Arc<SkillsResult>> {
        self.inner.watches.skills.borrow().clone()
    }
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
    pub fn pad_holding(&self, _state: &RobotState) -> bool {
        if !self.inner.shared.pad_live.load(Ordering::Acquire) {
            return false;
        }
        let Some(at) = *self.inner.shared.pad_seen.lock().unwrap() else {
            return false;
        };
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
    pub fn say(&self, tag: SoundTag) -> Result<(), IpcError> {
        self.inner.rpc().notify(Call::RobotSound(SoundParams { tag, hold: None }))
    }
}
macro_rules! duck_calls { ($(fn $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty => $call:expr;)*) => {$( impl Duck { pub async fn $name(&self $(, $arg: $ty)*) -> Result<$ret, IpcError> { self.inner.rpc().call_as($call).await } } )*}; }
duck_calls! { fn do_skill(skill: &str, command: Option<[f64; 3]>) -> IntentResult => Call::RobotDo(DoParams { skill: skill.to_owned(), command }); fn load_policy(slot: &str, path: &str) -> IntentResult => Call::RobotLoadPolicy(LoadPolicyParams { slot: Some(slot.to_owned()), path: Some(path.to_owned()) }); fn set_skill(params: SkillParams) -> IntentResult => Call::RobotSetSkill(params); fn remove_skill(name: &str) -> IntentResult => Call::RobotRemoveSkill(SkillNameParams { name: name.to_owned() }); fn set_mode(mode: &str) -> ModeResult => Call::RobotSetMode(SetModeParams { mode: mode.to_owned() }); fn enable(on: bool) -> IntentResult => Call::RobotEnable(EnableParams { on, toggle: false }); fn reboot_motors(ids: Vec<u8>) -> IntentResult => Call::RobotRebootMotors(RebootMotorsParams { ids }); fn mouth(open: f64) -> Value => Call::RobotMouth(MouthParams { open }); fn autonomous(active: bool) -> IntentResult => Call::RobotAutonomous(AutonomyParams { active }); fn soccer(active: bool, autonomous: bool) -> IntentResult => Call::RobotSoccer(SoccerParams { active, autonomous }); fn theremin(active: bool) -> ThereminResult => Call::RobotTheremin(ThereminParams { active }); fn chorale(active: bool, piece: Option<u8>) -> ChoraleResult => Call::RobotChorale(ChoraleParams { active, piece }); fn laser_track(active: bool) -> LaserTrackResult => Call::RobotLaserTrack(LaserTrackParams { active }); fn set_volume(volume: u8) -> VolumeResult => Call::RobotSetVolume(VolumeParams { volume }); fn look(params: LookParams) -> LookResult => Call::RobotLook(params); fn mode() -> ModeResult => Call::RobotMode; fn init() -> Value => Call::RobotInit; fn relax() -> Value => Call::RobotRelax; fn rest() -> Value => Call::RobotRest; fn pose(params: PoseParams) -> Value => Call::RobotPose(params); fn flashlight(params: FlashlightParams) -> Value => Call::RobotFlashlight(params); fn chorale_pieces() -> ChoralePieces => Call::RobotChoralePieces; fn volume() -> VolumeResult => Call::RobotVolume; }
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
