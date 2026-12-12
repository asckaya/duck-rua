//! The robot, as this process understands it.
//!
//! This is the only place that builds [`Call`]s. Everything above it — skills, tools, the MCP
//! server — asks for `move_by`, not for `robot.move`, and so cannot get the params wrong.
//!
//! What lives here is also the *state cache*: one stream of `robot.state` fanned out through a
//! `watch`, plus a slow poll of the two things a state frame does not carry (pack voltage,
//! whether the policy is homed) and the pad-arbitration history that no single frame can answer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use duck_ipc_proto::vetbook::Vetbook;
use duck_ipc_proto::{
    API_VERSION, AutonomyParams, Call, ChoraleParams, ChoralePieces, ChoraleResult, DoParams,
    EnableParams, FlashlightParams, HeadParams, HealthResult, HelloParams, IntentResult,
    LaserTrackParams, LaserTrackResult, LookParams, LookResult, ModeResult, ModelResult,
    MouthParams, MoveParams, PadBindingsResult, PoliciesResult, PoseParams, RebootMotorsParams,
    RobotState, SetModeParams, SkillsResult, SoccerParams, SoundParams, SoundTag, SubscribeParams,
    SubscribeResult, ThereminParams, ThereminResult, VolumeParams, VolumeResult,
};
use serde_json::Value;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::guard::{Facts, Guard};
use crate::ipc::{Event, IpcError, RpcClient};
use crate::map::Map;
use crate::tof::Tof;

/// A state frame older than this is treated as gone, not as the present.
const PAD_GRACE: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone)]
pub struct DuckOptions {
    /// Goes into `hello`, and so appears as `move.source` — that is how `agentd`'s commands
    /// become attributable in somebody else's state stream.
    pub client: String,
    /// `robot.subscribe` rate. 25 Hz is twice what the skills loop needs and half of what the
    /// daemon produces; the extra frames would only wake this process for nothing.
    pub state_hz: u32,
    /// How often the two non-frame facts are refreshed.
    pub poll_interval: Duration,
    pub guard: Guard,
    /// The head's depth sensor, when one exists. It is a separate daemon on a separate socket,
    /// so it is a field of its own rather than something the robot connection could answer.
    pub tof: Option<Tof>,
    /// `mapd`, when this process opened it. Same reasoning as [`Self::tof`].
    pub map: Option<Map>,
}

impl Default for DuckOptions {
    fn default() -> Self {
        Self {
            // Not just "agentd": two agentd processes on one duck (the resident `serve`, plus
            // a `agentd goto` somebody typed) both wrote this name, and `yield_to_others`
            // compares names to decide whose twist is whose. Identical names meant each one
            // mistook the other's live twist for its own and both drove. The pid makes the
            // comparison meaningful without needing an operator to invent a name.
            client: format!("agentd-{}", std::process::id()),
            state_hz: 25,
            poll_interval: Duration::from_secs(2),
            guard: Guard::default(),
            tof: None,
            map: None,
        }
    }
}

/// A connected, subscribed robot.
///
/// `Clone` is cheap and shares one connection: a tool handler, the skill loop and the
/// telemetry pump all talk over the same socket, which is what `robotd` expects anyway.
#[derive(Debug, Clone)]
pub struct Duck {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// Swapped when the socket is re-established. The channels, the pad history and the frame
    /// clock belong to the process, not to one connection, so they live outside it.
    link: Mutex<Arc<Link>>,
    watches: Watches,
    subscribed: Mutex<SubscribeResult>,
    options: DuckOptions,
    /// Where to reconnect. `None` when a caller handed over a stream: a pipe has no name to
    /// open twice.
    socket: Option<std::path::PathBuf>,
    shared: Shared,
    /// Did *we* ask the duck to move, and has that ask not been cancelled yet.
    ///
    /// An observer must not command: `agentd observe` opens the socket, reads, exits, and if it
    /// sent `robot.stop` on the way out it would be a second process cancelling a walk it never
    /// started — including a walk the pad is driving. So the drop-time stop is conditional.
    dirty: Arc<AtomicBool>,
}

impl Inner {
    fn rpc(&self) -> Arc<RpcClient> {
        Arc::clone(&self.link.lock().unwrap().rpc)
    }
}

/// One connection: the client, the pumps that feed the watches, and the token that stops them.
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

