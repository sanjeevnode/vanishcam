//! The tracker on a real photo, with the real models: a person with one open
//! hand across her forehead and the other held out.
//!
//! Needs `cargo xtask fetch` first.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use vanishcam_engine::frame::{fit_rgb_into, RGB_BYTES};
use vanishcam_engine::gestures::blocks::HandShape;
use vanishcam_engine::gestures::{track, GestureKind};
use vanishcam_engine::tracker::{Recording, Tracker, TrackerSettings, Tracking};
use vanishcam_engine::VisionFiles;

fn vendor() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor")
}

fn photo() -> Vec<u8> {
    let path = vendor().join("test/woman_hands.jpg");
    let photo = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .to_rgb8();
    let mut frame = vec![0u8; RGB_BYTES];
    fit_rgb_into(
        &mut frame,
        photo.as_raw(),
        photo.width() as usize,
        photo.height() as usize,
    );
    frame
}

/// Feeds the frame until the tracker has looked at one. Its models load on
/// its own thread, which on a machine that has just started can take longer
/// than the tests that follow are willing to watch for.
fn settle(tracker: &Tracker, frame: &[u8], clock: &mut i64) {
    let began = Instant::now();
    while tracker.tracking().time_ms == 0 {
        assert_eq!(tracker.problem(), None);
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "the tracker never looked at a frame"
        );
        *clock += 33;
        tracker.submit(frame, *clock, false);
        std::thread::sleep(Duration::from_millis(33));
    }
}

fn tracker(gesture: GestureKind) -> Tracker {
    let files = VisionFiles::in_folder(&vendor());
    assert!(
        files.missing().is_empty(),
        "missing {:?}. Run `cargo xtask fetch` first.",
        files.missing()
    );
    Tracker::spawn(
        &files,
        TrackerSettings {
            gesture,
            hold: 0.4,
            enabled: true,
        },
    )
    .expect("the tracker should start")
}

/// Feeds the same frame at 30 a second for `seconds`, as a webcam pointed at
/// someone holding still would.
fn watch(tracker: &Tracker, frame: &[u8], clock: &mut i64, seconds: f32) -> Tracking {
    let began = Instant::now();
    while began.elapsed().as_secs_f32() < seconds {
        *clock += 33;
        tracker.submit(frame, *clock, false);
        std::thread::sleep(Duration::from_millis(33));
    }
    assert_eq!(tracker.problem(), None);
    tracker.tracking()
}

#[test]
fn a_real_photo_is_tracked_and_an_open_hand_on_the_forehead_is_not_the_gesture() {
    let frame = photo();
    let tracker = tracker(GestureKind::Forehead);
    let mut clock = 0i64;
    settle(&tracker, &frame, &mut clock);
    let tracking = watch(&tracker, &frame, &mut clock, 2.5);

    assert_eq!(tracking.hands.len(), 2, "both hands should be found");
    for hand in &tracking.hands {
        let shape = HandShape::from(hand);
        assert!(
            shape.open(),
            "both hands in the photo are open: {:?}",
            shape.reach
        );
        assert!(!shape.fist() && !shape.tight_fist());
        assert!(
            (40.0..200.0).contains(&shape.size),
            "palm size {} px",
            shape.size
        );
    }
    println!(
        "tracked {:.1} times a second, {:.1} ms each; face {}; note: {}",
        tracking.rate,
        tracking.frame_ms,
        if tracking.face.is_some() {
            "found"
        } else {
            "not found"
        },
        tracking.note
    );
    assert!(
        tracking.rate > 3.0,
        "tracking should keep running: {}",
        tracking.rate
    );

    // The face is small in this picture and has a hand across it; it is
    // still found, tilted as it is.
    let face = tracking.face.expect("the face should be found");
    assert!(
        (80.0..160.0).contains(&face.width),
        "face width {} px",
        face.width
    );
    assert!(
        face.across.y.abs() > 0.15,
        "the head in the photo is tilted: {:?}",
        face.across
    );

    // A whole open hand laid across the forehead is someone resting their
    // head, not the two-finger touch: held for seconds, it never fires, and
    // the reason given is about the fingers.
    assert_eq!(tracker.take_toggles(), 0, "note: {}", tracking.note);
    assert!(tracking.note.contains("finger"), "note: {}", tracking.note);
}

#[test]
fn switched_off_the_tracker_looks_at_nothing() {
    let frame = photo();
    let files = VisionFiles::in_folder(&vendor());
    let tracker = Tracker::spawn(
        &files,
        TrackerSettings {
            gesture: GestureKind::Forehead,
            hold: 0.4,
            enabled: false,
        },
    )
    .unwrap();
    let mut clock = 0i64;
    let tracking = watch(&tracker, &frame, &mut clock, 0.8);
    assert!(tracking.hands.is_empty());
    assert_eq!(tracking.note, "gestures are switched off");

    // Switched on, it starts looking.
    tracker.set(TrackerSettings {
        gesture: GestureKind::Wipe,
        hold: 0.4,
        enabled: true,
    });
    let tracking = watch(&tracker, &frame, &mut clock, 1.5);
    assert_eq!(tracking.hands.len(), 2);
}

