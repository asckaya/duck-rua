use std::time::Duration;

use agentd_core::motion::{self, Law, Limits, Target};
use agentd_core::{DuckOptions, Stop};
use agentd_test_support::{FakeOptions, spawn, spawn_with};
use duck_ipc_proto::MoveParams;

#[tokio::test]
async fn a_goto_reaches_the_target() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;

    let report = motion::run(&duck, Target::point(1.0, 0.0), Limits::default(), Law::default(), &lease).await;

    assert_eq!(
        report.stop,
        Stop::Reached,
        "expected to arrive; got {:?} after {} ms ({} samples)",
        report.stop,
        report.elapsed_ms,
        report.samples
    );
    assert!(report.err_m < Limits::default().tolerance_m, "arrived but off by {:.3} m", report.err_m);

    let (position, _) = control.pose();
    assert!((position[0] - 1.0).abs() < 0.06, "the fake moved to x={:.3}, not 1.0", position[0]);
    assert!((position[2] - 0.12).abs() < 1e-9, "the trunk height moved to {:.3}", position[2]);
}

#[tokio::test]
async fn a_dead_duck_is_not_driven() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions { fallen: true, ..FakeOptions::default() }).await;

    let report = motion::run(&duck, Target::point(1.0, 0.0), Limits::default(), Law::default(), &lease).await;

    assert_eq!(report.stop, Stop::Fallen);
    let applied = control.applied();
    assert_eq!((applied.vx, applied.vy, applied.vyaw), (0.0, 0.0, 0.0), "a fallen duck was commanded");
    let (position, _) = control.pose();
    assert!(position[0].abs() < 1e-9, "it moved anyway");
}

#[tokio::test]
async fn an_unhomed_duck_refuses_to_walk() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, _control) = spawn(FakeOptions { homed: false, ..FakeOptions::default() }).await;

    let report = motion::run(&duck, Target::point(0.5, 0.0), Limits::default(), Law::default(), &lease).await;

    assert_eq!(report.stop, Stop::NotHomed);
}

#[tokio::test]
async fn a_pad_in_someone_elses_hands_takes_priority() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    control.pad_takeover(true);

    tokio::time::sleep(Duration::from_millis(120)).await;

    let report = motion::run(&duck, Target::point(1.0, 0.0), Limits::default(), Law::default(), &lease).await;

    assert_eq!(report.stop, Stop::Yielded);
}

#[tokio::test]
async fn the_pad_giving_it_back_is_not_an_invitation() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let guard = agentd_core::Guard { pad_handback: Duration::from_millis(400), ..Default::default() };
    let (duck, control) = spawn_with(FakeOptions::default(), DuckOptions { guard, ..DuckOptions::default() }).await;

    control.pad_takeover(true);
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        motion::run(&duck, Target::point(0.5, 0.0), Limits::default(), Law::default(), &lease,).await.stop,
        Stop::Yielded,
        "the pad is driving; we must not"
    );

    control.pad_takeover(false);
    tokio::time::sleep(Duration::from_millis(520)).await;
    let report = motion::run(&duck, Target::point(0.5, 0.0), Limits::default(), Law::default(), &lease).await;
    assert_eq!(report.stop, Stop::Yielded, "past the deadman, still inside the handback: nobody has taken over yet");

    tokio::time::sleep(guard.pad_handback).await;
    let report = motion::run(&duck, Target::point(0.5, 0.0), Limits::default(), Law::default(), &lease).await;
    assert_eq!(report.stop, Stop::Reached, "after the handback: {:?}", report);
}

#[tokio::test]
async fn a_moving_duck_stops_when_it_falls() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;

    let faller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        control.set_fallen(true);
    });

    let report = motion::run(
        &duck,
        Target::point(6.0, 0.0),
        Limits { timeout: Duration::from_secs(5), ..Limits::default() },
        Law::default(),
        &lease,
    )
    .await;
    faller.await.expect("the fall task");

    assert_eq!(report.stop, Stop::Fallen, "should stop the tick after the fall");
    assert!(report.travelled_m > 0.0, "it should have been walking first");
}

