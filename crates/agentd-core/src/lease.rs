//! One robot, one driver.
//!
//! A duck has a single pair of legs, so motions are serialised by a lease rather than by hope.
//! The lease is also why a newer request wins: cancelling the holder's token turns "two loops
//! alternate twists at 50 Hz" into "one stops, one starts".

use std::sync::Arc;

use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

/// A single exclusive resource: whoever holds the lease may command the duck.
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
        Self {
            inner: Arc::new(Inner {
                gate: Arc::new(Mutex::new(())),
            }),
        }
    }

    /// Wait for the wheels and take them.
    ///
    /// The cancellation token is the caller's, not ours: a job can be cancelled while it is still
    /// queued, which is the state where the only thing that can stop it is the token it brought.
    /// So the wait races the token, and a cancelled caller comes back at once with a lease that
    /// holds nothing and is already cancelled.
    pub async fn acquire(&self, cancel: CancellationToken) -> Lease {
        let mut guard = None;
        tokio::select! {
            biased;
            // Cancelled while queued: nothing to hold, and nothing to hand back.
            () = cancel.cancelled() => {}
            acquired = self.inner.gate.clone().lock_owned() => guard = Some(acquired),
        }
        Lease { cancel, guard }
    }

    /// Take the wheels for a caller that has nobody to pass a token in.
    pub async fn claim(&self) -> Lease {
        self.acquire(CancellationToken::new()).await
    }
}

/// Held for the duration of one motion. Dropping it releases the duck.
///
/// `guard` is `None` for a lease that was cancelled before it ever got the wheels: such a lease
/// commands nothing, and every motion that receives one stops on its first tick.
#[derive(Debug)]
pub struct Lease {
    cancel: CancellationToken,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Lease {
    /// Cancelled when somebody newer takes the wheels.
    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Whether this lease actually holds the duck.
    pub fn holds(&self) -> bool {
        self.guard.is_some()
    }
}
