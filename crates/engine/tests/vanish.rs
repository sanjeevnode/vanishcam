//! The whole engine on a real photo, with the real vision model: a person in
//! front of a plain dark wall, from MediaPipe's samples.
//!
//! Needs `cargo xtask fetch` first.

use std::path::PathBuf;

use vanishcam_engine::background::Health;
use vanishcam_engine::frame::{fit_rgb_into, fitted_rect, H, RGB_BYTES, W};
use vanishcam_engine::state::Refused;
use vanishcam_engine::{Engine, Settings, Trigger, Visibility, VisionFiles};

fn vendor() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor")
}

fn engine() -> Engine {
    let files = VisionFiles::in_folder(&vendor());
    assert!(
        files.missing().is_empty(),
        "missing {:?}. Run `cargo xtask fetch` first.",
        files.missing()
    );
    Engine::new(&files, Settings::default()).expect("the engine should start")
}

/// The photo fitted into the frame, and the same frame with the person
/// painted out: the wall's own colour over the photo's area.
fn scenes() -> (Vec<u8>, Vec<u8>) {
    let path = vendor().join("test/woman_hands.jpg");
    let photo = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .to_rgb8();
    let (pw, ph) = (photo.width() as usize, photo.height() as usize);
    let mut with_person = vec![0u8; RGB_BYTES];
    fit_rgb_into(&mut with_person, photo.as_raw(), pw, ph);

    let (left, top, width, height) = fitted_rect(pw, ph);
    let wall = {
        let i = ((top + 10) * W + left + 10) * 3;
        [with_person[i], with_person[i + 1], with_person[i + 2]]
    };
    let mut empty_room = vec![0u8; RGB_BYTES];
    for y in top..top + height {
        for x in left..left + width {
            empty_room[(y * W + x) * 3..][..3].copy_from_slice(&wall);
        }
    }
    (with_person, empty_room)
}

/// The share of the picture that is clearly brighter than the dark wall:
/// skin and the pale jumper.
fn bright(rgb: &[u8]) -> f32 {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .filter(|px| px[0] as u32 + px[1] as u32 + px[2] as u32 > 330)
        .count() as f32
        / (W * H) as f32
}

/// Runs frames through the engine at 30 a second until `done` says stop.
fn run(
    engine: &mut Engine,
    frame: &[u8],
    clock: &mut i64,
    out: &mut [u8],
    frames: usize,
) -> vanishcam_engine::FrameReport {
    let mut report = None;
    for _ in 0..frames {
        *clock += 33;
        report = Some(engine.process(frame, *clock, out));
    }
    report.expect("at least one frame")
}

#[test]
fn a_person_vanishes_and_comes_back() {
    let (with_person, empty_room) = scenes();
    let mut engine = engine();
    let mut out = vec![0u8; RGB_BYTES];
    let mut clock = 0i64;

    // Visible: the output is the webcam picture, untouched.
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 3);
    assert_eq!(out, with_person);
    assert_eq!(report.visibility, Visibility::Visible);
    assert!(
        (0.08..0.30).contains(&report.person),
        "the person covers {:.0}% of the frame",
        report.person * 100.0
    );
    assert_eq!(report.health, Health::None);

    // No background yet: disappearing is refused, and nothing changes.
    assert_eq!(engine.trigger(Trigger::Toggle), Err(Refused::NoBackground));

    // Capture the background with the person out of the picture.
    engine.start_capture(clock, 0.2, false);
    let report = run(&mut engine, &empty_room, &mut clock, &mut out, 4);
    assert!(report.capture.is_running(), "{:?}", report.capture);
    let mut finished = 0;
    for _ in 0..60 {
        clock += 33;
        finished += engine
            .process(&empty_room, clock, &mut out)
            .background_changed as u32;
    }
    assert_eq!(finished, 1, "the capture should finish exactly once");
    assert!(engine.background().has_plate());

    // The person steps back in. Still visible, and the background fits.
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 5);
    assert_eq!(out, with_person);
    assert_eq!(
        report.health,
        Health::Good,
        "error {}",
        engine.background().error()
    );
    let before = bright(&out);
    assert!(before > 0.05, "the person should be plain to see: {before}");

    // Disappear.
    assert_eq!(engine.trigger(Trigger::Toggle), Ok(()));
    assert_eq!(
        engine.trigger(Trigger::Toggle),
        Err(Refused::Busy),
        "a second trigger during the transition is ignored"
    );
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 12);
    assert!(
        matches!(report.visibility, Visibility::Disappearing { .. }),
        "{:?}",
        report.visibility
    );
    let during = bright(&out);
    assert!(
        during < before && during > 0.0,
        "part-way: {during} of {before}"
    );

    let report = run(&mut engine, &with_person, &mut clock, &mut out, 40);
    assert_eq!(report.visibility, Visibility::Invisible);
    let gone = bright(&out);
    assert!(
        gone < before * 0.02,
        "the person should be gone: {gone} of {before} is still bright"
    );
    // What is shown is the empty room, near enough.
    let difference: u64 = out
        .iter()
        .zip(&empty_room)
        .map(|(a, b)| (*a as i32 - *b as i32).unsigned_abs() as u64)
        .sum();
    assert!(
        (difference as f32 / RGB_BYTES as f32) < 3.0,
        "average difference from the empty room: {}",
        difference as f32 / RGB_BYTES as f32
    );

    // And back.
    assert_eq!(engine.trigger(Trigger::Toggle), Ok(()));
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 50);
    assert_eq!(report.visibility, Visibility::Visible);
    assert_eq!(out, with_person);
}

