//! The wire, and nothing above it.
//!
//! One `AF_UNIX` stream, one JSON object per line, `\n` framing — exactly what `robotd`
//! speaks. Everything here is generic over `AsyncRead + AsyncWrite` rather than over
//! `UnixStream`, which is what lets the tests run the real client against a fake robotd over
//! an in-memory duplex with no socket path, no permissions and no cleanup.
//!
//! Requests and notifications are built from [`duck_ipc_proto::Call`], so a method can never
//! be paired with another method's parameters — that drift is the thing the proto crate
//! exists to prevent, and re-deriving method names here would reintroduce it.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use duck_ipc_proto::{Call, Error as RpcError, Id, Request, Response, RobotState};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_stream::StreamExt;
use tokio_util::codec::{FramedRead, LinesCodec};
use tokio_util::sync::CancellationToken;

/// Longest line a peer may send. `robot.state` with 61 joints and a skeleton is a few KiB;
/// 4 MiB is two orders of magnitude of headroom and still refuses a runaway writer.
const MAX_LINE: usize = 4 << 20;

/// How long a call waits for its answer before giving up.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);

/// Something the daemon pushed without being asked.
#[derive(Debug, Clone)]
pub enum Event {
    /// A `robot.state` frame.
    ///
    /// Behind an `Arc` because a frame is an order of magnitude larger than every other
    /// variant and `Event` is cloned once per subscriber: the clone should bump a refcount,
    /// not copy sixty-one joints, their targets and a skeleton. Every consumer wants to
    /// *read* the frame, never to own a unique copy of it.
    State(Arc<RobotState>),
    /// Any other notification. Kept raw: `agentd` does not care what `pad.report` means, and
    /// pretending to would mean carrying types it never reads.
    Other {
        method: String,
        params: Option<Value>,
    },
    /// The connection ended: the daemon exited, the socket closed, or a frame was unreadable.
    /// Sent once, after every other event.
    Closed,
}

/// The literal that opens a `robot.state` notification, and the reason the parser below can
/// dispatch before it has parsed anything.
///
/// `Request` serialises its fields in declaration order (`jsonrpc`, then `method`, then
/// `params`), so in a state frame this text always precedes `"params"`. The test at the
/// bottom of this file keeps the literal honest against [`method::ROBOT_STATE`].
const STATE_METHOD: &str = "\"method\":\"robot.state\"";

/// A notification carrying a state frame, parsed in one pass.
#[derive(serde::Deserialize)]
struct StateFrame {
    params: RobotState,
}

/// The typed parse of a `robot.state` frame.
///
/// This is the hottest parse in the process: the daemon pushes twenty-five of these a second and
/// every one of them is a whole robot. `crates/agentd-core/benches/frames.rs` measures it against
/// the generic `Value` path so a regression shows up as a number, not as a warm duck.
pub fn parse_state(line: &str) -> Result<Arc<RobotState>, serde_json::Error> {
    serde_json::from_str::<StateFrame>(line).map(|frame| Arc::new(frame.params))
}