/// The channels a link feeds. They outlive every link.
#[derive(Debug)]
struct Watches {
    state: watch::Sender<Option<Arc<RobotState>>>,
    health: watch::Sender<Option<Arc<HealthResult>>>,
    policies: watch::Sender<Option<Arc<PoliciesResult>>>,
    skills: watch::Sender<Option<Arc<SkillsResult>>>,
    /// The names [`Duck::skills`] hands out: built once when `robot.skills` answers, not once
    /// per caller. The de-duplication used to run on every observation.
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

/// Facts that outlive a connection.
#[derive(Debug)]
struct Shared {
    /// When the pad was last seen driving. A single frame cannot say "the pad is *still*
    /// held", and flicker between two sources at 25 Hz would otherwise ping-pong a skill.
    pad_seen: Arc<Mutex<Option<Instant>>>,
    /// Kept current by the pump: is the pad holding the wheels *right now*.
    pad_live: Arc<AtomicBool>,
    /// When the last state frame arrived. A frame is only a fact about *now* for as long as
    /// this is short; `RobotState`'s own `t` is the daemon's clock, which says nothing about
    /// whether the link that carried it is still alive.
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

/// Handshake, subscribe, and start the pumps for one connection.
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

    rpc.call_as::<Value>(Call::Hello(HelloParams {
        api_version: API_VERSION,
        client: Some(options.client.clone()),
    }))
    .await?;

    let subscribed: SubscribeResult = rpc
        .call_as(Call::RobotSubscribe(SubscribeParams {
            hz: Some(options.state_hz),
        }))
        .await?;

    let stop = CancellationToken::new();
    let tasks = pumps(&rpc, &stop, options, watches, shared);
    Ok((Link { rpc, stop, tasks }, subscribed))
}

/// Wait for the socket to end, then put it back.
///
/// `robotd` restarts on a deploy, a crash, or `cargo xtask sim down && up`. Every reader holds a
/// `Receiver` on channels that survive the link, so a reconnect is invisible above this file:
/// the next frame arrives in the same place.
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

/// The two pumps a link owns: the state stream, and the slow poll of what it does not carry.
fn pumps(
    rpc: &Arc<RpcClient>,
    stop: &CancellationToken,
    options: &DuckOptions,
    watches: &Watches,
    shared: &Shared,
) -> Vec<JoinHandle<()>> {
    // State pump. `send_replace` rather than `send`: a slow consumer must see the newest
    // frame, never a backlog of stale velocities.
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
                    // The connection can end without the broadcast saying so — the reader
                    // task owns that news, and it cancels this token last. Without this arm
                    // the pump would hold the last frame forever and every `observe` would
                    // report a robot that stopped existing as `gate clear`.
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
                            // Losing frames is survivable: the newest one is the truth.
                            tracing::debug!(missed, "telemetry lagged");
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                }
            }
            // No frames are coming. Clearing this one is what stops a controller from
            // thinking somebody else has the wheels on a duck nobody can hear.
            pad_live.store(false, Ordering::Release);
        })
    };

    // Slow poll: the facts a `robot.state` frame does not carry.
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
                        // Concurrent, not sequential: `robot.health` touches servos and can
                        // sit on its whole 3-second timeout, and `robot.policies` — the one
                        // fact every gate needs — would then wait a full round behind it.
                        let (health, policies, skills, vetbook, bindings) = tokio::join!(
                            rpc.call_as::<HealthResult>(Call::RobotHealth),
                            rpc.call_as::<PoliciesResult>(Call::RobotPolicies),
                            rpc.call_as::<SkillsResult>(Call::RobotSkills),
                            rpc.call_as::<Vetbook>(Call::RobotVetbook),
                            rpc.call_as::<PadBindingsResult>(Call::PadBindings),
                        );
                        // A daemon that does not serve `pad.bindings` is not an error worth a
                        // line every two seconds; the absence is the answer.
                        if let Ok(bindings) = bindings {
                            bindings_tx.send_replace(Some(Arc::new(bindings)));
                        }
                        // The model is a constant of the running daemon: ask until it
                        // answers, then stop asking.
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
                                // Built once here so every caller shares one allocation.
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
        // Best effort: deadman would cover this within 500 ms anyway, but a clean shutdown
        // should not leave the duck walking for half a second after its agent exited.
        // Only if we were the ones walking it — see [`Inner::dirty`].
        if self.dirty.load(Ordering::Acquire) {
            let _ = self.rpc().notify(Call::RobotStop);
        }
    }
}

impl Duck {
    /// Handshake, subscribe, and start the pumps.
    pub async fn connect<S>(stream: S, options: DuckOptions) -> Result<Self, IpcError>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
    {
        Self::start(stream, options, None).await
    }