#[test]
fn a_recording_holds_the_tracked_points_and_reads_back() {
    let frame = photo();
    let tracker = tracker(GestureKind::Wipe);
    let mut clock = 0i64;
    watch(&tracker, &frame, &mut clock, 0.5);
    let path =
        std::env::temp_dir().join(format!("vanishcam-test-{}-track.jsonl", std::process::id()));
    tracker.record(&path, 1.0);
    watch(&tracker, &frame, &mut clock, 2.5);
    let Recording::Done { frames, .. } = tracker.recording() else {
        panic!(
            "the recording should be finished: {:?}",
            tracker.recording()
        )
    };
    assert!(frames >= 4, "{frames} frames");

    let text = std::fs::read(&path).unwrap();
    let (gesture, read_back) = track::read(text.as_slice()).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(gesture, GestureKind::Wipe);
    assert_eq!(read_back.len(), frames as usize);
    assert!(
        read_back.iter().all(|frame| frame.hands.len() == 2),
        "both hands in every frame"
    );
    assert!(
        read_back.windows(2).all(|pair| pair[1].time > pair[0].time),
        "time runs forwards"
    );
    assert!(
        (0.9..1.6).contains(&read_back.last().unwrap().time),
        "about a second long: {}",
        read_back.last().unwrap().time
    );
    // The file is numbers and names only: small, and nothing like a picture.
    assert!(text.len() < 400_000 && text.is_ascii());
    // Nobody swept a hand across, so replaying it fires nothing.
    assert_eq!(track::replay(gesture, 0.4, &read_back), 0);

    // A file that cannot be written says so.
    tracker.record(
        &std::env::temp_dir()
            .join("no-such-folder-vanishcam")
            .join("track.jsonl"),
        1.0,
    );
    watch(&tracker, &frame, &mut clock, 0.5);
    assert!(
        matches!(tracker.recording(), Recording::Failed(_)),
        "{:?}",
        tracker.recording()
    );
}

#[test]
fn the_overlay_can_have_the_tracking_of_the_very_frame_it_draws_on() {
    let frame = photo();
    let tracker = tracker(GestureKind::Forehead);
    let mut clock = 0i64;
    // Let the models load and the tracker settle.
    settle(&tracker, &frame, &mut clock);
    watch(&tracker, &frame, &mut clock, 1.0);

    let mut waited = Duration::ZERO;
    let frames = 45;
    for _ in 0..frames {
        clock += 33;
        let began = Instant::now();
        tracker.submit(&frame, clock, false);
        // Asked at once, the tracker can only tell of an earlier frame.
        // That is the overlay trailing behind the hand.
        assert!(tracker.tracking().time_ms < clock);
        // Asked to wait, it tells of this one.
        let tracking = tracker.tracking_of(clock, Duration::from_secs(2));
        waited += began.elapsed();
        assert_eq!(tracking.time_ms, clock, "the tracking of this very frame");
        assert_eq!(tracking.hands.len(), 2);
        std::thread::sleep(Duration::from_millis(33).saturating_sub(began.elapsed()));
    }
    println!(
        "a frame's own tracking was ready {:.1} ms after the frame, on average",
        waited.as_secs_f32() * 1000.0 / frames as f32
    );

    // A frame the tracker was never given: after the wait, what it saw last
    // comes back, and its time says so.
    let began = Instant::now();
    let last = tracker.tracking_of(clock + 1000, Duration::from_millis(60));
    assert_eq!(last.time_ms, clock);
    let took = began.elapsed();
    assert!(
        (Duration::from_millis(60)..Duration::from_millis(600)).contains(&took),
        "it should wait as long as asked and no longer: {took:?}"
    );
    assert_eq!(tracker.problem(), None);
}

#[test]
fn a_tracker_that_is_switched_off_keeps_nobody_waiting() {
    let files = VisionFiles::in_folder(&vendor());
    let tracker = Tracker::spawn(
        &files,
        TrackerSettings {
            gesture: GestureKind::Forehead,
            hold: 0.4,
            enabled: false,
        },
    )
    .expect("the tracker should start");
    let frame = photo();
    // The first answer waits for the models to load; after that it is quick.
    tracker.submit(&frame, 33, false);
    let first = tracker.tracking_of(33, Duration::from_secs(30));
    assert_eq!(first.time_ms, 33);
    tracker.submit(&frame, 66, false);
    let began = Instant::now();
    let tracking = tracker.tracking_of(66, Duration::from_secs(2));
    assert_eq!(tracking.time_ms, 66);
    assert_eq!(tracking.note, "gestures are switched off");
    assert!(tracking.hands.is_empty());
    assert!(
        began.elapsed() < Duration::from_millis(500),
        "{:?}",
        began.elapsed()
    );
}
