//! Level-1 acceptance: the skills close the loop against a fake daemon.
//!
//! What these prove: framing, the handshake, the 20 Hz command rate against a 500 ms deadman,
//! guard ordering, and that `goto` actually terminates instead of wandering. What they cannot
//! prove: that the duck walks straight. A unicycle converges under any controller — that is a
//! property of the model, not of the code. Level 2 (`robotd --sim` + MuJoCo) is where walking
//! gets its evidence, and no amount of green here substitutes for it.

use std::time::Duration;

use agentd_core::motion::{self, Law, Limits, Target};
use agentd_core::{DuckOptions, Stop};
use agentd_test_support::{FakeOptions, spawn, spawn_with};
use duck_ipc_proto::MoveParams;

#[tokio::test]
async fn a_goto_reaches_the_target() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;

    let report = motion::run(
        &duck,
        Target::point(1.0, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;

    assert_eq!(
        report.stop,
        Stop::Reached,
        "expected to arrive; got {:?} after {} ms ({} samples)",
        report.stop,
        report.elapsed_ms,
        report.samples
    );
    assert!(
        report.err_m < Limits::default().tolerance_m,
        "arrived but off by {:.3} m",
        report.err_m
    );

    // The world, not the controller's own bookkeeping. A loop that reports success from its
    // own state estimate while the duck stands still is the classic closed-loop lie.
    let (position, _) = control.pose();
    assert!(
        (position[0] - 1.0).abs() < 0.06,
        "the fake moved to x={:.3}, not 1.0",
        position[0]
    );
    // z is trunk height, not altitude: a walk must not change it.
    assert!(
        (position[2] - 0.12).abs() < 1e-9,
        "the trunk height moved to {:.3}",
        position[2]
    );
}

#[tokio::test]
async fn a_dead_duck_is_not_driven() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions {
        fallen: true,
        ..FakeOptions::default()
    })
    .await;

    let report = motion::run(
        &duck,
        Target::point(1.0, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;

    assert_eq!(report.stop, Stop::Fallen);
    // Not "zero samples" — the loop legitimately reads one state frame before the gate
    // refuses. The claim is that the robot was never *commanded*.
    let applied = control.applied();
    assert_eq!(
        (applied.vx, applied.vy, applied.vyaw),
        (0.0, 0.0, 0.0),
        "a fallen duck was commanded"
    );
    let (position, _) = control.pose();
    assert!(position[0].abs() < 1e-9, "it moved anyway");
}

#[tokio::test]
async fn an_unhomed_duck_refuses_to_walk() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, _control) = spawn(FakeOptions {
        homed: false,
        ..FakeOptions::default()
    })
    .await;

    let report = motion::run(
        &duck,
        Target::point(0.5, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;

    assert_eq!(report.stop, Stop::NotHomed);
}

#[tokio::test]
async fn a_pad_in_someone_elses_hands_takes_priority() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    control.pad_takeover(true);

    // The fake keeps sending the pad's own twist at 50 Hz, so there is a live source and no
    // deadman: exactly the state where `agentd` must say nothing at all.
    tokio::time::sleep(Duration::from_millis(120)).await;

    let report = motion::run(
        &duck,
        Target::point(1.0, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;

    assert_eq!(report.stop, Stop::Yielded);
}

#[tokio::test]
async fn the_pad_giving_it_back_is_not_an_invitation() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    // The handback is two clients and one fact (`docs/design/autonomous.md` §3): `padd`
    // disengages by sending one zero twist and going quiet, `autod` takes the robot back a second
    // after that twist goes stale. In between, nobody owns the slot. Taking it there would put us
    // in the middle of somebody else's handshake.
    // A quarter of the real 1.5 s. The arithmetic is what matters, not the constant: the fake's
    // deadman is 500 ms, so the pad's slot stays fresh that long after it lets go, and the
    // handback only starts to matter once it has expired.
    let guard = agentd_core::Guard {
        pad_handback: Duration::from_millis(400),
        ..Default::default()
    };
    let (duck, control) = spawn_with(
        FakeOptions::default(),
        DuckOptions {
            guard,
            ..DuckOptions::default()
        },
    )
    .await;

    control.pad_takeover(true);
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        motion::run(
            &duck,
            Target::point(0.5, 0.0),
            Limits::default(),
            Law::default(),
            &lease,
        )
        .await
        .stop,
        Stop::Yielded,
        "the pad is driving; we must not"
    );

    // The pad lets go. Its last twist stays fresh for the deadman (500 ms), so `pad_holding` is
    // still true through that — and the handback is what keeps saying no afterwards.
    control.pad_takeover(false);
    tokio::time::sleep(Duration::from_millis(520)).await;
    let report = motion::run(
        &duck,
        Target::point(0.5, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;
    assert_eq!(
        report.stop,
        Stop::Yielded,
        "past the deadman, still inside the handback: nobody has taken over yet"
    );

    // And once it has passed, the slot is ours again.
    tokio::time::sleep(guard.pad_handback).await;
    let report = motion::run(
        &duck,
        Target::point(0.5, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;
    assert_eq!(
        report.stop,
        Stop::Reached,
        "after the handback: {:?}",
        report
    );
}

#[tokio::test]
async fn a_moving_duck_stops_when_it_falls() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;

    // Far enough that it cannot arrive before it falls.
    let faller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        control.set_fallen(true);
    });

    let report = motion::run(
        &duck,
        Target::point(6.0, 0.0),
        Limits {
            timeout: Duration::from_secs(5),
            ..Limits::default()
        },
        Law::default(),
        &lease,
    )
    .await;
    faller.await.expect("the fall task");

    assert_eq!(
        report.stop,
        Stop::Fallen,
        "should stop the tick after the fall"
    );
    assert!(
        report.travelled_m > 0.0,
        "it should have been walking first"
    );
}

#[tokio::test]
async fn a_low_pack_stops_the_walk() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions {
        pack_volts: 6.5, // below the 6.9 V floor
        ..FakeOptions::default()
    })
    .await;
    control.set_pack_volts(6.5);

    // The health poll runs every 40 ms in the fake; give it a few.
    tokio::time::sleep(Duration::from_millis(150)).await;

    let report = motion::run(
        &duck,
        Target::point(1.0, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;

    assert_eq!(report.stop, Stop::LowBattery);
}

#[tokio::test]
async fn a_rising_duck_is_waited_for_rather_than_refused() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    // `robotd` says `homed: false` for the couple of seconds a policy takes to lift the trunk. A
    // drive that arrives there is early, not wrong: it waits the rise out and then runs its own
    // full duration instead of losing those seconds to a refusal.
    let guard = agentd_core::Guard {
        homing_grace: Duration::from_secs(2),
        ..Default::default()
    };
    let (duck, control) = spawn_with(
        FakeOptions::default(),
        DuckOptions {
            guard,
            ..DuckOptions::default()
        },
    )
    .await;

    control.set_homed(false);
    let standing = control.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        standing.set_homed(true);
    });

    let report = motion::move_for(
        &duck,
        MoveParams {
            vx: 0.15,
            ..MoveParams::default()
        },
        Duration::from_millis(400),
        &lease,
    )
    .await;

    assert_eq!(report.stop, Stop::Reached, "{report:?}");
    assert!(
        report.travelled_m > 0.02,
        "it should have walked after standing up, not just waited: {report:?}"
    );
    // The wait is not counted as driving: the report's clock still covers it, the duck's did not.
    assert!(report.elapsed_ms >= 600, "{report:?}");
}