    async fn start<S>(
        stream: S,
        options: DuckOptions,
        socket: Option<std::path::PathBuf>,
    ) -> Result<Self, IpcError>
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

    /// Connect to the default `robotd` socket.
    #[cfg(unix)]
    pub async fn connect_default(options: DuckOptions) -> Result<Self, IpcError> {
        Self::connect_unix(duck_ipc_proto::socket::ROBOT, options).await
    }

    #[cfg(unix)]
    pub async fn connect_unix(
        path: impl AsRef<std::path::Path>,
        options: DuckOptions,
    ) -> Result<Self, IpcError> {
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

    /// The newest frame, shared. `None` before the first one.
    pub fn state(&self) -> Option<Arc<RobotState>> {
        self.inner.watches.state.borrow().clone()
    }

    /// Read the newest frame where it lies, without the `Arc` bump.
    ///
    /// The tick loop only needs one borrowed pass over the frame; `state()` exists for callers
    /// that need to hold it across something. Nothing inside `f` may await.
    pub fn with_state<R>(&self, f: impl FnOnce(&RobotState) -> R) -> Option<R> {
        self.inner
            .watches
            .state
            .borrow()
            .as_ref()
            .map(|state| f(state))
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

    /// The policies snapshot as a watch handle, for a caller that would rather wait a moment than
    /// report `unknown`. `robot.policies` is a round trip to a daemon that may be busy walking.
    pub fn policies_rx(&self) -> watch::Receiver<Option<Arc<PoliciesResult>>> {
        self.inner.watches.policies.subscribe()
    }

    pub fn homed(&self) -> Option<bool> {
        self.inner
            .watches
            .policies
            .borrow()
            .as_ref()
            .and_then(|p| p.homed)
    }

    /// The skills this robot answers to. Never hardcoded: which skills exist is config now.
    /// Everything `robot.do` answers to: the table's names, then the ones the daemon drives
    /// itself. `robot.policies` carries only the first group, so a `sit_toggle` or a
    /// `ground_pick` would look like a typo if this asked the policy list.
    pub fn skills(&self) -> Arc<Vec<String>> {
        self.inner
            .watches
            .names
            .borrow()
            .clone()
            .unwrap_or_default()
    }

    pub fn skills_rx(&self) -> watch::Receiver<Option<Arc<SkillsResult>>> {
        self.inner.watches.skills.subscribe()
    }

    /// The skill list, waiting a little for the first poll to land.
    ///
    /// `skills()` answers from a cache that a fresh connection has not filled yet, and the
    /// difference matters: an empty list turns a valid verb into "no such skill".
    pub async fn skills_settled(&self, patience: Duration) -> Arc<Vec<String>> {
        let mut rx = self.skills_rx();
        if rx.borrow().is_none() {
            let _ = tokio::time::timeout(patience, rx.wait_for(|s| s.is_some())).await;
        }
        drop(rx);
        self.skills()
    }

    pub fn pack_volts(&self) -> Option<f64> {
        self.inner
            .watches
            .health
            .borrow()
            .as_ref()
            .and_then(|h| h.battery.as_ref())
            .map(|b| b.volts)
    }

    /// Whether a person has the pad, as opposed to the pad merely being paired.
    ///
    /// The test is `move.source == "padd"` and *not* being clamped by deadman — a pad that is
    /// connected but idle is not driving, and yielding to it would make the robot refuse to
    /// move for as long as a phone was nearby.
    pub fn pad_holding(&self, state: &RobotState) -> bool {
        if !self.inner.shared.pad_live.load(Ordering::Acquire) {
            return false;
        }
        let Some(at) = *self.inner.shared.pad_seen.lock().unwrap() else {
            return false;
        };
        // `pad_live` is the memoised answer to "is the pad driving this frame" — it is set from
        // the frame being published, in the pump above. Re-reading the frame here would be the
        // same fact from a second source, and would cost a clone of it on every tick.
        let _ = state;
        at.elapsed() < PAD_GRACE
    }

    /// How long ago the pad last drove, if it ever has.
    ///
    /// This is the other half of a handback: `padd` disengages by sending one zero twist and
    /// going quiet, and `autod` takes the robot back a second after that twist goes stale. Until
    /// then the slot belongs to neither of them, and it is not ours to take.
    pub fn pad_released(&self) -> Option<Duration> {
        self.inner
            .shared
            .pad_seen
            .lock()
            .unwrap()
            .map(|at| at.elapsed())
    }

    /// How long ago the newest state frame arrived, if one ever did.
    ///
    /// `None` while the link is up but young; a large value once the daemon stopped talking.
    pub fn frame_age(&self) -> Option<Duration> {
        self.inner
            .shared
            .last_frame
            .lock()
            .unwrap()
            .map(|at| at.elapsed())
    }

    /// Whether the socket has ended. Reported rather than papered over: a frozen frame is not
    /// a robot that is standing still.
    pub fn is_closed(&self) -> bool {
        self.inner.rpc().is_closed()
    }

    /// Whether somebody who is neither us nor the pad is holding the wheels right now.
    ///
    /// `robotd` keeps the last writer in `move.source`, and `autod` introduces itself as
    /// `"autod"`, the console as itself, `robotctl` as itself. A twist that is still inside the
    /// deadman window means that client's command is live, so the slot is theirs.
    ///
    /// The pad is excluded because [`Self::pad_holding`] owns that case and has better evidence
    /// than a name: pad frames, and the release window that follows them.
    pub fn other_driver(&self, state: &RobotState) -> bool {
        match state.movement.source.as_deref() {
            Some(name) if name != self.inner.options.client.as_str() && name != "padd" => {
                !is_deadman(state)
            }
            _ => false,
        }
    }

    /// The model facts, once `robot.model` has answered.
    pub fn model(&self) -> Option<Arc<ModelResult>> {
        self.inner.watches.model.borrow().clone()
    }

    /// The robot's lifetime book, once `robot.vetbook` has answered.
    pub fn vetbook(&self) -> Option<Arc<Vetbook>> {
        self.inner.watches.vetbook.borrow().clone()
    }

    /// What each pad button runs, once `pad.bindings` has answered.
    pub fn bindings(&self) -> Option<Arc<PadBindingsResult>> {
        self.inner.watches.bindings.borrow().clone()
    }

    /// The drive mode this daemon reports: `walk` or `roller`.
    ///
    /// Read from `robot.policies` because that is the frame the gate already depends on; the
    /// separate `robot.mode` call would be a second source of the same fact.
    pub fn mode_name(&self) -> Option<String> {
        self.inner
            .watches
            .policies
            .borrow()
            .as_ref()
            .map(|policies| policies.mode.clone())
    }

    /// The head's depth sensor, when this process opened one.
    pub fn tof(&self) -> Option<&Tof> {
        self.inner.options.tof.as_ref()
    }

    /// `mapd`, when this process opened one.
    pub fn map(&self) -> Option<&Map> {
        self.inner.options.map.as_ref()
    }

    /// The nearest thing in front of the duck, in metres, from the head's depth sensor.
    ///
    /// `None` when there is no sensor, no model, no frame yet, or nothing in the band — see
    /// [`crate::depth::front_m`] for what "in front" means and why the floor is not a thing.
    pub fn front_m(&self, state: &RobotState) -> Option<f64> {
        let tof = self.tof()?;
        let model = self.model()?;
        let reading = tof.latest()?;
        crate::depth::front_m(state, &model, &reading, self.inner.options.guard.band)
    }

    /// The gate's inputs, assembled around a frame the caller already owns.
    ///
    /// `Facts` borrows the state because it is built once per tick; cloning a 61-joint frame
    /// 20 times a second to satisfy a lifetime would be the kind of cost that never shows up
    /// in a profile and always shows up on a battery.
    ///
    /// `front_m` is an override for a caller that has better information than the depth sensor;
    /// `None` asks the sensor. With no sensor the fact stays `None` and the guard's
    /// [`Guard::front_stop_m`] test cannot fire — "not measured" is not "clear".
    pub fn facts_for<'a>(&self, state: &'a RobotState, front_m: Option<f64>) -> Facts<'a> {
        Facts {
            state,
            homed: self.homed(),
            // The configuration bit, not the Start latch: `[policy] enabled = false` never drives.
            enabled: self
                .inner
                .watches
                .policies
                .borrow()
                .as_ref()
                .map(|policies| policies.enabled),
            pack_volts: self.pack_volts(),
            front_m: front_m.or_else(|| self.front_m(state)),
            pad_holding: self.pad_holding(state),
            pad_released: self.pad_released(),
            autonomous: state.autonomous,
            other_driver: self.other_driver(state),
        }
    }

