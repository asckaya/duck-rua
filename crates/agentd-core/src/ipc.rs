use duck_ipc_proto::{Call, Error as RpcError, Id, Request, Response, RobotState};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_stream::StreamExt;
use tokio_util::codec::{FramedRead, LinesCodec};
use tokio_util::sync::CancellationToken;
const MAX_LINE: usize = 4 << 20;
const CALL_TIMEOUT: Duration = Duration::from_secs(3);
#[derive(Debug, Clone)]
pub enum Event {
    State(Arc<RobotState>),
    Other { method: String, params: Option<Value> },
    Closed,
}
const STATE_PREFIX: &str = "{\"jsonrpc\":\"2.0\",\"method\":\"robot.state\"";
#[derive(serde::Deserialize)]
struct StateFrame {
    params: RobotState,
}
pub fn parse_state(line: &str) -> Result<Arc<RobotState>, serde_json::Error> {
    serde_json::from_str::<StateFrame>(line).map(|frame| Arc::new(frame.params))
}
pub fn is_state_frame(line: &str) -> bool {
    line.starts_with(STATE_PREFIX)
}
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("no answer within {0:?}")]
    Timeout(Duration),
    #[error("connection closed")]
    Closed,
    #[error(transparent)]
    Refused(RpcError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("encode: {0}")]
    Encode(#[from] serde_json::Error),
}
#[derive(Debug)]
pub struct RpcClient {
    tx: mpsc::UnboundedSender<String>,
    closed: CancellationToken,
    pending: Arc<Pending>,
    events: broadcast::Sender<Event>,
    next_id: AtomicU64,
    call_timeout: Duration,
}
type Pending = Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>;
impl RpcClient {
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
        tokio::spawn(async move {
            while let Some(mut line) = outbox.recv().await {
                line.push('\n');
                if let Err(error) = write.write_all(line.as_bytes()).await {
                    tracing::warn!(target: "agentd::ipc", %error, "robot socket write failed");
                    break;
                }
            }
        });
        let pending_half = Arc::clone(&pending);
        let events_half = events.clone();
        let closed_half = closed.clone();
        tokio::spawn(async move {
            while let Some(frame) = reader.next().await {
                let Ok(line) = frame else {
                    tracing::warn!(target: "agentd::ipc", "robot socket ended mid-frame");
                    break;
                };
                if line.trim().is_empty() {
                    continue;
                }
                if is_state_frame(&line) {
                    match parse_state(&line) {
                        Ok(state) => {
                            let _ = events_half.send(Event::State(state));
                        }
                        Err(error) => tracing::warn!( target: "agentd::ipc", %error, "unusable robot.state frame" ),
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
                        let _ = slot.send(outcome);
                    }
                } else {
                    let Ok(request) = serde_json::from_value::<Request>(value) else {
                        continue;
                    };
                    let _ = events_half.send(Event::Other { method: request.method, params: request.params });
                }
            }
            pending_half.lock().unwrap().clear();
            closed_half.cancel();
            tracing::info!(target: "agentd::ipc", "robot socket closed");
            let _ = events_half.send(Event::Closed);
        });
        Self { tx, closed, pending, events, next_id: AtomicU64::new(1), call_timeout: CALL_TIMEOUT }
    }
    pub fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }
    pub fn closed(&self) -> CancellationToken {
        self.closed.clone()
    }
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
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
    /// One JSON line per request; pending entries are removed on reply, timeout, or cancel.
    pub async fn call_as<T: DeserializeOwned>(&self, call: Call) -> Result<T, IpcError> {
        let value = self.call(call).await?;
        Ok(serde_json::from_value(value)?)
    }
    pub fn notify(&self, call: Call) -> Result<(), IpcError> {
        let request = Request::notify(&call);
        self.tx.send(serde_json::to_string(&request)?).map_err(|_| IpcError::Closed)
    }
}
#[cfg(test)]
mod tests {
    use duck_ipc_proto::{Call, Request, method};
    #[test]
    fn the_state_literal_is_the_one_the_proto_crate_writes() {
        assert_eq!(super::STATE_PREFIX, format!(r#"{{"jsonrpc":"2.0","method":"{}""#, method::ROBOT_STATE));
        assert_eq!(method::ROBOT_STATE, "robot.state");
    }
    #[test]
    fn a_state_frame_is_recognised_and_other_frames_are_not() {
        let state = "{\"jsonrpc\":\"2.0\",\"method\":\"robot.state\",\"params\":{\"t\":1}}";
        assert!(super::is_state_frame(state));
        let stop = serde_json::to_string(&Request::notify(&Call::RobotStop)).expect("a frame");
        assert!(!super::is_state_frame(&stop));
        let quoted = "{\"jsonrpc\":\"2.0\",\"method\":\"pad.report\",\"params\":{\"note\":\"'\"'\"'\"method\"'\"'\"\"'\"'\":\"robot.state\"'\"'\"'\"\"'\"'\"}}";
        assert!(!super::is_state_frame(quoted));
    }
}