#[tokio::test]
async fn a_low_pack_stops_the_walk() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions {
        pack_volts: 6.5, // below the 6.9 V floor
        ..FakeOptions::default()
    })
    .await;
    control.set_pack_volts(6.5);

    tokio::time::sleep(Duration::from_millis(150)).await;

    let report = motion::run(&duck, Target::point(1.0, 0.0), Limits::default(), Law::default(), &lease).await;

    assert_eq!(report.stop, Stop::LowBattery);
}

#[tokio::test]
async fn a_rising_duck_is_waited_for_rather_than_refused() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let guard = agentd_core::Guard { homing_grace: Duration::from_secs(2), ..Default::default() };
    let (duck, control) = spawn_with(FakeOptions::default(), DuckOptions { guard, ..DuckOptions::default() }).await;

    control.set_homed(false);
    let standing = control.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        standing.set_homed(true);
    });

    let report =
        motion::move_for(&duck, MoveParams { vx: 0.15, ..MoveParams::default() }, Duration::from_millis(400), &lease)
            .await;

    assert_eq!(report.stop, Stop::Reached, "{report:?}");
    assert!(report.travelled_m > 0.02, "it should have walked after standing up, not just waited: {report:?}");
    assert!(report.elapsed_ms >= 600, "{report:?}");
}

#[tokio::test]
async fn a_duck_that_never_stands_is_told_so_instead_of_hanging() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let guard = agentd_core::Guard { homing_grace: Duration::from_millis(300), ..Default::default() };
    let (duck, control) = spawn_with(FakeOptions::default(), DuckOptions { guard, ..DuckOptions::default() }).await;

    control.set_homed(false);
    let report =
        motion::move_for(&duck, MoveParams { vx: 0.15, ..MoveParams::default() }, Duration::from_millis(400), &lease)
            .await;

    assert_eq!(report.stop, Stop::NotHomed, "{report:?}");
    let applied = control.applied();
    assert_eq!((applied.vx, applied.vy, applied.vyaw), (0.0, 0.0, 0.0), "and it sent nothing");
}

#[tokio::test]
async fn another_client_holding_the_wheels_is_not_interrupted() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = agentd_test_support::spawn(FakeOptions::default()).await;
    control.drive_from(Some("autod"));

    let report = agentd_core::motion::run(
        &duck,
        agentd_core::motion::Target::point(0.5, 0.0),
        agentd_core::motion::Limits::default(),
        agentd_core::motion::Law::default(),
        &lease,
    )
    .await;

    assert_eq!(report.stop, agentd_core::guard::Stop::Taken, "{report:?}");
    assert_eq!(duck.state().expect("a frame").movement.source.as_deref(), Some("autod"));
    assert_eq!(control.applied(), duck_ipc_proto::MoveParams::default());
    assert_eq!(control.pose().0[0], 0.0, "the duck moved under our command");

    control.drive_from(None);
    control.drive_from(Some("autod"));
    control.drive_from(None);
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let after = agentd_core::motion::run(
        &duck,
        agentd_core::motion::Target::point(0.2, 0.0),
        agentd_core::motion::Limits::default(),
        agentd_core::motion::Law::default(),
        &lease,
    )
    .await;
    assert_eq!(after.stop, agentd_core::guard::Stop::Reached, "{after:?}");
}

#[tokio::test]
async fn a_duck_on_its_own_program_is_left_alone() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let options = FakeOptions { autonomous: true, ..FakeOptions::default() };
    let (duck, control) = agentd_test_support::spawn(options).await;

    let report = agentd_core::motion::run(
        &duck,
        agentd_core::motion::Target::point(0.5, 0.0),
        agentd_core::motion::Limits::default(),
        agentd_core::motion::Law::default(),
        &lease,
    )
    .await;

    assert_eq!(report.stop, agentd_core::guard::Stop::Taken, "{report:?}");
    assert_eq!(report.samples, 1, "it spent frames trying anyway");
    assert_eq!(control.pose().0[0], 0.0);

    control.set_autonomous(false);
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        duck.state_rx().wait_for(|state| state.as_ref().is_some_and(|state| !state.autonomous)),
    )
    .await
    .expect("a frame without autonomous")
    .expect("the pump is alive");
    let after = agentd_core::motion::run(
        &duck,
        agentd_core::motion::Target::point(0.2, 0.0),
        agentd_core::motion::Limits::default(),
        agentd_core::motion::Law::default(),
        &lease,
    )
    .await;
    assert_eq!(after.stop, agentd_core::guard::Stop::Reached, "{after:?}");
}

