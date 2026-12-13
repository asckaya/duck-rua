use std::time::{Duration, Instant};

use duck_ipc_proto::MoveParams;

use super::track::{Track, halt, park, translating};
use super::{Law, Limits, Report, TICK, Target, WARMUP, body_offset, budget, wrap};
use crate::duck::Duck;
use crate::guard::Stop;
use crate::lease::Lease;

pub async fn run(duck: &Duck, target: Target, limits: Limits, law: Law, lease: &Lease) -> Report {
    let mut track = Track::new();
    let stale = duck.guard().telemetry_stale;
    let mut last_err_m = 0.0;
    let mut last_err_yaw = 0.0;

    let grace = duck.guard().homing_grace;
    let mut rising: Option<Instant> = None;

    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        ticker.tick().await;

        if lease.cancelled() {
            let confirmed = halt(duck);
            return track.finish(Stop::Preempted, last_err_m, last_err_yaw, confirmed);
        }

        if track.started.elapsed() > limits.timeout {
            let confirmed = halt(duck);
            return track.finish(Stop::Timeout, last_err_m, last_err_yaw, confirmed);
        }

        let Some(state) = duck.state() else {
            if track.started.elapsed() > stale {
                let confirmed = halt(duck);
                return track.finish(Stop::NoTelemetry, last_err_m, last_err_yaw, confirmed);
            }
            continue;
        };

        if !track.observe(&state, stale) {
            let confirmed = halt(duck);
            return track.finish(Stop::NoTelemetry, last_err_m, last_err_yaw, confirmed);
        }

        let (x, y, yaw) = (state.odom.position[0], state.odom.position[1], state.odom.yaw);
        let (dx, dy) = match (target.x, target.y) {
            (Some(tx), Some(ty)) => (tx - x, ty - y),
            _ => (0.0, 0.0),
        };
        let dist = dx.hypot(dy);

        let heading_error = if dist > limits.tolerance_m {
            let bearing = dy.atan2(dx);
            wrap(bearing - yaw)
        } else {
            match target.yaw {
                Some(want) => wrap(want - yaw),
                None => 0.0,
            }
        };

        last_err_m = if target.x.is_some() { dist } else { 0.0 };
        last_err_yaw = heading_error;

        let arrived = dist <= limits.tolerance_m;
        let aligned = target.yaw.is_none() || heading_error.abs() <= limits.tolerance_yaw_rad;
        if arrived && aligned {
            let confirmed = halt(duck);
            return track.finish(Stop::Reached, last_err_m, last_err_yaw, confirmed);
        }

        let mut cmd = law.twist(dx, dy, heading_error, yaw, limits.tolerance_m);
        if arrived {
            cmd.vx = 0.0;
            cmd.vy = 0.0;
        }
        let err = if target.x.is_some() { Some(dist) } else { None };

        if let Some(reason) = duck.guard().check(&duck.facts_for(&state, None), cmd) {
            if matches!(reason, Stop::NotHomed | Stop::Unknown) {
                let since = *rising.get_or_insert_with(Instant::now);
                if since.elapsed() < grace {
                    track.postpone(TICK);
                    continue;
                }
            }
            let confirmed = park(duck, reason);
            return track.finish(reason, last_err_m, last_err_yaw, confirmed);
        }
        rising = None;

        if let Err(error) = duck.move_by(cmd) {
            tracing::debug!(target: "agentd::motion", %error, "twist not delivered");
            let confirmed = halt(duck);
            return track.finish(Stop::NoTelemetry, last_err_m, last_err_yaw, confirmed);
        }
        if cmd.vx != 0.0 || cmd.vy != 0.0 || cmd.vyaw != 0.0 {
            track.commanded += 1;
        }

        let fresh = track.fresh(state.t_ns);
        if let Some(reason) = track.progress(err, translating(&cmd), fresh) {
            let confirmed = halt(duck);
            return track.finish(reason, last_err_m, last_err_yaw, confirmed);
        }
    }
}

pub async fn goto(duck: &Duck, x: f64, y: f64, yaw: Option<f64>, seconds: f64, law: Law, lease: &Lease) -> Report {
    run(
        duck,
        Target { x: Some(x), y: Some(y), yaw },
        Limits { timeout: budget(seconds), ..Limits::default() },
        law,
        lease,
    )
    .await
}

