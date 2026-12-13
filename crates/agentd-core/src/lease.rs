use std::sync::Arc;

use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct Resource {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    gate: Arc<Mutex<()>>,
}

impl Default for Resource {
    fn default() -> Self {
        Self::new()
    }
}

impl Resource {
    pub fn new() -> Self {
        Self { inner: Arc::new(Inner { gate: Arc::new(Mutex::new(())) }) }
    }

    pub async fn acquire(&self, cancel: CancellationToken) -> Lease {
        let mut guard = None;
        tokio::select! {
            biased;
            () = cancel.cancelled() => {}
            acquired = self.inner.gate.clone().lock_owned() => guard = Some(acquired),
        }
        Lease { cancel, guard }
    }

    pub async fn claim(&self) -> Lease {
        self.acquire(CancellationToken::new()).await
    }
}

#[derive(Debug)]
pub struct Lease {
    cancel: CancellationToken,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Lease {
    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn holds(&self) -> bool {
        self.guard.is_some()
    }
}