#[test]
fn with_no_photo_taken_a_person_who_never_left_still_vanishes() {
    let (with_person, empty_room) = scenes();
    let mut engine = engine();
    let mut out = vec![0u8; RGB_BYTES];
    let mut clock = 0i64;

    // They sit down and the camera starts. Nothing is photographed. For the
    // first moments nothing of the room is known, and vanishing is refused.
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 10);
    assert_eq!(report.seen, 0.0);
    assert_eq!(
        engine.trigger(Trigger::Disappear),
        Err(Refused::NoBackground)
    );

    // A second or two later the room around them has been learned.
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 45);
    assert!(
        (0.5..0.95).contains(&report.seen),
        "the room around the person should be known: {}",
        report.seen
    );
    assert_eq!(
        report.health,
        Health::Good,
        "error {}",
        engine.background().error()
    );
    assert_eq!(out, with_person, "while visible the picture is untouched");
    let before = bright(&out);

    // They vanish. What was behind them has never been seen, so it is a
    // guess made from the wall around them: on a plain wall, the wall.
    assert_eq!(engine.trigger(Trigger::Disappear), Ok(()));
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 60);
    assert_eq!(report.visibility, Visibility::Invisible);
    let gone = bright(&out);
    assert!(
        gone < before * 0.02,
        "the person should be gone: {gone} of {before} is still bright"
    );
    let difference: u64 = out
        .iter()
        .zip(&empty_room)
        .map(|(a, b)| (*a as i32 - *b as i32).unsigned_abs() as u64)
        .sum();
    let average = difference as f32 / RGB_BYTES as f32;
    println!("guessed room, average difference from the real empty room: {average:.2}");
    assert!(
        average < 6.0,
        "the guess should look like the empty room: {average}"
    );

    // Still hidden, they get up and walk out. The room is now seen whole.
    let report = run(&mut engine, &empty_room, &mut clock, &mut out, 60);
    assert!(report.seen > 0.999, "{}", report.seen);
    assert_eq!(report.visibility, Visibility::Invisible);

    // Back in the chair and back in the picture: exactly as the webcam has it.
    run(&mut engine, &with_person, &mut clock, &mut out, 10);
    assert_eq!(engine.trigger(Trigger::Reappear), Ok(()));
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 50);
    assert_eq!(report.visibility, Visibility::Visible);
    assert_eq!(out, with_person);
    // And sitting there has not put them into the room.
    assert!(report.seen > 0.999);
    assert_eq!(engine.trigger(Trigger::Disappear), Ok(()));
    run(&mut engine, &with_person, &mut clock, &mut out, 60);
    let difference: u64 = out
        .iter()
        .zip(&empty_room)
        .map(|(a, b)| (*a as i32 - *b as i32).unsigned_abs() as u64)
        .sum();
    let average = difference as f32 / RGB_BYTES as f32;
    println!("learned room, average difference from the real empty room: {average:.2}");
    assert!(
        average < 2.0,
        "with the room seen, the person should be gone without a trace: {average}"
    );
}

#[test]
fn with_learning_off_a_photo_is_needed() {
    let (with_person, _) = scenes();
    let files = VisionFiles::in_folder(&vendor());
    let mut engine = Engine::new(
        &files,
        Settings {
            learn: false,
            ..Settings::default()
        },
    )
    .expect("the engine should start");
    let mut out = vec![0u8; RGB_BYTES];
    let mut clock = 0i64;
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 60);
    assert_eq!(report.seen, 0.0);
    assert_eq!(
        engine.trigger(Trigger::Disappear),
        Err(Refused::NoBackground)
    );
    // Switched on while running, it starts learning.
    engine.set_settings(Settings::default());
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 60);
    assert!(report.seen > 0.5);
    assert_eq!(engine.trigger(Trigger::Disappear), Ok(()));
}