/// Is this line a `robot.state` notification?
///
/// Asked of the raw text, before parsing, because that is the whole point: a state frame is
/// 60% of the traffic and the largest thing on the wire, and materialising it as a
/// `serde_json::Value` first costs 10.3 µs and 205 allocations per frame — 189 of them for a
/// tree that is thrown away one line later. Parsing the frame directly into `RobotState`
/// costs 5.3 µs and 23.
///
/// A frame whose *params* happen to contain this text is not mistaken for one: the method
/// name has to come first.
pub fn is_state_frame(line: &str) -> bool {
    match (line.find(STATE_METHOD), line.find("\"params\"")) {
        (Some(method), Some(params)) => method < params,
        _ => false,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("no answer within {0:?}")]
    Timeout(Duration),
    #[error("connection closed")]
    Closed,
    #[error(transparent)]
    Refused(RpcError),
    // `{0}` only: `std::io::Error` already prints its own "(os error 2)", and a wrapper that
    // says it twice reads like two different failures.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("encode: {0}")]
    Encode(#[from] serde_json::Error),
}

/// A JSON-RPC client that owns both halves of one connection.
///
/// The reader task is the only place pending replies are resolved, so a caller never blocks
/// the connection it is asking over: twenty concurrent calls share one socket.
#[derive(Debug)]
pub struct RpcClient {
    tx: mpsc::UnboundedSender<String>,
    /// Set when the reader stops, for any reason. Fails in-flight calls as `Closed` instead of
    /// letting each one burn its full 3-second budget on a reply that cannot arrive, and lets
    /// whoever is watching the event stream notice that the stream ended.
    closed: CancellationToken,
    pending: Arc<Pending>,
    events: broadcast::Sender<Event>,
    next_id: AtomicU64,
    call_timeout: Duration,
}

type Pending = Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>;

impl RpcClient {
    /// Split `stream` and start serving it. Both tasks end when either half closes.
    pub fn spawn<S>(stream: S) -> Self
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (read, mut write) = tokio::io::split(stream);
        let mut reader = FramedRead::new(read, LinesCodec::new_with_max_length(MAX_LINE));

        let (tx, mut outbox) = mpsc::unbounded_channel::<String>();
        let (events, _) = broadcast::channel(512);
        let pending: Arc<Pending> = Arc::new(Mutex::new(HashMap::new()));
        let closed = CancellationToken::new();

        // Writer: everything that leaves this process goes through one owner, so two tasks
        // cannot interleave halves of a line.
        tokio::spawn(async move {
            while let Some(line) = outbox.recv().await {
                // Framing is one newline, so the codec would only be appending one: writing
                // the half directly keeps the sink out of the dependency list. One `write_all`
                // per command, not two — a 20 Hz loop does this 20 times a second.
                if write.write_all(line.as_bytes()).await.is_err()
                    || write.write_all(b"\n").await.is_err()
                {
                    break;
                }
            }
        });

        // Reader: resolve replies by id, fan notifications out to whoever is listening.
        let pending_half = Arc::clone(&pending);
        let events_half = events.clone();
        let closed_half = closed.clone();
        tokio::spawn(async move {
            while let Some(frame) = reader.next().await {
                let Ok(line) = frame else {
                    // A codec error is the one case a reader can die without the socket doing
                    // it: an over-long line. Say so, because "the robot went quiet" and "we sent
                    // something it could not frame" have different fixes.
                    tracing::warn!(target: "agentd::ipc", "robot socket ended mid-frame");
                    break;
                };
                if line.trim().is_empty() {
                    continue;
                }
                if is_state_frame(&line) {
                    // The hottest parse in the process, and the only one whose shape is known in
                    // advance: straight into the typed frame, no intermediate tree.
                    match parse_state(&line) {
                        Ok(state) => {
                            let _ = events_half.send(Event::State(state));
                        }
                        Err(error) => tracing::warn!(
                            target: "agentd::ipc",
                            %error,
                            "unusable robot.state frame"
                        ),
                    }
                    continue;
                }

                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    tracing::warn!(target: "agentd::ipc", "unparsable frame from robot");
                    continue;
                };

                let is_reply = value.get("result").is_some() || value.get("error").is_some();
                if is_reply {
                    let Ok(response) = serde_json::from_value::<Response>(value) else {
                        continue;
                    };
                    let id = match response.id {
                        Some(Id::Number(n)) => n,
                        _ => continue,
                    };
                    if let Some(slot) = pending_half.lock().unwrap().remove(&id) {
                        let outcome = match response.error {
                            Some(error) => Err(error),
                            None => Ok(response.result.unwrap_or(Value::Null)),
                        };
                        // A dropped receiver just means the caller gave up first.
                        let _ = slot.send(outcome);
                    }
                } else {
                    // Everything else is a one-shot notification (`pad.report` and the like),
                    // which is parsed once into the shape this process actually reads.
                    let Ok(request) = serde_json::from_value::<Request>(value) else {
                        continue;
                    };
                    let _ = events_half.send(Event::Other {
                        method: request.method,
                        params: request.params,
                    });
                }
            }
            // Everyone waiting for an answer gets `Closed` now rather than a 3-second timeout
            // that reads like a busy robot. Dropping the oneshot senders is what makes that
            // distinction; without it the failure looks like slowness.
            pending_half.lock().unwrap().clear();
            closed_half.cancel();
            let _ = events_half.send(Event::Closed);
        });

        Self {
            tx,
            closed,
            pending,
            events,
            next_id: AtomicU64::new(1),
            call_timeout: CALL_TIMEOUT,
        }
    }

    /// Replace the per-call budget. A robot that is mid-fall can be slow to answer, but a tool
    /// the model is waiting on must not hang for a minute either.
    pub fn set_call_timeout(&mut self, timeout: Duration) {
        self.call_timeout = timeout;
    }

    /// Whether the connection has ended. Checked by loops that would otherwise keep serving a
    /// frozen last frame as if it were news.
    pub fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }

    /// Resolves when the connection ends.
    pub fn closed(&self) -> CancellationToken {
        self.closed.clone()
    }

    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Ask, and wait for the answer.
    pub async fn call(&self, call: Call) -> Result<Value, IpcError> {
        if self.closed.is_cancelled() {
            return Err(IpcError::Closed);
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);

        let request = Request::call(Id::Number(id), &call);
        if self.tx.send(serde_json::to_string(&request)?).is_err() {
            let _ = self.pending.lock().unwrap().remove(&id);
            return Err(IpcError::Closed);
        }

        match tokio::time::timeout(self.call_timeout, rx).await {
            Err(_) => {
                let _ = self.pending.lock().unwrap().remove(&id);
                Err(IpcError::Timeout(self.call_timeout))
            }
            Ok(Err(_)) => Err(IpcError::Closed),
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(error))) => Err(IpcError::Refused(error)),
        }
    }

    /// Ask, and decode the answer into `T`.
    pub async fn call_as<T: DeserializeOwned>(&self, call: Call) -> Result<T, IpcError> {
        let value = self.call(call).await?;
        Ok(serde_json::from_value(value)?)
    }

    /// Send without asking. This is how every continuous intent travels: a reply to a velocity
    /// superseded 50 ms later is pure overhead, and deadman is the real answer anyway.
    pub fn notify(&self, call: Call) -> Result<(), IpcError> {
        let request = Request::notify(&call);
        self.tx
            .send(serde_json::to_string(&request)?)
            .map_err(|_| IpcError::Closed)
    }
}

