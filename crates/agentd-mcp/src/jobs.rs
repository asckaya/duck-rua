use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use agentd_core::{Lease, Report, Resource, Stop};
use tokio::sync::{Mutex, Notify, watch};
use tokio_util::sync::CancellationToken;

use crate::tools::Output;

pub type JobId = u64;

const MAX_JOBS: usize = 64;

#[derive(Debug, Clone)]
pub struct Finished {
    pub report: Option<Report>,
    pub output: Output,
}

#[derive(Debug, Clone)]
pub enum JobState {
    Queued,
    Running,
    Done(Finished),
}

#[derive(Debug, Clone)]
pub enum Waited {
    Finished(JobStatus),
    Pending(JobStatus),
    Nothing,
    Missing,
}

#[derive(Debug, Clone)]
pub struct JobStatus {
    pub id: JobId,
    pub label: String,
    pub elapsed_ms: u64,
    pub state: JobState,
}

impl JobStatus {
    pub fn done(&self) -> Option<&Finished> {
        match &self.state {
            JobState::Done(finished) => Some(finished),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct Entry {
    label: String,
    began: Instant,
    status: watch::Receiver<JobState>,
    cancel: CancellationToken,
    finished: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    next: AtomicU64,
    finished: AtomicU64,
    delivered: AtomicU64,
    entries: Mutex<HashMap<JobId, Entry>>,
    wake: Notify,
    duck: Resource,
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new()
    }
}

impl Jobs {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                next: AtomicU64::new(1),
                finished: AtomicU64::new(0),
                delivered: AtomicU64::new(0),
                entries: Mutex::new(HashMap::new()),
                wake: Notify::new(),
                duck: Resource::new(),
            }),
        }
    }

    pub async fn start<F, Fut>(&self, label: &str, run: F) -> JobId
    where
        F: FnOnce(Lease) -> Fut + Send + 'static,
        Fut: Future<Output = Output> + Send + 'static,
    {
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        let cancel = CancellationToken::new();
        let (tx, rx) = watch::channel(JobState::Queued);

        self.inner.entries.lock().await.insert(
            id,
            Entry {
                label: label.to_owned(),
                began: Instant::now(),
                status: rx,
                cancel: cancel.clone(),
                finished: None,
            },
        );

        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let lease = inner.duck.acquire(cancel.clone()).await;
            if cancel.is_cancelled() {
                let output = Output::motion(false, format!("job {id}: cancelled before it started"));
                finish(&inner, id, tx, Some(Report::idle(Stop::Preempted)), output).await;
                return;
            }
            let _ = tx.send(JobState::Running);
            inner.wake.notify_waiters();

            let output = run(lease).await;
            finish(&inner, id, tx, None, output).await;
        });
        id
    }

    pub async fn contains(&self, id: JobId) -> bool {
        self.inner.entries.lock().await.contains_key(&id)
    }

    pub async fn get(&self, id: JobId) -> Option<JobStatus> {
        let entries = self.inner.entries.lock().await;
        entries.get(&id).map(|entry| status_of(id, entry))
    }

    pub async fn wait(&self, id: Option<JobId>, budget: Duration) -> Waited {
        let deadline = Instant::now() + budget;
        loop {
            let mut watch = match id {
                Some(want) => {
                    let entries = self.inner.entries.lock().await;
                    let Some(entry) = entries.get(&want) else {
                        return Waited::Missing;
                    };
                    let done = finished(&entry.status);
                    if done {
                        return Waited::Finished(status_of(want, entry));
                    }
                    Some(entry.status.clone())
                }
                None => {
                    let delivered = self.inner.delivered.load(Ordering::Acquire);
                    let next = {
                        let entries = self.inner.entries.lock().await;
                        entries
                            .iter()
                            .filter_map(|(id, entry)| {
                                let order = entry.finished?;
                                (order > delivered).then_some((order, *id))
                            })
                            .min()
                    };
                    if let Some((order, id)) = next {
                        self.inner.delivered.store(order, Ordering::Release);
                        let entries = self.inner.entries.lock().await;
                        let Some(entry) = entries.get(&id) else {
                            continue;
                        };
                        return Waited::Finished(status_of(id, entry));
                    }
                    None
                }
            };

            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return match id {
                    Some(want) => {
                        let entries = self.inner.entries.lock().await;
                        match entries.get(&want) {
                            Some(entry) => Waited::Pending(status_of(want, entry)),
                            None => Waited::Missing,
                        }
                    }
                    None => Waited::Nothing,
                };
            }

            match watch.as_mut() {
                Some(status) => {
                    tokio::select! {
                        result = status.wait_for(|state| matches!(state, JobState::Done(_))) => {
                            if result.is_err() {
                                return Waited::Missing;
                            }
                        }
                        () = tokio::time::sleep(left) => {}
                    }
                }
                None => {
                    tokio::select! {
                        () = self.inner.wake.notified() => {}
                        () = tokio::time::sleep(left) => {}
                    }
                }
            }
        }
    }

    pub async fn cancel(&self, id: Option<JobId>) {
        let entries = self.inner.entries.lock().await;
        match id {
            Some(want) => {
                if let Some(entry) = entries.get(&want) {
                    entry.cancel.cancel();
                }
            }
            None => {
                for entry in entries.values() {
                    entry.cancel.cancel();
                }
            }
        }
        drop(entries);
        self.inner.wake.notify_waiters();
    }

    pub async fn prune(&self) {
        let mut entries = self.inner.entries.lock().await;
        if entries.len() <= MAX_JOBS {
            return;
        }
        let mut finished: Vec<(JobId, Instant)> = entries
            .iter()
            .filter(|(_, entry)| matches!(*entry.status.borrow(), JobState::Done(_)))
            .map(|(id, entry)| (*id, entry.began))
            .collect();
        finished.sort_by_key(|(_, began)| *began);
        let excess = entries.len() - MAX_JOBS;
        for (id, _) in finished.into_iter().take(excess) {
            entries.remove(&id);
        }
    }

    pub async fn busy(&self) -> bool {
        let entries = self.inner.entries.lock().await;
        entries.values().any(|entry| !matches!(*entry.status.borrow(), JobState::Done(_)))
    }
}

