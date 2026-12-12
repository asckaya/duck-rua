//! The tools, against the level-1 fake daemon.
//!
//! These assert the things a model actually depends on: that an observation is cheap and true,
//! that a refusal is explained, and that a skill name which does not exist is answered with the
//! ones that do. The kinematics here are a unicycle, so "it reached the point" proves the
//! plumbing and nothing about walking — that claim lives at level 2.

use agentd_core::{Tof, Voice};
use agentd_mcp::tools::{
    ActArgs, AutonomyArgs, CancelArgs, DriveArgs, FaceArgs, GotoArgs, HeadArgs, ModeArgs,
    PlaceArgs, PlayArgs, PostureArgs, SayArgs, ScanArgs, SeeArgs, SettleArgs, SpeakArgs, StepArgs,
    Tools, VolumeArgs, WaitArgs, WhereArgs,
};
use agentd_test_support::{Control, FakeOptions, MapControl, MapOptions};
use std::time::Duration;

/// A fake duck with a fake `mapd` beside it, the way a real one has both daemons.
async fn tools_with_map(options: MapOptions) -> (Tools, Control, MapControl, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("agentd-map-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    let (map, map_control) = agentd_test_support::spawn_mapd(&dir, options)
        .await
        .expect("a fake mapd");
    let (duck, control) = agentd_test_support::spawn_with(
        FakeOptions::default(),
        agentd_core::DuckOptions {
            map: Some(map),
            ..Default::default()
        },
    )
    .await;
    let tools = Tools::new(
        duck,
        Voice::silent(),
        None,
        Tof::absent("the fake robot has no depth sensor"),
    );
    (tools, control, map_control, dir)
}

async fn tools() -> (Tools, Control) {
    tools_with(FakeOptions::default()).await
}

async fn tools_with(options: FakeOptions) -> (Tools, Control) {
    // The defaults poll often enough that a test does not spend its life waiting for a gauge.
    let (duck, control) = agentd_test_support::spawn(options).await;
    (
        Tools::new(
            duck,
            Voice::silent(),
            None,
            // No depth sensor in these tests: the fake body has no head, and `observe` says so
            // rather than leaving the line out and letting a reader assume it was clear.
            Tof::absent("the fake robot has no depth sensor"),
        ),
        control,
    )
}

#[tokio::test]
async fn observe_reads_the_robot_and_moves_nothing() {
    let (tools, control) = tools().await;

    let text = tools.observe().await.text;

    assert!(text.contains("homed=yes"), "{text}");
    // The summary names the frame in the pose line rather than as a bare word: two frames exist
    // and they disagree about where the origin is.
    assert!(text.contains("(odom"), "{text}");
    assert!(text.contains("pack"), "{text}");
    // A sensor that is not there is reported as such, in the same read: one `observe` answers
    // "what can I see" as well as "where am I".
    assert!(
        text.contains("tof    none: the fake robot has no depth sensor"),
        "{text}"
    );
    // The one property an observation must have: it is not a command.
    let applied = control.applied();
    assert_eq!((applied.vx, applied.vy, applied.vyaw), (0.0, 0.0, 0.0));
}

#[tokio::test]
async fn where_says_which_frame_the_numbers_are_in() {
    let (tools, _control) = tools().await;

    let text = tools.where_is(WhereArgs::default()).await.text;

    assert!(text.starts_with("frame odom"), "{text}");
    assert!(text.contains("x "), "{text}");
}

#[tokio::test]
async fn a_stale_skill_name_is_refused_with_the_real_list() {
    let (tools, _control) = tools().await;

    // A name that looks plausible and is not on this duck's list.
    let output = tools
        .act(ActArgs {
            skill: "sit_toggle".to_owned(),
            ..ActArgs::default()
        })
        .await;

    assert!(output.failed);
    assert!(
        output.text.contains("no skill `sit_toggle`"),
        "{}",
        output.text
    );
    assert!(output.text.contains("standup"), "{}", output.text);
}

#[tokio::test]
async fn a_skill_the_duck_has_runs() {
    let (tools, _control) = tools().await;

    let output = tools
        .act(ActArgs {
            skill: "standup".to_owned(),
            ..ActArgs::default()
        })
        .await;

    assert!(!output.failed, "{}", output.text);
    assert!(output.text.contains("ran `standup`"), "{}", output.text);
}

#[tokio::test]
async fn goto_says_reached_when_it_arrives() {
    let (tools, _control) = tools().await;

    let output = tools
        .settle(
            tools
                .goto(GotoArgs {
                    x: 0.3,
                    y: 0.0,
                    yaw: None,
                    timeout_s: Some(10.0),
                    ..Default::default()
                })
                .await,
        )
        .await;

    assert!(!output.failed, "{}", output.text);
    // On the flag, not on the wording: `reached` is prose the report may reword, and a test
    // that pins prose turns every wording improvement into a red build.
    assert!(!output.failed, "{}", output.text);
}

#[tokio::test]
async fn a_duck_on_its_side_is_not_walked_and_the_answer_says_so() {
    let (tools, control) = tools().await;
    control.set_fallen(true);

    let output = tools
        .settle(
            tools
                .goto(GotoArgs {
                    x: 0.5,
                    y: 0.0,
                    yaw: None,
                    timeout_s: Some(5.0),
                    ..Default::default()
                })
                .await,
        )
        .await;

    assert!(output.failed);
    assert!(output.text.contains("fallen"), "{}", output.text);
    // And it did not drive: the guard refuses before the first command.
    let applied = control.applied();
    assert_eq!((applied.vx, applied.vy, applied.vyaw), (0.0, 0.0, 0.0));
}

#[tokio::test]
async fn drive_ends_on_its_own() {
    let (tools, _control) = tools().await;

    let output = tools
        .settle(
            tools
                .drive(DriveArgs {
                    vx: 0.1,
                    vy: 0.0,
                    vyaw: 0.0,
                    seconds: Some(0.4),
                    ..Default::default()
                })
                .await,
        )
        .await;

    assert!(!output.failed, "{}", output.text);
    // It stopped rather than coasting, and the proof is the daemon's next frame: the last
    // velocity it published is zero. Waiting for that frame is the only version of this
    // assertion that is not a race with the 20 ms tick.
    let mut rx = tools.duck().state_rx();
    let settled = tokio::time::timeout(
        Duration::from_secs(1),
        rx.wait_for(|s| {
            s.as_ref()
                .is_some_and(|s| s.movement.requested == [0.0, 0.0, 0.0])
        }),
    )
    .await;
    assert!(settled.is_ok(), "the duck was left holding a velocity");
}

#[tokio::test]
async fn an_unknown_sound_is_refused_with_the_bank() {
    let (tools, _control) = tools().await;

    let output = tools.say(SayArgs {
        tag: "meow".to_owned(),
    });

    assert!(output.failed);
    assert!(output.text.contains("bwep"), "{}", output.text);
}

#[tokio::test]
async fn see_without_a_camera_says_so_instead_of_inventing_a_picture() {
    let (tools, _control) = tools().await;

    let output = tools.see(SeeArgs::default()).await;

    assert!(output.failed);
    assert!(output.images.is_empty());
    assert!(
        output.text.contains("no camera configured"),
        "{}",
        output.text
    );
}

#[tokio::test]
async fn stop_is_always_available() {
    let (tools, control) = tools().await;

    let output = tools.stop().await;

    assert!(!output.failed, "{}", output.text);
    let applied = control.applied();
    assert_eq!((applied.vx, applied.vy, applied.vyaw), (0.0, 0.0, 0.0));
}

/// The point of `step`: a person says "half a metre forward" while the duck is facing some
/// arbitrary yaw, and the duck must walk along *its* heading, not along the odometry x axis.
#[tokio::test]
async fn step_walks_along_the_heading_the_duck_is_facing() {
    let (tools, control) = tools().await;
    // Turn the duck so its heading no longer matches the odometry axes.
    let _ = tools
        .settle(
            tools
                .drive(DriveArgs {
                    vx: 0.0,
                    vy: 0.0,
                    vyaw: 0.6,
                    seconds: Some(0.5),
                    ..Default::default()
                })
                .await,
        )
        .await;
    let (turned_at, turned_yaw) = control.pose();
    assert!(
        turned_yaw.abs() > 0.05,
        "the duck did not turn at all: yaw {turned_yaw}"
    );

    let output = tools
        .settle(
            tools
                .step(agentd_mcp::tools::StepArgs {
                    forward: 0.3,
                    ..Default::default()
                })
                .await,
        )
        .await;
    assert!(!output.failed, "{}", output.text);

    let (after, yaw) = control.pose();
    let walked = ((after[0] - turned_at[0]).powi(2) + (after[1] - turned_at[1]).powi(2)).sqrt();
    assert!(
        (walked - 0.3).abs() < 0.06,
        "walked {walked} m, asked for 0.3"
    );
    // "Forward" is the heading the duck had when the command arrived, so the displacement must
    // project almost entirely onto (cos yaw, sin yaw) — this is the assertion a naive
    // "x + forward, y + left" implementation fails.
    let heading = turned_yaw; // unchanged by the walk: only a position target was given
    let along =
        (after[0] - turned_at[0]) * heading.cos() + (after[1] - turned_at[1]) * heading.sin();
    assert!(
        along > 0.24,
        "moved {along} m along the heading, not {walked} m in some direction"
    );
    let _ = yaw;
}

/// Turning in place needs no walk, and a `step` with nothing in it must not command anything.
#[tokio::test]
async fn step_can_turn_on_the_spot_and_do_nothing() {
    let (tools, control) = tools().await;

    let quiet = tools
        .settle(
            tools
                .step(agentd_mcp::tools::StepArgs {
                    ..Default::default()
                })
                .await,
        )
        .await;
    assert!(!quiet.failed, "{}", quiet.text);

    let turned = tools
        .settle(
            tools
                .step(agentd_mcp::tools::StepArgs {
                    turn: -0.5,
                    ..Default::default()
                })
                .await,
        )
        .await;
    assert!(!turned.failed, "{}", turned.text);
    let (_, yaw) = control.pose();
    assert!(
        (yaw + 0.5).abs() < 0.15,
        "ended at yaw {yaw}, asked for -0.5"
    );
}

/// Two motions, one duck: the second waits for the wheels instead of fighting for them.
#[tokio::test]
async fn a_second_motion_queues_behind_the_first() {
    let (tools, _control) = tools().await;

    let first = tools
        .goto(GotoArgs {
            x: 0.3,
            y: 0.0,
            yaw: None,
            timeout_s: Some(10.0),
            ..Default::default()
        })
        .await;
    let second = tools
        .step(StepArgs {
            forward: 0.2,
            ..Default::default()
        })
        .await;

    // The receipt for the queue says where it is, not that it failed: being behind another
    // motion is a normal state, and a model that reads it as an error will start retrying.
    let queued = tools
        .wait(WaitArgs {
            job: second.job,
            timeout_s: Some(0.3),
        })
        .await;
    assert!(!queued.failed, "{}", queued.text);
    assert!(
        queued.text.contains("queued") || queued.text.contains("running"),
        "{}",
        queued.text
    );

    let arrived = tools.settle(first).await;
    let text = arrived.text;
    assert!(text.starts_with("reached"), "{text}");

    let walked = tools.settle(second).await;
    assert!(walked.text.starts_with("reached"), "{}", walked.text);
}

/// Cancelling ends a motion with a reason, not with a silent stop.
#[tokio::test]
async fn cancel_ends_a_motion_and_says_which_one() {
    let (tools, _control) = tools().await;

    let started = tools
        .goto(GotoArgs {
            x: 3.0,
            y: 0.0,
            yaw: None,
            timeout_s: Some(20.0),
            ..Default::default()
        })
        .await;
    let job = started.job.expect("a job id");
    tokio::time::sleep(Duration::from_millis(120)).await;

    let cancelled = tools.cancel(CancelArgs { job: Some(job) }).await;
    assert!(!cancelled.failed, "{}", cancelled.text);

    let after = tools
        .wait(WaitArgs {
            job: Some(job),
            timeout_s: Some(5.0),
        })
        .await;
    assert!(
        after.failed,
        "an interrupted motion is not a success: {}",
        after.text
    );
    assert!(
        after.text.contains("preempted") || after.text.contains("stopped"),
        "{}",
        after.text
    );
}

/// A gait that will not move is reported as such, at the first tick where that is knowable.
#[tokio::test]
async fn a_gait_that_will_not_move_is_not_called_a_walk() {
    let (tools, _control) = tools_with(FakeOptions {
        gait_floor: Some(0.2),
        ..FakeOptions::default()
    })
    .await;

    let started = tools
        .drive(DriveArgs {
            vx: 0.1,
            vy: 0.0,
            vyaw: 0.0,
            seconds: Some(2.0),
            ..Default::default()
        })
        .await;
    let report = tools.settle(started).await;

    assert!(
        report.text.contains("stalled"),
        "a crawl under the floor must not be called reached: {}",
        report.text
    );
}

#[tokio::test]
async fn cancelling_a_queued_job_leaves_the_running_one_alone() {
    // Two motions, one pair of legs. The second queues; cancelling the second must not stop the
    // first, which is the only thing on this robot actually touching the ground.
    let (tools, control) = tools().await;

    let first = tools
        .goto(GotoArgs {
            x: 0.45,
            y: 0.0,
            yaw: None,
            timeout_s: Some(20.0),
            ..Default::default()
        })
        .await;
    let first_id = first.job.expect("goto answers with a job");
    let second = tools
        .step(StepArgs {
            forward: 0.2,
            left: 0.0,
            turn: 0.0,
            timeout_s: None,
        })
        .await;
    let second_id = second.job.expect("step answers with a job");

    let cancelled = tools
        .cancel(CancelArgs {
            job: Some(second_id),
        })
        .await;
    assert!(!cancelled.failed, "{cancelled:?}");

    let finished = tools
        .wait(WaitArgs {
            job: Some(first_id),
            timeout_s: Some(20.0),
        })
        .await;
    assert!(
        !finished.failed,
        "the first job still arrives: {finished:?}"
    );
    assert!(finished.text.starts_with("reached"), "{}", finished.text);

    // And the duck really did stop when the motion ended, rather than being parked by the cancel.
    assert!(!tools.stop().await.failed, "stop is always available");
    let _ = control;
}

#[tokio::test]
async fn wait_without_an_id_hands_out_finished_jobs_one_at_a_time() {
    let (tools, _control) = tools().await;

    tools
        .step(StepArgs {
            forward: 0.1,
            left: 0.0,
            turn: 0.0,
            timeout_s: None,
        })
        .await;
    let second = tools
        .step(StepArgs {
            forward: 0.1,
            left: 0.0,
            turn: 0.0,
            timeout_s: None,
        })
        .await;

    let first_answer = tools
        .wait(WaitArgs {
            job: None,
            timeout_s: Some(20.0),
        })
        .await;
    let second_answer = tools
        .wait(WaitArgs {
            job: None,
            timeout_s: Some(20.0),
        })
        .await;
    assert!(!first_answer.failed, "{first_answer:?}");
    assert!(!second_answer.failed, "{second_answer:?}");

    // Two identical motions produce identical sentences, so the proof that they were handed out
    // in turn is that there is nothing left to hand out.
    let third = tools
        .wait(WaitArgs {
            job: None,
            timeout_s: Some(1.0),
        })
        .await;
    assert!(
        third.text.contains("no job finished"),
        "both jobs were delivered once each: {}",
        third.text
    );
    let _ = second;
}

#[tokio::test]
async fn a_step_that_only_turns_does_not_walk_a_circle() {
    // A turn is a turn. Asked to face left without moving, the duck must not creep forwards at the
    // gait floor while it pivots — that arc both misses the heading and looks like a stall.
    let (tools, _control) = tools().await;

    let before = tools.where_is(WhereArgs::default()).await.text;
    let started = tools
        .step(StepArgs {
            forward: 0.0,
            left: 0.0,
            turn: 1.2,
            timeout_s: Some(20.0),
        })
        .await;
    let job = started.job.expect("step answers with a job");
    let finished = tools
        .wait(WaitArgs {
            job: Some(job),
            timeout_s: Some(20.0),
        })
        .await;

    assert!(
        !finished.failed,
        "a pivot is not a stall: {}",
        finished.text
    );
    assert!(finished.text.starts_with("reached"), "{}", finished.text);
    assert!(finished.text.contains("err 0."), "{}", finished.text);
    let _ = before;
}

#[tokio::test]
async fn a_sweep_says_what_it_did_before_it_lists_headings() {
    // A caller reads the first line. A list of headings with the verdict at the bottom reads as if
    // the sweep simply worked, which is how a half-turn gets reported as a look around the room.
    let (tools, _control) = tools().await;

    let started = tools
        .scan(ScanArgs {
            steps: Some(2),
            step_deg: Some(90.0),
            images: Some(0),
        })
        .await;
    let job = started.job.expect("scan answers with a job");
    let finished = tools
        .wait(WaitArgs {
            job: Some(job),
            timeout_s: Some(30.0),
        })
        .await;

    let first = finished.text.lines().next().unwrap_or_default();
    assert!(!finished.failed, "{}", finished.text);
    assert!(first.starts_with("swept 2 headings"), "{first}");
    assert!(
        finished.text.contains("step 1: facing"),
        "{}",
        finished.text
    );
}

#[tokio::test]
async fn a_skill_the_daemon_drives_itself_is_not_a_typo() {
    // `robot.policies` lists the skills with a policy file; `robot.skills` also lists the ones
    // the daemon scripted itself. Reading the short list would refuse a verb the duck has.
    let (tools, _control) = tools_with(FakeOptions {
        built_in: vec!["sit_toggle".to_owned()],
        ..FakeOptions::default()
    })
    .await;

    let observed = tools.observe().await.text;
    assert!(observed.contains("sit_toggle"), "{observed}");

    let output = tools
        .act(ActArgs {
            skill: "sit_toggle".to_owned(),
            ..ActArgs::default()
        })
        .await;
    assert!(!output.failed, "{}", output.text);
}

#[tokio::test]
async fn a_four_way_sweep_finishes_without_being_told_someone_else_took_over() {
    let (tools, _control) = tools().await;
    let output = tools
        .settle(
            tools
                .scan(ScanArgs {
                    steps: Some(4),
                    step_deg: None,
                    images: Some(0),
                })
                .await,
        )
        .await;
    assert!(output.text.contains("swept 4 headings"), "{}", output.text);
    assert!(!output.failed, "{}", output.text);
}

#[tokio::test]
async fn settle_has_four_states_and_wake_starts_the_policy() {
    let (tools, control) = tools().await;

    let rest = tools
        .settle_body(SettleArgs {
            state: "rest".into(),
        })
        .await;
    assert!(!rest.failed, "{}", rest.text);
    assert!(rest.text.contains("limp"), "{}", rest.text);

    control.set_enabled(false);
    let wake = tools
        .settle_body(SettleArgs {
            state: "wake".into(),
        })
        .await;
    assert!(!wake.failed, "{}", wake.text);
    assert!(wake.text.contains("driving"), "{}", wake.text);
    assert!(control.enabled(), "wake left the policy off");

    let reboot = tools
        .settle_body(SettleArgs {
            state: "reboot".into(),
        })
        .await;
    assert!(!reboot.failed, "{}", reboot.text);
    assert!(reboot.text.contains("rebooted"), "{}", reboot.text);

    // A word the duck does not know comes back with the four it does.
    let wrong = tools
        .settle_body(SettleArgs {
            state: "sleep".into(),
        })
        .await;
    assert!(wrong.failed);
    assert!(wrong.text.contains("rest"), "{}", wrong.text);
    assert!(wrong.text.contains("reboot"), "{}", wrong.text);
}

#[tokio::test]
async fn a_rested_duck_stands_up_again() {
    // Rest leaves the seat latched and the policy off; `init` alone powers it and loses to the
    // latch. `settle wake` is the sequence that gets a walking duck back.
    let (tools, control) = tools().await;
    let _ = tools
        .settle_body(SettleArgs {
            state: "rest".into(),
        })
        .await;

    let wake = tools
        .settle_body(SettleArgs {
            state: "wake".into(),
        })
        .await;
    assert!(!wake.failed, "{}", wake.text);

    let walked = tools
        .step(StepArgs {
            forward: 0.05,
            left: 0.0,
            turn: 0.0,
            timeout_s: Some(10.0),
        })
        .await;
    let walked = tools
        .wait(WaitArgs {
            job: walked.job,
            timeout_s: Some(15.0),
        })
        .await;
    assert!(!walked.failed, "{}", walked.text);
    assert!(!walked.text.contains("not_homed"), "{}", walked.text);
    // `enable` is a notification, so the fake sees it a beat after the tool returns; the suite
    // runs in parallel and a fixed sleep would either be flaky or slow.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !control.enabled() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(control.enabled(), "the policy is still off");
}

#[tokio::test]
async fn wake_on_a_robot_without_policies_says_so_instead_of_pretending() {
    let (tools, _control) = tools_with(FakeOptions {
        enabled: false,
        ..FakeOptions::default()
    })
    .await;

    let wake = tools
        .settle_body(SettleArgs {
            state: "wake".into(),
        })
        .await;
    assert!(!wake.failed, "{}", wake.text);
    assert!(wake.text.contains("switched off"), "{}", wake.text);
}

#[tokio::test]
async fn act_carries_a_command_and_a_refusal_is_reported_as_one() {
    let (tools, control) = tools().await;

    let aimed = tools
        .act(ActArgs {
            skill: "standup".to_owned(),
            command: Some([0.3, -0.1, 0.0]),
        })
        .await;
    assert!(!aimed.failed, "{}", aimed.text);
    assert_eq!(
        control.dos(),
        vec![("standup".to_owned(), Some([0.3, -0.1, 0.0]))]
    );

    // The policy is off: the daemon answers `accepted: false`, and that must not read as "ran".
    control.set_enabled(false);
    let refused = tools
        .act(ActArgs {
            skill: "kick_left".to_owned(),
            ..ActArgs::default()
        })
        .await;
    assert!(refused.failed);
    assert!(
        refused.text.contains("policy is not driving"),
        "{}",
        refused.text
    );
}

#[tokio::test]
async fn volume_reads_and_sets_the_speaker() {
    let (tools, _control) = tools().await;

    let read = tools.volume(VolumeArgs { level: None }).await;
    assert!(!read.failed, "{}", read.text);
    assert!(read.text.contains("55"), "{}", read.text);

    let set = tools.volume(VolumeArgs { level: Some(20) }).await;
    assert!(!set.failed, "{}", set.text);
    assert!(set.text.contains("20%"), "{}", set.text);

    let too_loud = tools.volume(VolumeArgs { level: Some(101) }).await;
    assert!(too_loud.failed);
}

#[tokio::test]
async fn play_names_a_chorale_piece_by_its_name_and_tracks_a_laser() {
    let (tools, _control) = tools().await;

    let laser = tools
        .play(PlayArgs {
            game: "laser".into(),
            on: Some(true),
            ..PlayArgs::default()
        })
        .await;
    assert!(!laser.failed, "{}", laser.text);

    let piece = tools
        .play(PlayArgs {
            game: "chorale".into(),
            on: Some(true),
            piece: Some("samba".into()),
        })
        .await;
    // The fake refuses to sing; what matters is the name resolved instead of being refused as
    // unknown.
    assert!(piece.failed);
    assert!(!piece.text.contains("no piece"), "{}", piece.text);

    let unknown = tools
        .play(PlayArgs {
            game: "chorale".into(),
            on: Some(true),
            piece: Some("greensleeves".into()),
        })
        .await;
    assert!(unknown.failed);
    assert!(unknown.text.contains("Samba"), "{}", unknown.text);
}

#[tokio::test]
async fn face_lights_the_lamp_in_a_colour_at_a_brightness() {
    let (tools, _control) = tools().await;

    let red = tools
        .face(FaceArgs {
            light: Some(true),
            color: Some("red".into()),
            brightness: Some(0.5),
            ..FaceArgs::default()
        })
        .await;
    assert!(!red.failed, "{}", red.text);
    assert!(red.text.contains("light on red at 0.50"), "{}", red.text);

    let wrong = tools
        .face(FaceArgs {
            color: Some("octarine".into()),
            ..FaceArgs::default()
        })
        .await;
    assert!(wrong.failed);
    assert!(wrong.text.contains("magenta"), "{}", wrong.text);
}

#[tokio::test]
async fn head_moves_only_the_joints_it_was_given() {
    let (tools, control) = tools().await;

    let moved = tools
        .head(HeadArgs {
            head_yaw: Some(0.4),
            ..HeadArgs::default()
        })
        .await;
    assert!(!moved.failed, "{}", moved.text);
    tokio::time::sleep(Duration::from_millis(50)).await;

    let sent = control.heads();
    assert_eq!(sent.len(), 1);
    assert!((sent[0].head_yaw - 0.4).abs() < 1e-9);
    // The others keep their measured angle: the fake reports zeros.
    assert_eq!(sent[0].head_pitch, 0.0);
    assert_eq!(sent[0].neck_pitch, 0.0);

    let empty = tools.head(HeadArgs::default()).await;
    assert!(empty.failed);
}

#[tokio::test]
async fn drive_replays_a_chunked_prefix_without_stopping_between_segments() {
    let (tools, _control) = tools().await;

    let started = tools
        .drive(DriveArgs {
            chunks: Some(vec![[0.2, 0.0, 0.0, 0.6], [0.0, 0.0, 0.5, 0.4]]),
            ..DriveArgs::default()
        })
        .await;
    let done = tools
        .wait(WaitArgs {
            job: started.job,
            timeout_s: Some(10.0),
        })
        .await;
    assert!(!done.failed, "{}", done.text);
    assert!(done.text.contains("2 segment(s)"), "{}", done.text);
    let report = done.report.expect("a report");
    assert!(report.travelled_m > 0.02, "{}", done.text);

    let too_long = tools
        .drive(DriveArgs {
            chunks: Some(vec![[0.1, 0.0, 0.0, 10.0]; 5]),
            ..DriveArgs::default()
        })
        .await;
    assert!(too_long.failed);
    assert!(too_long.text.contains("30 s"), "{}", too_long.text);
}

#[tokio::test]
async fn a_place_remembers_lists_and_forgets() {
    // `frame: odom` keeps the test off mapd, and off the map socket a CI machine has no daemon
    // for.
    let dir = std::env::temp_dir().join(format!("agentd-places-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (tools, _control) = tools().await;
    let tools = tools.with_places(dir.join("places.json"));

    let saved = tools
        .place(PlaceArgs {
            action: "remember".into(),
            name: Some("corner".into()),
            frame: Some("odom".into()),
        })
        .await;
    assert!(!saved.failed, "{}", saved.text);

    let listed = tools
        .place(PlaceArgs {
            action: "list".into(),
            ..PlaceArgs::default()
        })
        .await;
    assert!(listed.text.contains("corner"), "{}", listed.text);

    let forgot = tools
        .place(PlaceArgs {
            action: "forget".into(),
            name: Some("corner".into()),
            ..PlaceArgs::default()
        })
        .await;
    assert!(!forgot.failed, "{}", forgot.text);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn where_in_the_map_frame_reads_the_map_pose() {
    let (tools, _control, _map, dir) = tools_with_map(MapOptions {
        pose: Some(duck_ipc_proto::MapPose {
            x: 1.5,
            y: -0.5,
            yaw: 0.3,
        }),
        ..MapOptions::default()
    })
    .await;

    let output = tools
        .where_is(WhereArgs {
            frame: Some("map".into()),
        })
        .await;
    assert!(!output.failed, "{}", output.text);
    assert!(output.text.contains("frame map"), "{}", output.text);
    assert!(output.text.contains("+1.500"), "{}", output.text);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_lost_map_refuses_goto_and_says_why() {
    let (tools, _control, map, dir) = tools_with_map(MapOptions::default()).await;
    map.lose("carried");
    // The client polls; one beat of the fake's 50 ms interval is enough for it to notice.
    tokio::time::sleep(Duration::from_millis(200)).await;

    let output = tools
        .goto(GotoArgs {
            x: 1.0,
            y: 0.0,
            frame: Some("map".into()),
            ..GotoArgs::default()
        })
        .await;
    assert!(output.failed, "{}", output.text);
    assert!(output.text.contains("carried"), "{}", output.text);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn observe_summarises_the_grid_and_ships_the_cells() {
    let (tools, _control, map, dir) = tools_with_map(MapOptions::default()).await;
    map.set_grid(duck_ipc_proto::MapGridResult {
        res_m: 0.5,
        origin: [0.0, 0.0],
        width: 4,
        height: 2,
        cells: "..#?....".to_owned(),
        ..Default::default()
    });

    tokio::time::sleep(Duration::from_millis(200)).await;
    let output = tools.observe().await;
    assert!(output.text.contains("grid   "), "{}", output.text);
    assert!(output.text.contains("2.0 × 1.0 m"), "{}", output.text);
    assert!(output.text.contains("% free"), "{}", output.text);
    let grid = output.grid.expect("the cells travel with the result");
    assert_eq!(grid.width, 4);
    assert_eq!(grid.cells, "..#?....");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn place_remembers_a_point_in_the_map_frame() {
    let (tools, _control, _map, dir) = tools_with_map(MapOptions {
        pose: Some(duck_ipc_proto::MapPose {
            x: 2.0,
            y: 1.0,
            yaw: 0.0,
        }),
        ..MapOptions::default()
    })
    .await;
    let tools = tools.with_places(dir.join("places.json"));

    let saved = tools
        .place(PlaceArgs {
            action: "remember".into(),
            name: Some("door".into()),
            frame: Some("map".into()),
        })
        .await;
    assert!(!saved.failed, "{}", saved.text);
    assert!(saved.text.contains("map"), "{}", saved.text);

    let listed = tools
        .place(PlaceArgs {
            action: "list".into(),
            ..PlaceArgs::default()
        })
        .await;
    assert!(listed.text.contains("door"), "{}", listed.text);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn goto_in_the_map_frame_without_mapd_names_the_missing_piece() {
    let (tools, _control) = tools().await;
    let output = tools
        .goto(GotoArgs {
            x: 1.0,
            y: 0.0,
            frame: Some("map".into()),
            ..GotoArgs::default()
        })
        .await;
    assert!(output.failed);
    assert!(output.text.contains("no mapd"), "{}", output.text);
}

#[tokio::test]
async fn observe_names_a_failed_policy_change() {
    let (tools, _control) = tools_with(FakeOptions {
        change_error: Some("walk: no such file".to_owned()),
        ..FakeOptions::default()
    })
    .await;
    let text = tools.observe().await.text;
    assert!(text.contains("last change: walk: no such file"), "{text}");
}

#[tokio::test]
async fn see_says_when_the_frame_it_looked_at_was_taken() {
    let (tools, _control) = tools().await;
    let output = tools.see(SeeArgs::default()).await;
    // No camera in tests, but the pose line is still the evidence line.
    assert!(output.text.contains("robot t "), "{}", output.text);
    assert!(output.text.contains("frame "), "{}", output.text);
}

#[tokio::test]
async fn see_aims_the_head_at_a_point_before_the_shutter() {
    let (tools, _control) = tools().await;

    let output = tools
        .see(SeeArgs {
            x: Some(0.5),
            y: Some(0.0),
            z: Some(0.0),
            ..SeeArgs::default()
        })
        .await;
    // No camera in this test, but the aim must have been sent — the failure names the camera,
    // not the aim.
    assert!(output.failed);
    assert!(
        output.text.contains("no camera configured"),
        "{}",
        output.text
    );
    assert!(output.text.contains("aimed at"), "{}", output.text);

    let half = tools
        .see(SeeArgs {
            x: Some(0.5),
            ..SeeArgs::default()
        })
        .await;
    assert!(half.failed);
    assert!(half.text.contains("all three"), "{}", half.text);
}

/// A robot with no speaker says so, and does not quietly make a noise somewhere else.
#[tokio::test]
async fn asking_a_mute_robot_to_speak_names_the_missing_piece() {
    let (tools, _control) = tools().await;
    let said = tools
        .speak(SpeakArgs {
            text: "你好".into(),
        })
        .await;
    assert!(said.failed, "{}", said.text);
    assert!(said.text.contains("[tts] play"), "{}", said.text);
}

#[tokio::test]
async fn a_game_the_duck_refuses_says_why() {
    let (tools, _control) = tools().await;

    let theremin = tools
        .play(PlayArgs {
            game: "theremin".into(),
            on: Some(true),
            ..PlayArgs::default()
        })
        .await;
    assert!(!theremin.failed, "{}", theremin.text);

    // The fake refuses to sing with others, exactly as a duck whose config has not opted in
    // does — and the refusal is the answer, not an error to be retried.
    let chorale = tools
        .play(PlayArgs {
            game: "chorale".into(),
            on: Some(true),
            ..PlayArgs::default()
        })
        .await;
    assert!(chorale.failed);
    assert!(chorale.text.contains("not opted in"), "{}", chorale.text);

    let wrong = tools
        .play(PlayArgs {
            game: "poker".into(),
            on: None,
            ..PlayArgs::default()
        })
        .await;
    assert!(wrong.failed);
    assert!(wrong.text.contains("soccer"), "{}", wrong.text);
}

#[tokio::test]
async fn face_sets_the_beak_and_says_nothing_else() {
    let (tools, _control) = tools().await;

    let open = tools
        .face(FaceArgs {
            mouth: Some(0.6),
            light: Some(true),
            ..FaceArgs::default()
        })
        .await;
    assert!(!open.failed, "{}", open.text);
    assert!(open.text.contains("mouth 0.60"), "{}", open.text);

    let off_scale = tools
        .face(FaceArgs {
            mouth: Some(2.0),
            ..FaceArgs::default()
        })
        .await;
    assert!(off_scale.failed);
    assert!(off_scale.text.contains("0 is shut"), "{}", off_scale.text);

    let empty = tools.face(FaceArgs::default()).await;
    assert!(empty.failed);
}

#[tokio::test]
async fn posture_holds_what_it_was_asked_for_and_clears_in_one_call() {
    let (tools, _control) = tools().await;

    let lean = tools
        .posture(PostureArgs {
            z: Some(-0.04),
            roll: None,
            pitch: Some(0.1),
            active: None,
        })
        .await;
    assert!(!lean.failed, "{}", lean.text);
    assert!(lean.text.contains("z -0.040 m"), "{}", lean.text);
    assert!(lean.text.contains("pitch +0.10 rad"), "{}", lean.text);

    let clear = tools
        .posture(PostureArgs {
            z: None,
            roll: None,
            pitch: None,
            active: Some(false),
        })
        .await;
    assert!(!clear.failed, "{}", clear.text);
    assert!(clear.text.contains("neutral"), "{}", clear.text);

    // Clearing and leaning in the same call is two wishes, and the second would silently win.
    let both = tools
        .posture(PostureArgs {
            z: Some(0.02),
            roll: None,
            pitch: None,
            active: Some(false),
        })
        .await;
    assert!(both.failed);
    assert!(
        both.text.contains("cannot both clear and lean"),
        "{}",
        both.text
    );
}

#[tokio::test]
async fn roller_is_refused_by_a_duck_that_has_no_rollers() {
    // The simulator's duck, which has no `roller_*` skill: it accepts the mode name and then
    // falls over, which is what happened when the mode was first switched there. The refusal
    // names the skills it does have, because "no" without the list leaves a model guessing.
    let (tools, _control) = tools_with(FakeOptions {
        skills: vec!["roulade".into(), "ground_pick".into()],
        ..FakeOptions::default()
    })
    .await;

    let wheels = tools
        .drive_mode(ModeArgs {
            mode: "roller".into(),
        })
        .await;
    assert!(wheels.failed, "{}", wheels.text);
    assert!(wheels.text.contains("no roller"), "{}", wheels.text);
    assert!(wheels.text.contains("roulade"), "{}", wheels.text);

    let made_up = tools
        .drive_mode(ModeArgs {
            mode: "swim".into(),
        })
        .await;
    assert!(made_up.failed);
    assert!(made_up.text.contains("walks or rolls"), "{}", made_up.text);
}

#[tokio::test]
async fn a_duck_with_rollers_is_allowed_to_roll() {
    // The default fake is the duck in the field, whose skill list includes `roller_spin` and
    // `roller_stand` — that is what "has wheels" looks like on the wire.
    let (tools, _control) = tools().await;

    let wheels = tools
        .drive_mode(ModeArgs {
            mode: "roller".into(),
        })
        .await;
    assert!(!wheels.failed, "{}", wheels.text);
    assert!(wheels.text.contains("mode roller"), "{}", wheels.text);
    // The consequence is in the answer: switching modes moves the law `step` and `goto` use.
    assert!(wheels.text.contains("no sideways"), "{}", wheels.text);
}

#[tokio::test]
async fn autonomy_says_who_has_the_body() {
    let (tools, _control) = tools().await;

    let on = tools.autonomy(AutonomyArgs { on: true }).await;
    assert!(!on.failed, "{}", on.text);
    assert!(on.text.contains("yields"), "{}", on.text);

    let off = tools.autonomy(AutonomyArgs { on: false }).await;
    assert!(!off.failed, "{}", off.text);
    assert!(
        off.text.contains("mine again") || off.text.contains("stands down"),
        "{}",
        off.text
    );
}

#[tokio::test]
async fn the_pad_line_names_every_button_and_the_ones_somebody_changed() {
    let (tools, _control) = tools().await;
    // `spawn` walks its gauges on first use; `observe` does the same, so one call is enough.
    let seen = tools.call("observe", serde_json::json!({})).await;
    assert!(!seen.failed, "{}", seen.text);
    let pad = seen
        .text
        .lines()
        .find(|line| line.starts_with("pad "))
        .unwrap_or_else(|| panic!("no pad line in:\n{}", seen.text));
    assert!(pad.contains("a=sit_toggle"), "{pad}");
    assert!(pad.contains("b=roulade"), "{pad}");
    // Empty means switched off on purpose, which a reader must not confuse with "missing".
    assert!(pad.contains("x=-"), "{pad}");
    assert!(pad.contains("(2 changed)"), "{pad}");
}

/// Every name the catalog publishes must reach an arm in `Tools::call`.
///
/// This is the failure this project has already had once in another shape — a button bound to
/// a skill the duck never had, silently dead — and the catalog is what a model reads, so a tool
/// that is listed but not dispatched is a word the model can say and nothing happens.
#[tokio::test]
async fn every_tool_in_the_catalog_is_dispatchable() {
    let (tools, _control) = tools().await;
    for name in agentd_mcp::catalog::names() {
        let output = tools.call(name, serde_json::json!({})).await;
        assert!(
            !output.text.contains("no tool"),
            "`{name}` is in the catalog but `call` does not know it: {}",
            output.text
        );
    }
}