#[cfg(test)]
mod tests {
    use duck_ipc_proto::{Call, Request, method};

    /// The sniffer in front of the parser is a literal, and a literal about someone else's
    /// serialiser rots. This is the assertion that keeps it from rotting quietly: if the
    /// protocol crate ever renames the method, this says so before a frame silently takes the
    /// slow path.
    #[test]
    fn the_state_literal_is_the_one_the_proto_crate_writes() {
        assert_eq!(
            super::STATE_METHOD,
            format!("\"method\":\"{}\"", method::ROBOT_STATE)
        );
        assert_eq!(method::ROBOT_STATE, "robot.state");
    }

    #[test]
    fn a_state_frame_is_recognised_and_other_frames_are_not() {
        // The shape the daemon writes: method before params.
        let state = "{\"jsonrpc\":\"2.0\",\"method\":\"robot.state\",\"params\":{\"t\":1}}";
        assert!(super::is_state_frame(state));

        // Any other notification, including one whose params merely mention the method.
        let stop = serde_json::to_string(&Request::notify(&Call::RobotStop)).expect("a frame");
        assert!(!super::is_state_frame(&stop));
        let quoted = "{\"jsonrpc\":\"2.0\",\"method\":\"pad.report\",\"params\":{\"note\":\"'\"'\"'\"method\"'\"'\"\"'\"'\":\"robot.state\"'\"'\"'\"\"'\"'\"}}";
        assert!(!super::is_state_frame(quoted));
    }
}