#[tokio::test]
async fn a_duck_that_never_stands_is_told_so_instead_of_hanging() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let guard = agentd_core::Guard {
        homing_grace: Duration::from_millis(300),
        ..Default::default()
    };
    let (duck, control) = spawn_with(
        FakeOptions::default(),
        DuckOptions {
            guard,
            ..DuckOptions::default()
        },
    )
    .await;

    control.set_homed(false);
    let report = motion::move_for(
        &duck,
        MoveParams {
            vx: 0.15,
            ..MoveParams::default()
        },
        Duration::from_millis(400),
        &lease,
    )
    .await;

    assert_eq!(report.stop, Stop::NotHomed, "{report:?}");
    let applied = control.applied();
    assert_eq!(
        (applied.vx, applied.vy, applied.vyaw),
        (0.0, 0.0, 0.0),
        "and it sent nothing"
    );
}

/// On the real duck `autod` is a service that may send an intent at any tick, and `robotd` is
/// last-writer-wins. A motion loop that ignores that takes the wheel mid-behaviour and the two
/// send alternating twists at 50 Hz — the duck jerks and neither driver's loop can close.
#[tokio::test]
async fn another_client_holding_the_wheels_is_not_interrupted() {
    // One duck, one lease: the loop refuses to run without it.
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
    // And the thing that would actually do damage: sending `robot.stop` reclaims the slot, so
    // "not interrupting" has to mean not sending it either.
    assert_eq!(
        duck.state().expect("a frame").movement.source.as_deref(),
        Some("autod")
    );
    assert_eq!(control.applied(), duck_ipc_proto::MoveParams::default());
    assert_eq!(control.pose().0[0], 0.0, "the duck moved under our command");

    // The moment `autod` lets go, the wheels are available again.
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

/// A duck switched to its own program is refused before it starts moving, and told why, rather
/// than being fought over for twenty seconds.
#[tokio::test]
async fn a_duck_on_its_own_program_is_left_alone() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let options = FakeOptions {
        autonomous: true,
        ..FakeOptions::default()
    };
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
    // The gate reads the newest frame, not the world: wait for the frame that says so.
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        duck.state_rx()
            .wait_for(|state| state.as_ref().is_some_and(|state| !state.autonomous)),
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

/// A link that stays up and stops delivering is not a duck that is standing still.
///
/// This is the failure the fake could not produce until it learned to go quiet: it answers
/// `robot.health` and `robot.policies` while publishing no frames at all, which is exactly what
/// a daemon wedged on the servo bus looks like from here.
#[tokio::test]
async fn a_silent_link_is_not_a_still_duck() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    control.silence(true);

    let report = motion::run(
        &duck,
        Target::point(1.0, 0.0),
        Limits {
            timeout: Duration::from_secs(5),
            ..Limits::default()
        },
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

/// The dead band the gait has is answered by a floor in the law, not only by a bigger ceiling.
///
/// Asserted on the *requested* twist rather than on the outcome, because the fake plant is a
/// unicycle: it walks for any command, so an outcome test passes with the floor deleted. This is
/// the assertion that would have caught the 20-second-2.5-cm bug in the simulator.
#[tokio::test]
async fn a_short_hop_is_never_requested_below_the_gait_floor() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    let law = Law::default();
    control.start_recording();

    let report = motion::run(
        &duck,
        Target::point(0.3, 0.0),
        Limits {
            timeout: Duration::from_secs(6),
            ..Limits::default()
        },
        law,
        &lease,
    )
    .await;
    assert_eq!(report.stop, Stop::Reached, "{:?}", report.stop);

    let asked = control.requests();
    assert!(!asked.is_empty(), "the loop never commanded anything");
    let slowest = asked
        .iter()
        .map(|cmd| cmd.vx.abs())
        .filter(|vx| *vx > 0.0)
        .fold(f64::INFINITY, f64::min);
    let fastest = asked.iter().map(|cmd| cmd.vx.abs()).fold(0.0, f64::max);
    assert!(
        slowest >= law.min_vx - 1e-9,
        "asked for {slowest:.3} m/s, below the {:.3} the gait needs to move at all",
        law.min_vx
    );
    assert!(
        fastest <= law.max_vx + 1e-9,
        "asked for {fastest:.3} m/s, above the {:.3} ceiling",
        law.max_vx
    );
}

/// A command that runs after someone else has just stopped leaving the slot alone.
#[tokio::test]
async fn nothing_is_sent_to_a_duck_somebody_else_drives() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let (duck, control) = spawn(FakeOptions::default()).await;
    control.drive_from(Some("autod"));

    let report = motion::run(
        &duck,
        Target::point(1.0, 0.0),
        Limits::default(),
        Law::default(),
        &lease,
    )
    .await;

    assert_eq!(report.stop, Stop::Taken);
    let state = duck.state().expect("a frame");
    assert_eq!(
        state.movement.source.as_deref(),
        Some("autod"),
        "the slot must still belong to whoever held it"
    );
    assert_eq!(
        state.movement.requested,
        [0.0, 0.0, 0.0],
        "and nothing of ours may be in it"
    );
}

