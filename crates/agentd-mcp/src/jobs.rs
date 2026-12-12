//! Jobs: motions that outlive the call which started them.
//!
//! A motion takes seconds and a model turn takes less. A tool call that BLOCKS on the motion stops
//! the conversation while the duck walks, and leaves a person holding the pad with nothing to do.
//! So a motion returns a handle, and `wait` is a separate call that can be given a shorter budget
//! than the motion itself.
//!
//! Two rules:
//!
//! - one duck, one lease: a job that cannot have the wheels is *queued*, and says so;
//! - cancelling is not refusing: `cancel` ends a job through the same token the motion already
//!   checks, so it stops on its next tick and reports `preempted`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use agentd_core::{Lease, Report, Resource, Stop};
use tokio::sync::{Mutex, Notify, watch};
use tokio_util::sync::CancellationToken;

use crate::tools::Output;

pub type JobId = u64;

/// How many jobs the table remembers before the oldest finished ones are forgotten.
const MAX_JOBS: usize = 64;

/// What a job produced.
#[derive(Debug, Clone)]
pub struct Finished {
    /// The motion's own report, when the job ended a motion rather than a look-around.
    pub report: Option<Report>,
    /// What the caller should read.
    pub output: Output,
}

#[derive(Debug, Clone)]
pub enum JobState {
    /// Started, waiting for the wheels.
    Queued,
    /// Has the wheels.
    Running,
    /// Finished.
    Done(Finished),
}

/// What a wait found.
#[derive(Debug, Clone)]
pub enum Waited {
    /// It is over. The status carries the report.
    Finished(JobStatus),
    /// It exists and is still queued or running.
    Pending(JobStatus),
    /// Nothing finished within the budget, and no id was asked for.
    Nothing,
    /// No such job: mistyped, or old enough to have been pruned.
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
    /// The order this job finished in, so `wait` with no id can hand them out in turn instead of
    /// answering with the same finished job forever.
    finished: Option<u64>,
}

/// The job table, and the one resource every motion in this process shares.
#[derive(Debug, Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    next: AtomicU64,
    /// Bumped for every job that finishes, and read to remember which ones were handed out.
    finished: AtomicU64,
    /// The highest finish order already collected by a `wait` with no id.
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

    /// Start a job and hand back its id immediately.
    ///
    /// `run` gets the lease once the job has the wheels, so the closure never thinks about
    /// queuing. A job cancelled while still queued never runs and finishes `preempted` with
    /// `executed: none`.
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
                let output =
                    Output::motion(false, format!("job {id}: cancelled before it started"));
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

    /// Whether this job is still in the table.
    ///
    /// Separate from [`Jobs::get`] because a caller that only wants to know whether the entry
    /// survived should not pay for a clone of the output it carries — an image-bearing job is
    /// tens of kilobytes, and `settle` asks this question every time it collects a motion.
    pub async fn contains(&self, id: JobId) -> bool {
        self.inner.entries.lock().await.contains_key(&id)
    }

    pub async fn get(&self, id: JobId) -> Option<JobStatus> {
        let entries = self.inner.entries.lock().await;
        entries.get(&id).map(|entry| status_of(id, entry))
    }

    /// Wait for `id`, or for any job when `id` is `None`, up to `budget`.
    ///
    /// The three answers are deliberately different: a job that finished (whatever it says), a
    /// job that is still queued or running, and an id this table has never heard of. Collapsing
    /// the last two told a model to spend its remaining steps waiting for a job that was pruned
    /// or mistyped.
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
                // `wait_for` registers before it looks, so a job that finishes between the check
                // above and this await still wakes us. `notify_waiters` keeps no permit.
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

    /// Cancel one job, or every job when `id` is `None`.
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

    /// Forget finished jobs, so a long-lived panel does not accumulate reports.
    /// Drop the oldest finished jobs once the table gets long.
    ///
    /// Recent results have to survive: a model that starts one motion, starts another, and only
    /// then asks for the first one's report would otherwise be told its job does not exist.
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
        entries
            .values()
            .any(|entry| !matches!(*entry.status.borrow(), JobState::Done(_)))
    }
}

async fn finish(
    inner: &Arc<Inner>,
    id: JobId,
    tx: watch::Sender<JobState>,
    report: Option<Report>,
    output: Output,
) {
    let _ = tx.send(JobState::Done(Finished { report, output }));
    let order = inner.finished.fetch_add(1, Ordering::AcqRel) + 1;
    // A job somebody cancelled is finished, and nobody is waiting for its obituary: `wait` with
    // no id would otherwise hand the *next* caller the report of a motion they already gave up
    // on, out of another turn. It stays readable by id and stays in `list`, which is where a
    // person looks for it.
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

/// Whether this entry already has its answer.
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

        let status = tokio::time::timeout(
            Duration::from_millis(500),
            jobs.wait(Some(queued), Duration::from_secs(5)),
        )
        .await
        .expect("a cancelled queue wakes at once, not when the holder finishes");
        let Waited::Finished(status) = status else {
            panic!("a cancelled job finishes: {status:?}");
        };

        let finished = status.done().expect("it finished");
        assert_eq!(
            finished.report.as_ref().map(|report| report.stop),
            Some(Stop::Preempted)
        );
        assert!(!finished.output.text.contains("held"));
        jobs.cancel(Some(holder)).await;
    }

    #[tokio::test]
    async fn a_finished_job_is_still_readable_after_another_starts() {
        let jobs = Jobs::new();
        let first = jobs.start("first", instant()).await;
        assert!(matches!(
            jobs.wait(Some(first), Duration::from_secs(2)).await,
            Waited::Finished(_)
        ));

        let second = jobs.start("second", instant()).await;
        assert!(matches!(
            jobs.wait(Some(second), Duration::from_secs(2)).await,
            Waited::Finished(_)
        ));

        assert!(
            jobs.get(first)
                .await
                .is_some_and(|status| status.done().is_some()),
            "a model that starts two motions can still read the first one's report"
        );
    }

    #[tokio::test]
    async fn a_cancelled_job_does_not_become_somebody_elses_answer() {
        let jobs = Jobs::new();
        let id = jobs
            .start("cancelled", |lease| async move {
                // Stands in for a motion that noticed the token and parked.
                while !lease.cancelled() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Output::motion(false, "preempted".to_owned())
                    .with_report(Report::idle(Stop::Preempted))
            })
            .await;
        jobs.cancel(Some(id)).await;
        assert!(
            matches!(
                jobs.wait(Some(id), Duration::from_secs(2)).await,
                Waited::Finished(_)
            ),
            "an explicit ask still answers"
        );

        // Nothing else is finished, so a `wait` with no id must time out rather than hand back
        // the report of a motion the caller already gave up on.
        let next = jobs.wait(None, Duration::from_millis(150)).await;
        assert!(matches!(next, Waited::Nothing), "{next:?}");

        // …while an explicit ask still answers.
        let asked = jobs.wait(Some(id), Duration::from_millis(50)).await;
        assert!(matches!(asked, Waited::Finished(_)), "{asked:?}");
    }

    #[tokio::test]
    async fn pruning_keeps_recent_results() {
        let jobs = Jobs::new();
        for _ in 0..3 {
            let id = jobs.start("short", instant()).await;
            assert!(matches!(
                jobs.wait(Some(id), Duration::from_secs(2)).await,
                Waited::Finished(_)
            ));
        }
        jobs.prune().await;
        // Pruning keeps everything that finished recently; the table is the memory of that.
        assert_eq!(jobs.inner.entries.lock().await.len(), 3);
    }
}