    // ── intents ──────────────────────────────────────────────────────────────

    /// Continuous velocity. Sent as a notification: a reply would describe a velocity that is
    /// already superseded. Deadman covers the case where this process dies mid-sentence.
    pub fn move_by(&self, cmd: MoveParams) -> Result<(), IpcError> {
        self.inner.dirty.store(true, Ordering::Release);
        self.inner.rpc().notify(Call::RobotMove(cmd))
    }

    /// Let go of the wheels without saying anything.
    ///
    /// Giving way to the pad or to `autod` means sending *nothing*: `robot.stop` is itself a
    /// write to the twist slot, and that slot is last-writer-wins — so "politely parking" is
    /// taking the wheels from the person. The dirty flag still has to be cleared, or dropping
    /// this process sends exactly the command we just decided not to send.
    pub fn forget(&self) {
        self.inner.dirty.store(false, Ordering::Release);
    }

    /// Stop now. Safety-relevant and deliberately not queued behind anything.
    pub fn stop(&self) -> Result<(), IpcError> {
        let sent = self.inner.rpc().notify(Call::RobotStop);
        // Cleared only when the stop got out: a failed send is exactly the case the `Drop`
        // fallback exists for.
        if sent.is_ok() {
            self.inner.dirty.store(false, Ordering::Release);
        }
        sent
    }