/// The plant that makes a dead band visible.
///
/// A unicycle walks at whatever it is told, so `goto` reaches every target on L1 while the real
/// duck stands still: the gait has a dead band, and a law that ignores it spends the whole
/// approach inside it. With the floor modelled, a law that forgets it cannot reach anything —
/// which is the regression this test keeps.
#[tokio::test]
async fn a_gait_with_a_dead_band_punishes_a_law_that_forgets_it() {
    // One duck, one lease: the loop refuses to run without it.
    let wheels = agentd_core::Resource::new();
    let lease = wheels.claim().await;
    let options = FakeOptions {
        gait_floor: Some(0.2),
        ..FakeOptions::default()
    };
    let (duck, control) = spawn(options).await;

    // 0.1 m/s is under the floor: the honest answer is "we did not move", not "we arrived".
    let crawl = motion::move_for(
        &duck,
        MoveParams {
            vx: 0.1,
            vy: 0.0,
            vyaw: 0.0,
        },
        Duration::from_secs(1),
        &lease,
    )
    .await;
    let (position, _) = control.pose();
    assert!(
        position[0].abs() < 1e-6,
        "a request under the floor moved the duck {:.3} m",
        position[0]
    );
    // Not "reached": the duck was commanded and did not move, which is `stalled`, and the report
    // has to say so — this is the difference between a motion that worked and one that was sent.
    assert_eq!(report_of(&crawl), "stalled");
    assert!(
        matches!(crawl.executed, agentd_core::motion::Executed::Some),
        "commands were sent; only the legs did nothing: {:?}",
        crawl
    );

    // The same duck, asked through the law, walks: the floor is what makes the difference.
    let report = motion::run(
        &duck,
        Target::point(0.3, 0.0),
        Limits {
            timeout: Duration::from_secs(6),
            ..Limits::default()
        },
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
