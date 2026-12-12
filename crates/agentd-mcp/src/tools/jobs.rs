use agentd_core::motion;

use super::{CancelArgs, Output, Tools, WaitArgs};
use crate::jobs::{JobState, Waited};

/// How long `wait` holds on for when the caller did not say.
pub(crate) const WAIT_DEFAULT_S: f64 = 300.0;

impl Tools {
    /// Collect a finished motion, or say that it is still working.
    pub async fn wait(&self, args: WaitArgs) -> Output {
        let budget = motion::budget(args.timeout_s.unwrap_or(20.0));
        let seconds = budget.as_secs_f64();
        match self.jobs.wait(args.job, budget).await {
            Waited::Finished(status) => match status.state {
                // Moved, not cloned: `wait` already handed us the only copy that matters.
                JobState::Done(finished) => {
                    let mut output = finished.output;
                    if let Some(report) = finished.report {
                        output = output.with_report(report);
                    }
                    output
                }
                _ => Output::ok(format!("job {} finished without a result", status.id)),
            },
            Waited::Pending(status) => match status.state {
                JobState::Queued => Output::ok(format!(
                    "job {} is queued: another motion has the wheels. it has waited {:.1} s",
                    status.id,
                    status.elapsed_ms as f64 / 1000.0
                )),
                _ => Output::ok(format!(
                    "job {} is still running ({:.1} s). wait again or cancel it",
                    status.id,
                    status.elapsed_ms as f64 / 1000.0
                )),
            },
            // An id we have never seen will never finish, and telling a model to wait longer
            // for it is telling it to spend its remaining steps on nothing.
            Waited::Missing => match args.job {
                Some(job) => Output::fail(format!(
                    "no job {job} on this duck: it remembers the last few, and ids that were \
                     pruned or never existed are not coming back"
                )),
                None => Output::ok("no jobs at all: nothing has been started this session"),
            },
            Waited::Nothing => match args.job {
                Some(job) => Output::ok(format!("job {job} did not finish within {seconds:.0} s")),
                None => Output::ok(format!("no job finished within {seconds:.0} s")),
            },
        }
    }

    /// Cancel a motion. `cancel` with no job cancels every one and stops the duck.
    pub async fn cancel(&self, args: CancelArgs) -> Output {
        let what = match args.job {
            Some(job) => format!("job {job}"),
            None => "every job".to_owned(),
        };
        self.jobs.cancel(args.job).await;
        // Cancelling one job must not stop a different one that is still walking: a queued job
        // has no twist of its own, and stopping the holder on its behalf would be a surprise.
        if args.job.is_some() {
            return Output::ok(format!("cancelled {what}"));
        }
        match self.duck.stop() {
            Ok(()) => Output::ok(format!("cancelled {what}; the duck is stopped")),
            Err(error) => Output::fail(format!("cancelled {what}, but the stop failed: {error}")),
        }
    }

    /// Stop now. Deliberately not behind the agent loop: the one verb that must never wait.
    ///
    /// Cancels every job first, so a motion that is mid-tick cannot re-assert its twist after the
    /// stop: the lease is cancelled, the stop is sent, and both are true before this returns.
    pub async fn stop(&self) -> Output {
        self.jobs.cancel(None).await;
        match self.duck.stop() {
            Ok(()) => Output::ok("stopped"),
            Err(error) => Output::fail(format!("could not stop: {error}")),
        }
    }
}