#[test]
fn a_capture_waits_for_the_person_to_leave_and_gives_up_in_the_end() {
    let (with_person, _) = scenes();
    let mut engine = engine();
    let mut out = vec![0u8; RGB_BYTES];
    let mut clock = 0i64;

    engine.start_capture(clock, 0.0, false);
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 10);
    assert_eq!(
        report.capture,
        vanishcam_engine::background_capture::WaitingForEmptyRoom
    );
    assert!(!engine.background().has_plate());

    // Much later, still there.
    clock += 30_000;
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 2);
    assert!(
        matches!(
            report.capture,
            vanishcam_engine::background_capture::Failed(_)
        ),
        "{:?}",
        report.capture
    );
    assert!(!engine.background().has_plate());
    // The output was the live picture throughout.
    assert_eq!(out, with_person);

    // Told to take it anyway, it does: for rooms where the model sees a
    // person in a coat on a chair.
    engine.start_capture(clock, 0.0, true);
    let report = run(&mut engine, &with_person, &mut clock, &mut out, 40);
    assert_eq!(report.capture, vanishcam_engine::background_capture::Done);
    assert!(engine.background().has_plate());
}

#[test]
fn one_frame_is_fast_enough() {
    let (with_person, empty_room) = scenes();
    let files = VisionFiles::in_folder(&vendor());
    // Once with the room being learned as it goes, and once without, to see
    // what the learning costs.
    for learn in [true, false] {
        let mut engine = Engine::new(
            &files,
            Settings {
                learn,
                ..Settings::default()
            },
        )
        .expect("the engine should start");
        let mut out = vec![0u8; RGB_BYTES];
        let mut clock = 0i64;
        engine.start_capture(clock, 0.0, false);
        run(&mut engine, &empty_room, &mut clock, &mut out, 40);
        run(&mut engine, &with_person, &mut clock, &mut out, 5);
        let started = std::time::Instant::now();
        run(&mut engine, &with_person, &mut clock, &mut out, 30);
        let visible = started.elapsed().as_secs_f32() * 1000.0 / 30.0;
        engine.trigger(Trigger::Disappear).unwrap();

        // The transition is the most expensive stretch.
        let started = std::time::Instant::now();
        run(&mut engine, &with_person, &mut clock, &mut out, 30);
        let transition = started.elapsed().as_secs_f32() * 1000.0 / 30.0;
        run(&mut engine, &with_person, &mut clock, &mut out, 20);
        let started = std::time::Instant::now();
        run(&mut engine, &with_person, &mut clock, &mut out, 30);
        let invisible = started.elapsed().as_secs_f32() * 1000.0 / 30.0;
        println!(
            "per frame, learning {}: {visible:.1} ms visible, {transition:.1} ms during the transition, {invisible:.1} ms while invisible",
            if learn { "on" } else { "off" }
        );
        // Generous: this also runs unoptimised and on busy build machines.
        assert!(visible < 400.0 && transition < 400.0 && invisible < 400.0);
    }
}

/// Writes pictures of a transition to the folder named by
/// `VANISHCAM_DUMP_FRAMES`, for looking at. Does nothing without it.
#[test]
fn pictures_of_a_transition_can_be_written_out() {
    let Some(folder) = std::env::var_os("VANISHCAM_DUMP_FRAMES").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap();
    let (with_person, empty_room) = scenes();
    let mut engine = engine();
    let mut out = vec![0u8; RGB_BYTES];
    let mut clock = 0i64;
    engine.start_capture(clock, 0.0, false);
    run(&mut engine, &empty_room, &mut clock, &mut out, 40);
    run(&mut engine, &with_person, &mut clock, &mut out, 5);
    engine.trigger(Trigger::Disappear).unwrap();
    for frame in 0..=40 {
        clock += 33;
        engine.process(&with_person, clock, &mut out);
        if [0, 8, 14, 20, 28, 40].contains(&frame) {
            let half = image::imageops::resize(
                &image::RgbImage::from_raw(W as u32, H as u32, out.clone()).unwrap(),
                640,
                360,
                image::imageops::FilterType::Triangle,
            );
            half.save(folder.join(format!("frame-{frame:02}.png")))
                .unwrap();
        }
    }
}