#[tokio::test]
async fn a_silent_link_is_not_a_still_duck() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    control.silence(true);

    let report = motion::run(
        &duck,
        Target::point(1.0, 0.0),
        Limits { timeout: Duration::from_secs(5), ..Limits::default() },
        Law::default(),
        &lease,
    )
    .await;

    assert_eq!(
        report.stop,
        Stop::NoTelemetry,
        "expected no_telemetry; got {:?} after {} ms",
        report.stop,
        report.elapsed_ms
    );
}

#[tokio::test]
async fn a_short_hop_is_never_requested_below_the_gait_floor() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    let law = Law::default();
    control.start_recording();

    let report = motion::run(
        &duck,
        Target::point(0.3, 0.0),
        Limits { timeout: Duration::from_secs(6), ..Limits::default() },
        law,
        &lease,
    )
    .await;
    assert_eq!(report.stop, Stop::Reached, "{:?}", report.stop);

    let asked = control.requests();
    assert!(!asked.is_empty(), "the loop never commanded anything");
    let slowest = asked.iter().map(|cmd| cmd.vx.abs()).filter(|vx| *vx > 0.0).fold(f64::INFINITY, f64::min);
    let fastest = asked.iter().map(|cmd| cmd.vx.abs()).fold(0.0, f64::max);
    assert!(
        slowest >= law.min_vx - 1e-9,
        "asked for {slowest:.3} m/s, below the {:.3} the gait needs to move at all",
        law.min_vx
    );
    assert!(fastest <= law.max_vx + 1e-9, "asked for {fastest:.3} m/s, above the {:.3} ceiling", law.max_vx);
}

#[tokio::test]
async fn nothing_is_sent_to_a_duck_somebody_else_drives() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    control.drive_from(Some("autod"));

    let report = motion::run(&duck, Target::point(1.0, 0.0), Limits::default(), Law::default(), &lease).await;

    assert_eq!(report.stop, Stop::Taken);
    let state = duck.state().expect("a frame");
    assert_eq!(state.movement.source.as_deref(), Some("autod"), "the slot must still belong to whoever held it");
    assert_eq!(state.movement.requested, [0.0, 0.0, 0.0], "and nothing of ours may be in it");
}

#[tokio::test]
async fn a_gait_with_a_dead_band_punishes_a_law_that_forgets_it() {
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let options = FakeOptions { gait_floor: Some(0.2), ..FakeOptions::default() };
    let (duck, control) = spawn(options).await;

    let crawl =
        motion::move_for(&duck, MoveParams { vx: 0.1, vy: 0.0, vyaw: 0.0 }, Duration::from_secs(1), &lease).await;
    let (position, _) = control.pose();
    assert!(position[0].abs() < 1e-6, "a request under the floor moved the duck {:.3} m", position[0]);
    assert_eq!(report_of(&crawl), "stalled");
    assert!(
        matches!(crawl.executed, agentd_core::motion::Executed::Some),
        "commands were sent; only the legs did nothing: {:?}",
        crawl
    );

    let report = motion::run(
        &duck,
        Target::point(0.3, 0.0),
        Limits { timeout: Duration::from_secs(6), ..Limits::default() },
        Law::default(),
        &lease,
    )
    .await;
    let (position, _) = control.pose();
    assert!(
        position[0] > 0.2,
        "the law did not walk past the dead band: x = {:.3} after {:?}",
        position[0],
        report.stop
    );
}

fn report_of(report: &motion::Report) -> &'static str {
    report.stop.as_str()
}