    pub fn head(&self, head: HeadParams) -> Result<(), IpcError> {
        self.inner.rpc().notify(Call::RobotHead(head))
    }

    /// Aim the head at a point and wait for the daemon's IK answer.
    pub async fn look(&self, params: LookParams) -> Result<LookResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotLook(params)).await
    }

    /// Play a voice-bank sound. Fire and forget: nobody waits on a quack.
    pub fn say(&self, tag: SoundTag) -> Result<(), IpcError> {
        self.inner
            .rpc()
            .notify(Call::RobotSound(SoundParams { tag, hold: None }))
    }

    /// Run a one-shot skill. Discrete, so it uses a call: "refused, and here is why" is an
    /// answer the caller needs.
    ///
    /// `command` is the twist the skill's network is fed for this one run, in place of the
    /// constant in its config entry — how a policy whose command means *where* (the object
    /// grasp reads `[x, y, 0]`) is aimed. `None` is that constant, which is what a skill
    /// trained on one value wants, and therefore the common case.
    ///
    /// The daemon refuses a command for a skill that declares no range, and refuses a value
    /// outside it. Both refusals name the axis and the range; this returns them verbatim, so
    /// the model can correct the number instead of guessing at a silent no.
    pub async fn do_skill(
        &self,
        skill: &str,
        command: Option<[f64; 3]>,
    ) -> Result<IntentResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotDo(DoParams {
                skill: skill.to_owned(),
                command,
            }))
            .await
    }

    // ── the body, when it is not walking ─────────────────────────────────────

    /// Which drive mode the daemon is in right now (`walk` or `roller`).
    pub async fn mode(&self) -> Result<ModeResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotMode).await
    }

    /// Ask for a drive mode. A name this build does not know comes back as a refusal that lists
    /// the ones it does, not as an error with nothing in it.
    pub async fn set_mode(&self, mode: &str) -> Result<ModeResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotSetMode(SetModeParams {
                mode: mode.to_owned(),
            }))
            .await
    }

    /// Power the joints and ramp to the home pose. Needs no policy — this is the bench-robot
    /// verb, and the way back from `rest` and `relax`.
    ///
    /// It does **not** hand the robot to its policy: after it the duck stands, powered, and
    /// nothing drives. Use [`Duck::enable`] for that.
    pub async fn init(&self) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotInit).await
    }

    /// Hand the robot to its policy, or take it back — the pad's Start.
    ///
    /// This is the difference between a duck that stands and a duck that walks. `robotd` boots
    /// with the policy off ("nothing drives until something asks"), so a client that only calls
    /// [`Duck::init`] gets a powered duck at home and a gait that never engages. From limp, this
    /// brings it up on its way to driving; from the seat it stays seated — what ends a sit is
    /// the `sit_toggle` skill, not this.
    ///
    /// `on:false` stops the policy while holding the pose; it is not `relax`, which cuts torque.
    pub async fn enable(&self, on: bool) -> Result<IntentResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotEnable(EnableParams { on, toggle: false }))
            .await
    }

    /// Reboot servos by id; empty means every one. The way back from a servo in a hardware
    /// error without pulling the battery. It clears the policy latch, so the duck needs an
    /// `enable` (or `init`) afterwards.
    pub async fn reboot_motors(&self, ids: Vec<u8>) -> Result<IntentResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotRebootMotors(RebootMotorsParams { ids }))
            .await
    }

    /// Cut power to the joints. The robot collapses if nothing is holding it up: the caller is
    /// asking it to lie down, not to stand still.
    pub async fn relax(&self) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotRelax).await
    }

    /// Put the duck down for a rest: sit, ease to the rest pose, cut torque, reboot servos. It
    /// ends limp and stays there until [`Duck::init`].
    pub async fn rest(&self) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotRest).await
    }

    /// A pose offset on top of whatever is walking: crouch, lean, sway. `active: false` snaps
    /// back at once.
    pub async fn pose(&self, params: PoseParams) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotPose(params)).await
    }

    /// How open the beak is, 0..1.
    pub async fn mouth(&self, open: f64) -> Result<Value, IpcError> {
        self.inner
            .rpc()
            .call(Call::RobotMouth(MouthParams { open }))
            .await
    }

    /// The lamp on the head, if this duck has one.
    pub async fn flashlight(&self, params: FlashlightParams) -> Result<Value, IpcError> {
        self.inner.rpc().call(Call::RobotFlashlight(params)).await
    }

    /// The duck on its own program. A switch `robotd` holds and `autod` obeys; [`Call::RobotState`]
    /// reports it back as `autonomous`, which is what the guard yields to.
    pub async fn autonomous(&self, active: bool) -> Result<IntentResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotAutonomous(AutonomyParams { active }))
            .await
    }

    /// The ball code: it finds the ball, lines up and kicks. `autonomous` lets it start on its own
    /// instead of waiting for a pad button.
    pub async fn soccer(&self, active: bool, autonomous: bool) -> Result<IntentResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotSoccer(SoccerParams { active, autonomous }))
            .await
    }

    /// The head's depth sensor as an instrument: a hand in front of the beak is the pitch.
    pub async fn theremin(&self, active: bool) -> Result<ThereminResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotTheremin(ThereminParams { active }))
            .await
    }

    /// Look for other ducks to sing with. Refused by a robot that has not opted in.
    ///
    /// `piece` pins which piece this duck picks when it conducts; a follower sings whatever the
    /// conductor advertises, so an ensemble needs it set on every duck. `None` lets it choose.
    pub async fn chorale(
        &self,
        active: bool,
        piece: Option<u8>,
    ) -> Result<ChoraleResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotChorale(ChoraleParams { active, piece }))
            .await
    }

    /// What this duck can sing: built in first, then downloaded, each with the id
    /// [`Duck::chorale`] takes.
    pub async fn chorale_pieces(&self) -> Result<ChoralePieces, IpcError> {
        self.inner.rpc().call_as(Call::RobotChoralePieces).await
    }

    /// Track a red laser dot on the floor, or stop. Shared with everything else: a pushed stick
    /// wins over the dot, so this can be left on while driving.
    pub async fn laser_track(&self, active: bool) -> Result<LaserTrackResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotLaserTrack(LaserTrackParams { active }))
            .await
    }

    /// The speaker level, as the daemon has it stored.
    pub async fn volume(&self) -> Result<VolumeResult, IpcError> {
        self.inner.rpc().call_as(Call::RobotVolume).await
    }

    /// Set the speaker level, percent 0–100. Over 100 is refused, not clamped.
    pub async fn set_volume(&self, volume: u8) -> Result<VolumeResult, IpcError> {
        self.inner
            .rpc()
            .call_as(Call::RobotSetVolume(VolumeParams { volume }))
            .await
    }
}

/// Whether the daemon is currently clamping the robot to zero because it stopped hearing
/// commands — i.e. the pad is connected but nobody is squeezing it.
fn is_deadman(state: &RobotState) -> bool {
    state
        .movement
        .limited_by
        .iter()
        .any(|reason| reason == "deadman")
}

/// The skill names a `robot.skills` answer implies, in the order the picker wants them: the
/// table's own skills, then the ones the daemon drives itself (`built_in`), de-duplicated.
///
/// `robot.policies` only carries the first group, so a `sit_toggle` or a `ground_pick` would
/// look like a typo if the caller asked the policy list instead.
fn names_of(skills: &SkillsResult) -> Vec<String> {
    let mut names: Vec<String> = skills.skills.iter().map(|s| s.name.clone()).collect();
    for name in &skills.built_in {
        if !names.iter().any(|known| known == name) {
            names.push(name.clone());
        }
    }
    names
}