async fn finish(inner: &Arc<Inner>, id: JobId, tx: watch::Sender<JobState>, report: Option<Report>, output: Output) {
    let _ = tx.send(JobState::Done(Finished { report, output }));
    let order = inner.finished.fetch_add(1, Ordering::AcqRel) + 1;
    let mut buried = false;
    if let Some(entry) = inner.entries.lock().await.get_mut(&id) {
        entry.finished = Some(order);
        buried = entry.cancel.is_cancelled();
    }
    if buried {
        inner.delivered.fetch_max(order, Ordering::AcqRel);
    }
    inner.wake.notify_waiters();
}

fn finished(status: &watch::Receiver<JobState>) -> bool {
    matches!(*status.borrow(), JobState::Done(_))
}

fn status_of(id: JobId, entry: &Entry) -> JobStatus {
    JobStatus {
        id,
        label: entry.label.clone(),
        elapsed_ms: entry.began.elapsed().as_millis() as u64,
        state: entry.status.borrow().clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instant() -> impl FnOnce(Lease) -> std::future::Ready<Output> {
        |_lease| std::future::ready(Output::ok("done"))
    }

    #[tokio::test]
    async fn a_cancelled_queue_does_not_wait_for_the_holder() {
        let jobs = Jobs::new();
        let holder = jobs
            .start("holder", |_lease| async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Output::ok("held")
            })
            .await;
        tokio::time::sleep(Duration::from_millis(20)).await;

        let queued = jobs.start("queued", instant()).await;
        jobs.cancel(Some(queued)).await;

        let status = tokio::time::timeout(Duration::from_millis(500), jobs.wait(Some(queued), Duration::from_secs(5)))
            .await
            .expect("a cancelled queue wakes at once, not when the holder finishes");
        let Waited::Finished(status) = status else {
            panic!("a cancelled job finishes: {status:?}");
        };

        let finished = status.done().expect("it finished");
        assert_eq!(finished.report.as_ref().map(|report| report.stop), Some(Stop::Preempted));
        assert!(!finished.output.text.contains("held"));
        jobs.cancel(Some(holder)).await;
    }

    #[tokio::test]
    async fn a_finished_job_is_still_readable_after_another_starts() {
        let jobs = Jobs::new();
        let first = jobs.start("first", instant()).await;
        assert!(matches!(jobs.wait(Some(first), Duration::from_secs(2)).await, Waited::Finished(_)));

        let second = jobs.start("second", instant()).await;
        assert!(matches!(jobs.wait(Some(second), Duration::from_secs(2)).await, Waited::Finished(_)));

        assert!(
            jobs.get(first).await.is_some_and(|status| status.done().is_some()),
            "a model that starts two motions can still read the first one's report"
        );
    }

    #[tokio::test]
    async fn a_cancelled_job_does_not_become_somebody_elses_answer() {
        let jobs = Jobs::new();
        let id = jobs
            .start("cancelled", |lease| async move {
                while !lease.cancelled() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Output::motion(false, "preempted".to_owned()).with_report(Report::idle(Stop::Preempted))
            })
            .await;
        jobs.cancel(Some(id)).await;
        assert!(
            matches!(jobs.wait(Some(id), Duration::from_secs(2)).await, Waited::Finished(_)),
            "an explicit ask still answers"
        );

        let next = jobs.wait(None, Duration::from_millis(150)).await;
        assert!(matches!(next, Waited::Nothing), "{next:?}");

        let asked = jobs.wait(Some(id), Duration::from_millis(50)).await;
        assert!(matches!(asked, Waited::Finished(_)), "{asked:?}");
    }

    #[tokio::test]
    async fn pruning_keeps_recent_results() {
        let jobs = Jobs::new();
        for _ in 0..3 {
            let id = jobs.start("short", instant()).await;
            assert!(matches!(jobs.wait(Some(id), Duration::from_secs(2)).await, Waited::Finished(_)));
        }
        jobs.prune().await;
        assert_eq!(jobs.inner.entries.lock().await.len(), 3);
    }
}