pub async fn step(duck: &Duck, forward: f64, left: f64, turn: f64, seconds: f64, law: Law, lease: &Lease) -> Report {
    let Some(state) = duck.state() else {
        return Track::new().finish(Stop::NoTelemetry, 0.0, 0.0, false);
    };
    let heading = wrap(state.odom.yaw + turn);
    let (dx, dy) = body_offset(heading, forward, left);
    run(
        duck,
        Target { x: Some(state.odom.position[0] + dx), y: Some(state.odom.position[1] + dy), yaw: Some(heading) },
        Limits { timeout: budget(seconds), ..Limits::default() },
        law,
        lease,
    )
    .await
}

pub async fn move_for(duck: &Duck, cmd: MoveParams, duration: Duration, lease: &Lease) -> Report {
    let asked = (cmd.vx.hypot(cmd.vy) * duration.as_secs_f64()).abs();
    drive_loop(duck, duration, asked, |_| cmd, lease).await
}

pub async fn drive_schedule(duck: &Duck, segments: &[(MoveParams, Duration)], lease: &Lease) -> Report {
    let mut ends = Vec::with_capacity(segments.len());
    let mut elapsed = Duration::ZERO;
    let mut asked = 0.0;
    for (cmd, duration) in segments {
        elapsed += *duration;
        asked += (cmd.vx.hypot(cmd.vy) * duration.as_secs_f64()).abs();
        ends.push((elapsed, *cmd));
    }
    let total = elapsed;
    drive_loop(
        duck,
        total,
        asked,
        move |now| ends.iter().find(|(end, _)| now < *end).map(|(_, cmd)| *cmd).unwrap_or(MoveParams::default()),
        lease,
    )
    .await
}

async fn drive_loop<F>(duck: &Duck, duration: Duration, asked: f64, cmd_at: F, lease: &Lease) -> Report
where
    F: Fn(Duration) -> MoveParams,
{
    let mut track = Track::new();
    let stale = duck.guard().telemetry_stale;
    let grace = duck.guard().homing_grace;
    let mut rising: Option<Instant> = None;

    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    while track.started.elapsed() < duration {
        ticker.tick().await;

        if lease.cancelled() {
            duck.forget();
            return track.finish(Stop::Preempted, 0.0, 0.0, false);
        }

        let Some(state) = duck.state() else {
            if track.started.elapsed() > stale {
                let confirmed = halt(duck);
                return track.finish(Stop::NoTelemetry, 0.0, 0.0, confirmed);
            }
            continue;
        };
        if !track.observe(&state, stale) {
            let confirmed = halt(duck);
            return track.finish(Stop::NoTelemetry, 0.0, 0.0, confirmed);
        }

        let cmd = cmd_at(track.started.elapsed());
        if let Some(reason) = duck.guard().check(&duck.facts_for(&state, None), cmd) {
            if matches!(reason, Stop::NotHomed | Stop::Unknown) {
                let since = *rising.get_or_insert_with(Instant::now);
                if since.elapsed() < grace {
                    track.postpone(TICK);
                    continue;
                }
            }
            let confirmed = park(duck, reason);
            return track.finish(reason, 0.0, 0.0, confirmed);
        }
        rising = None;

        if duck.move_by(cmd).is_err() {
            let confirmed = halt(duck);
            return track.finish(Stop::NoTelemetry, 0.0, 0.0, confirmed);
        }
        if cmd.vx != 0.0 || cmd.vy != 0.0 || cmd.vyaw != 0.0 {
            track.commanded += 1;
        }

        let fresh = track.fresh(state.t_ns);
        let establishing = track.started.elapsed() < WARMUP;
        if !establishing && let Some(reason) = track.progress(Some(track.yardstick()), translating(&cmd), fresh) {
            let confirmed = halt(duck);
            return track.finish(reason, 0.0, 0.0, confirmed);
        }
    }

    let confirmed = halt(duck);
    if asked > 0.05 && track.travelled < 0.3 * asked {
        return track.finish(Stop::Stalled, 0.0, 0.0, confirmed);
    }
    track.finish(Stop::Reached, 0.0, 0.0, confirmed)
}
