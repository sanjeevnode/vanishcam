//! Each gesture, tried with a simulated hand: the gesture itself in a few
//! variations, and the everyday movements it is most easily mistaken for.

use vanishcam_mediapipe::{Face, Hand, Handedness};

use super::blocks::V2;
use super::model::{face, hand, Pose, Thumb};
use super::{GestureKind, Recognizer};

const FACE_AT: V2 = V2::new(640.0, 300.0);
const FACE_WIDTH: f32 = 180.0;

/// A place on the face: across and down from its centre, in face widths.
fn on_face(across: f32, down: f32) -> V2 {
    V2::new(
        FACE_AT.x + across * FACE_WIDTH,
        FACE_AT.y + down * FACE_WIDTH,
    )
}

/// The middle of the forehead of the upright test face.
fn forehead() -> V2 {
    on_face(0.0, -0.5)
}

/// Plays scenes to a recogniser, frame by frame, and counts how often the
/// gesture fires.
struct Stage {
    recognizer: Recognizer,
    time: f32,
    /// Tracked frames a second.
    rate: f32,
    face: Option<Face>,
    fired: u32,
    busy: bool,
    last_note: &'static str,
}

impl Stage {
    fn new(kind: GestureKind) -> Stage {
        Stage {
            recognizer: Recognizer::new(kind, 0.4),
            time: 0.0,
            rate: 30.0,
            face: Some(face(FACE_AT, FACE_WIDTH, 0.0)),
            fired: 0,
            busy: false,
            last_note: "",
        }
    }

    fn frame(&mut self, hands: &[Hand]) {
        self.time += 1.0 / self.rate;
        let reading = self
            .recognizer
            .observe(self.time, hands, self.face.as_ref(), self.busy);
        self.fired += u32::from(reading.fired);
        self.last_note = reading.note;
    }

    /// Plays `seconds` of a scene. `scene` is given how far through it is,
    /// 0 to 1, and returns the hand at that moment, if one is in the picture.
    fn play(&mut self, seconds: f32, scene: impl Fn(f32) -> Option<Pose>) -> &mut Stage {
        let frames = (seconds * self.rate).round().max(1.0) as usize;
        for index in 0..frames {
            let through = if frames > 1 {
                index as f32 / (frames - 1) as f32
            } else {
                1.0
            };
            match scene(through) {
                Some(pose) => self.frame(&[hand(&pose)]),
                None => self.frame(&[]),
            }
        }
        self
    }

    /// Holds one pose for `seconds`.
    fn hold(&mut self, seconds: f32, pose: Pose) -> &mut Stage {
        self.play(seconds, |_| Some(pose))
    }

    /// Nothing in the picture but the face for `seconds`.
    fn rest(&mut self, seconds: f32) -> &mut Stage {
        self.play(seconds, |_| None)
    }
}

fn between(a: V2, b: V2, through: f32) -> V2 {
    V2::new(a.x + (b.x - a.x) * through, a.y + (b.y - a.y) * through)
}

fn mix(a: [f32; 4], b: [f32; 4], through: f32) -> [f32; 4] {
    std::array::from_fn(|finger| a[finger] + (b[finger] - a[finger]) * through)
}

// ------------------------------------------------------------ forehead touch

/// Two fingers up with their tips at `target`.
fn two_fingers_at(target: V2) -> Pose {
    // Aim the point between the two fingertips: move the index tip there,
    // then shift by half the gap between the tips.
    let pose = Pose::new(Pose::TWO_FINGERS).with_point_at(8, target);
    let made = hand(&pose);
    let gap = (made.points[12].x - made.points[8].x) * 1280.0 / 2.0;
    Pose {
        wrist: V2::new(pose.wrist.x - gap, pose.wrist.y + 6.0),
        ..pose
    }
}

#[test]
fn forehead_touch_fires_once_however_long_it_is_held() {
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.rest(0.5);
    stage.hold(0.3, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 0, "0.3 s is not long enough");
    stage.hold(0.25, two_fingers_at(forehead()));
    assert_eq!(
        stage.fired, 1,
        "it should fire once the hold time has passed; last note: {}",
        stage.last_note
    );
    stage.hold(4.0, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 1, "holding on must not fire again");
    assert_eq!(stage.last_note, "take your hand away first");
}

#[test]
fn forehead_touch_fires_again_after_the_hand_has_come_away() {
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.hold(0.6, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 1);
    // Away and straight back, inside the cooldown: nothing.
    stage.rest(0.4).hold(0.6, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 1, "the cooldown has not passed");
    // Away, a pause, and again.
    stage.rest(1.5).hold(0.6, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 2);
}

#[test]
fn forehead_touch_works_with_either_hand_and_a_tilted_head() {
    for handedness in [Handedness::Left, Handedness::Right, Handedness::Unknown] {
        let mut stage = Stage::new(GestureKind::Forehead);
        stage.hold(
            0.7,
            Pose {
                handedness,
                ..two_fingers_at(forehead())
            },
        );
        assert_eq!(stage.fired, 1, "{handedness:?}");
    }
    // A head tilted a good way over, with the fingers on its forehead.
    let tilt = 0.4f32;
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.face = Some(face(FACE_AT, FACE_WIDTH, tilt));
    let tilted_forehead = V2::new(
        FACE_AT.x + 0.5 * FACE_WIDTH * tilt.sin(),
        FACE_AT.y - 0.5 * FACE_WIDTH * tilt.cos(),
    );
    stage.hold(0.7, two_fingers_at(tilted_forehead));
    assert_eq!(stage.fired, 1, "last note: {}", stage.last_note);
}

#[test]
fn forehead_touch_survives_dropped_frames_and_slow_tracking() {
    // Every fifth frame the tracker loses the hand.
    let mut stage = Stage::new(GestureKind::Forehead);
    for index in 0..30 {
        if index % 5 == 4 {
            stage.frame(&[]);
        } else {
            stage.frame(&[hand(&two_fingers_at(forehead()))]);
        }
    }
    assert_eq!(
        stage.fired, 1,
        "one frame in five missing should not matter"
    );

    // Tracking at half rate, as on a slow PC.
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.rate = 12.0;
    stage.hold(0.8, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 1);
}

#[test]
fn forehead_touch_is_not_fooled_by_everyday_movements() {
    let cases: [(&str, Pose); 5] = [
        (
            "scratching the forehead with one finger",
            Pose::new(Pose::POINTING).with_point_at(8, forehead()),
        ),
        (
            "resting the forehead on an open hand",
            Pose::new(Pose::OPEN).with_point_at(12, forehead()),
        ),
        (
            "a fist against the forehead",
            Pose::new(Pose::FIST).with_point_at(9, forehead()),
        ),
        ("two fingers on the chin", two_fingers_at(on_face(0.0, 0.6))),
        (
            "a peace sign beside the head",
            two_fingers_at(on_face(1.3, -0.4)),
        ),
    ];
    for (what, pose) in cases {
        let mut stage = Stage::new(GestureKind::Forehead);
        stage.hold(3.0, pose);
        assert_eq!(
            stage.fired, 0,
            "{what} should not count; last note: {}",
            stage.last_note
        );
    }
    // A quick touch, as when pushing up glasses.
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.hold(0.25, two_fingers_at(forehead())).rest(1.0);
    assert_eq!(stage.fired, 0, "a quick touch should not count");
    // Flickering in and out of the pose is not holding it.
    let mut stage = Stage::new(GestureKind::Forehead);
    for index in 0..90 {
        let pose = if index % 2 == 0 {
            two_fingers_at(forehead())
        } else {
            Pose::new(Pose::OPEN).with_point_at(12, forehead())
        };
        stage.frame(&[hand(&pose)]);
    }
    assert_eq!(stage.fired, 0, "a pose seen every other frame is not held");
}

#[test]
fn a_gesture_during_a_transition_is_ignored_until_the_hand_has_come_away() {
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.busy = true;
    stage.hold(1.0, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 0);
    assert_eq!(stage.last_note, "a transition is playing");
    // The transition ends while the fingers are still there: still nothing.
    stage.busy = false;
    stage.hold(2.0, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 0, "the hold began during the transition");
    stage.rest(0.5).hold(0.6, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 1);
}

#[test]
fn without_a_face_the_forehead_cannot_be_found() {
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.face = None;
    stage.hold(1.0, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 0);
    assert_eq!(stage.last_note, "no face in the picture");
}

#[test]
fn a_face_hidden_for_a_moment_is_remembered() {
    let mut stage = Stage::new(GestureKind::Forehead);
    stage.rest(0.3);
    // The hand covers the face and the tracker loses it, for under a second.
    stage.face = None;
    stage.hold(0.7, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 1);
    // Long after the face has gone, it is forgotten.
    stage.rest(3.0).hold(1.0, two_fingers_at(forehead()));
    assert_eq!(stage.fired, 1);
}

// ----------------------------------------------------------------- face wipe

/// An open hand with its palm at a place on the face.
fn open_at(across: f32, down: f32) -> Pose {
    Pose::new(Pose::OPEN).with_palm_at(on_face(across, down))
}

fn sweep(from: f32, to: f32) -> impl Fn(f32) -> Option<Pose> {
    move |through| Some(open_at(from + (to - from) * through, 0.0))
}

#[test]
fn a_wipe_across_the_face_fires_in_either_direction() {
    for (from, to) in [(-1.0, 1.0), (1.0, -1.0)] {
        for seconds in [0.3, 0.5, 0.9] {
            let mut stage = Stage::new(GestureKind::Wipe);
            stage
                .hold(0.3, open_at(from, 0.0))
                .play(seconds, sweep(from, to))
                .hold(0.3, open_at(to, 0.0))
                .rest(0.5);
            assert_eq!(
                stage.fired, 1,
                "{from} to {to} in {seconds} s; last note: {}",
                stage.last_note
            );
        }
    }
}

#[test]
fn a_wipe_survives_what_a_fast_hand_does_to_tracking() {
    // The hand vanishes from tracking for a few frames in mid-sweep, and the
    // face is hidden behind it.
    let mut stage = Stage::new(GestureKind::Wipe);
    stage.hold(0.3, open_at(-1.0, 0.0));
    let visible = stage.face.clone();
    for index in 0..12 {
        let across = -1.0 + 2.0 * index as f32 / 11.0;
        stage.face = if (4..8).contains(&index) {
            None
        } else {
            visible.clone()
        };
        if (5..7).contains(&index) {
            stage.frame(&[]);
        } else {
            stage.frame(&[hand(&open_at(across, 0.0))]);
        }
    }
    assert_eq!(stage.fired, 1, "last note: {}", stage.last_note);
}

#[test]
fn a_wipe_is_not_fooled_by_everyday_movements() {
    // Half way and back: brushing hair aside.
    let mut stage = Stage::new(GestureKind::Wipe);
    stage
        .hold(0.3, open_at(-1.0, 0.0))
        .play(0.3, sweep(-1.0, 0.0))
        .play(0.3, sweep(0.0, -1.0))
        .rest(0.5);
    assert_eq!(stage.fired, 0, "half way and back");

    // Waving beside the face.
    let mut stage = Stage::new(GestureKind::Wipe);
    for _ in 0..5 {
        stage.play(0.2, sweep(0.8, 1.4)).play(0.2, sweep(1.4, 0.8));
    }
    assert_eq!(stage.fired, 0, "waving beside the face");

    // A sweep above the head.
    let mut stage = Stage::new(GestureKind::Wipe);
    stage
        .play(0.5, |through| Some(open_at(-1.0 + 2.0 * through, -1.3)))
        .rest(0.5);
    assert_eq!(stage.fired, 0, "above the head");

    // A fist across the face.
    let mut stage = Stage::new(GestureKind::Wipe);
    stage
        .play(0.5, |through| {
            Some(Pose::new(Pose::FIST).with_palm_at(on_face(-1.0 + 2.0 * through, 0.0)))
        })
        .rest(0.5);
    assert_eq!(stage.fired, 0, "a fist");

    // A hand drifting across slowly, as when reaching for something.
    let mut stage = Stage::new(GestureKind::Wipe);
    stage.play(2.5, sweep(-1.0, 1.0)).rest(0.5);
    assert_eq!(stage.fired, 0, "too slow");

    // Two hands, one resting each side: the tracker may swap them, but no
    // hand travelled.
    let mut stage = Stage::new(GestureKind::Wipe);
    for index in 0..60 {
        let side = if index % 2 == 0 { -1.0 } else { 1.0 };
        stage.frame(&[hand(&open_at(side, 0.0))]);
    }
    assert_eq!(
        stage.fired, 0,
        "a hand that jumps sides between frames did not sweep"
    );
}

// ---------------------------------------------------------------------- poof

/// A hand beside the head, curled as given.
fn beside_head(curl: [f32; 4]) -> Pose {
    Pose::new(curl).with_palm_at(on_face(1.4, -0.2))
}

#[test]
fn a_poof_fires_when_a_held_fist_springs_open() {
    for opening in [0.05, 0.12, 0.2] {
        let mut stage = Stage::new(GestureKind::Poof);
        stage.rest(0.3).hold(0.5, beside_head(Pose::FIST));
        assert_eq!(stage.fired, 0);
        stage
            .play(opening, |through| {
                Some(beside_head(mix(Pose::FIST, Pose::OPEN, through)))
            })
            .hold(0.3, beside_head(Pose::OPEN))
            .rest(0.5);
        assert_eq!(
            stage.fired, 1,
            "opening in {opening} s; last note: {}",
            stage.last_note
        );
    }
}

#[test]
fn a_poof_is_not_fooled_by_everyday_movements() {
    // Stretching the fingers: never a fist.
    let mut stage = Stage::new(GestureKind::Poof);
    stage
        .hold(0.5, beside_head([0.4; 4]))
        .hold(0.5, beside_head(Pose::OPEN))
        .rest(0.5);
    assert_eq!(stage.fired, 0, "half curled is not a fist");

    // A fist that was not held.
    let mut stage = Stage::new(GestureKind::Poof);
    stage
        .hold(0.1, beside_head(Pose::FIST))
        .hold(0.5, beside_head(Pose::OPEN))
        .rest(0.5);
    assert_eq!(stage.fired, 0, "the fist was not held");

    // A fist that opens slowly, as when relaxing the hand.
    let mut stage = Stage::new(GestureKind::Poof);
    stage
        .hold(0.5, beside_head(Pose::FIST))
        .play(1.5, |through| {
            Some(beside_head(mix(Pose::FIST, Pose::OPEN, through)))
        })
        .rest(0.5);
    assert_eq!(stage.fired, 0, "opening slowly");

    // A cheer: the fist punches the air and opens somewhere else.
    let mut stage = Stage::new(GestureKind::Poof);
    let (low, high) = (on_face(1.4, 0.4), on_face(1.6, -1.2));
    stage.hold(0.5, Pose::new(Pose::FIST).with_palm_at(low));
    stage
        .play(0.15, |through| {
            Some(
                Pose::new(mix(Pose::FIST, Pose::OPEN, through))
                    .with_palm_at(between(low, high, through)),
            )
        })
        .hold(0.3, Pose::new(Pose::OPEN).with_palm_at(high));
    assert_eq!(stage.fired, 0, "the hand moved away while opening");

    // A fist resting on the desk, then opening.
    let mut stage = Stage::new(GestureKind::Poof);
    let desk = on_face(1.0, 2.2);
    stage
        .hold(0.5, Pose::new(Pose::FIST).with_palm_at(desk))
        .hold(0.3, Pose::new(Pose::OPEN).with_palm_at(desk));
    assert_eq!(stage.fired, 0, "the fist was not raised");
}

// ---------------------------------------------------------------- air circle

/// Pointing, with the fingertip on a circle around a spot beside the face.
fn pointing_on_circle(turned: f32, radius: f32, curl: [f32; 4]) -> Pose {
    let centre = on_face(1.3, 0.0);
    let at = V2::new(
        centre.x + radius * FACE_WIDTH * turned.cos(),
        centre.y + radius * FACE_WIDTH * turned.sin(),
    );
    Pose::new(curl).with_point_at(8, at)
}

fn draw(turns: f32, radius: f32) -> impl Fn(f32) -> Option<Pose> {
    move |through| {
        Some(pointing_on_circle(
            turns * std::f32::consts::TAU * through,
            radius,
            Pose::POINTING,
        ))
    }
}

#[test]
fn a_circle_fires_in_either_direction_at_several_sizes_and_speeds() {
    for turns in [1.05, -1.05] {
        for radius in [0.3, 0.5, 0.8] {
            for seconds in [0.7, 1.2] {
                let mut stage = Stage::new(GestureKind::Circle);
                stage
                    .hold(0.2, pointing_on_circle(0.0, radius, Pose::POINTING))
                    .play(seconds, draw(turns, radius))
                    .rest(0.5);
                assert_eq!(
                    stage.fired, 1,
                    "{turns} turns, radius {radius}, {seconds} s; last note: {}",
                    stage.last_note
                );
            }
        }
    }
}

#[test]
fn a_circle_drawn_with_a_shaky_hand_still_counts() {
    let mut stage = Stage::new(GestureKind::Circle);
    stage.play(1.0, |through| {
        let wobble = 1.0 + 0.12 * (through * 40.0).sin();
        Some(pointing_on_circle(
            1.05 * std::f32::consts::TAU * through,
            0.45 * wobble,
            Pose::POINTING,
        ))
    });
    assert_eq!(stage.fired, 1, "last note: {}", stage.last_note);
}

#[test]
fn a_circle_is_not_fooled_by_everyday_movements() {
    // Half a circle.
    let mut stage = Stage::new(GestureKind::Circle);
    stage.play(0.6, draw(0.5, 0.5)).rest(0.5);
    assert_eq!(stage.fired, 0, "half a circle");

    // Stirring the air: half round and back again, over and over.
    let mut stage = Stage::new(GestureKind::Circle);
    for _ in 0..3 {
        stage.play(0.4, draw(0.5, 0.5));
        stage.play(0.4, |through| {
            Some(pointing_on_circle(
                std::f32::consts::PI * (1.0 - through),
                0.5,
                Pose::POINTING,
            ))
        });
    }
    assert_eq!(stage.fired, 0, "round and back is not a circle");

    // A tiny circle: a fidget.
    let mut stage = Stage::new(GestureKind::Circle);
    stage.play(0.8, draw(2.0, 0.1)).rest(0.5);
    assert_eq!(stage.fired, 0, "too small");

    // Wagging a pointing finger from side to side.
    let mut stage = Stage::new(GestureKind::Circle);
    for _ in 0..4 {
        stage.play(0.3, |through| {
            Some(Pose::new(Pose::POINTING).with_point_at(8, on_face(0.9 + 0.8 * through, 0.0)))
        });
        stage.play(0.3, |through| {
            Some(Pose::new(Pose::POINTING).with_point_at(8, on_face(1.7 - 0.8 * through, 0.0)))
        });
    }
    assert_eq!(stage.fired, 0, "side to side");

    // An open hand circling, as when waving hello.
    let mut stage = Stage::new(GestureKind::Circle);
    stage
        .play(1.0, |through| {
            Some(pointing_on_circle(
                1.1 * std::f32::consts::TAU * through,
                0.5,
                Pose::OPEN,
            ))
        })
        .rest(0.5);
    assert_eq!(stage.fired, 0, "not pointing");

    // A circle drawn slowly, as when tracing something on the screen.
    let mut stage = Stage::new(GestureKind::Circle);
    stage.play(4.0, draw(1.05, 0.5)).rest(0.5);
    assert_eq!(stage.fired, 0, "too slow");
}

// ---------------------------------------------------------------------- snap

/// A raised hand with the thumb and the middle finger pressed together.
fn pressed() -> Pose {
    Pose {
        thumb: Thumb::OnMiddle,
        ..beside_head([0.1, 0.45, 0.5, 0.6])
    }
}

/// The same hand just after the snap: the middle finger in the palm.
fn snapped() -> Pose {
    Pose {
        thumb: Thumb::Along,
        ..beside_head([0.1, 1.0, 0.8, 0.8])
    }
}

/// Somewhere between the two: 0 is pressed, 1 is snapped.
fn sliding(through: f32) -> Pose {
    Pose {
        thumb: Thumb::Sliding(through),
        ..beside_head(mix([0.1, 0.45, 0.5, 0.6], [0.1, 1.0, 0.8, 0.8], through))
    }
}

#[test]
fn a_snap_fires_when_pressed_fingers_snap() {
    let mut stage = Stage::new(GestureKind::Snap);
    stage.rest(0.3).hold(0.4, pressed());
    assert_eq!(stage.fired, 0);
    assert_eq!(stage.last_note, "now snap");
    stage.hold(0.3, snapped()).rest(0.5);
    assert_eq!(stage.fired, 1, "last note: {}", stage.last_note);

    // With unclear frames in the middle, as a blurred finger gives.
    let mut stage = Stage::new(GestureKind::Snap);
    stage
        .hold(0.4, pressed())
        .hold(0.07, sliding(0.5))
        .hold(0.3, snapped());
    assert_eq!(stage.fired, 1, "last note: {}", stage.last_note);
}

#[test]
fn a_snap_is_not_fooled_by_everyday_movements() {
    // A pinch that opens again.
    let mut stage = Stage::new(GestureKind::Snap);
    stage
        .hold(0.5, pressed())
        .hold(0.5, beside_head(Pose::OPEN))
        .rest(0.5);
    assert_eq!(stage.fired, 0, "a pinch that opens");

    // Fingers pressed for an instant only.
    let mut stage = Stage::new(GestureKind::Snap);
    stage.hold(0.07, pressed()).hold(0.3, snapped()).rest(0.5);
    assert_eq!(stage.fired, 0, "not pressed for long enough");

    // A fist, made and held.
    let mut stage = Stage::new(GestureKind::Snap);
    stage.hold(1.0, beside_head(Pose::FIST)).rest(0.5);
    assert_eq!(stage.fired, 0, "a fist");

    // Pressed, then the thumb slides off and the hand slowly closes.
    let mut stage = Stage::new(GestureKind::Snap);
    stage
        .hold(0.5, pressed())
        .play(1.0, |through| Some(sliding(through)))
        .hold(0.3, snapped());
    assert_eq!(stage.fired, 0, "too slow to be a snap");

    // The same hand movement with the hand down by the desk.
    let mut stage = Stage::new(GestureKind::Snap);
    let low = on_face(1.0, 2.4);
    stage.hold(
        0.4,
        Pose {
            thumb: Thumb::OnMiddle,
            ..Pose::new([0.1, 0.45, 0.5, 0.6]).with_palm_at(low)
        },
    );
    stage.hold(
        0.3,
        Pose {
            thumb: Thumb::Along,
            ..Pose::new([0.1, 1.0, 0.8, 0.8]).with_palm_at(low)
        },
    );
    assert_eq!(stage.fired, 0, "the hand was not raised");
}

// ------------------------------------------------------------- all gestures

#[test]
fn only_the_chosen_gesture_is_looked_for() {
    // A full forehead touch means nothing while another gesture is chosen.
    for kind in [
        GestureKind::Wipe,
        GestureKind::Poof,
        GestureKind::Circle,
        GestureKind::Snap,
    ] {
        let mut stage = Stage::new(kind);
        stage.hold(1.0, two_fingers_at(forehead())).rest(0.5);
        assert_eq!(stage.fired, 0, "{kind:?}");
    }
    // And a wipe means nothing to the others.
    for kind in [
        GestureKind::Forehead,
        GestureKind::Poof,
        GestureKind::Circle,
        GestureKind::Snap,
    ] {
        let mut stage = Stage::new(kind);
        stage
            .hold(0.3, open_at(-1.0, 0.0))
            .play(0.5, sweep(-1.0, 1.0))
            .rest(0.5);
        assert_eq!(stage.fired, 0, "{kind:?}");
    }
}

#[test]
fn every_gesture_has_a_name_that_reads_back() {
    for kind in GestureKind::ALL {
        assert_eq!(GestureKind::parse(kind.name()), Some(kind));
        assert!(!kind.title().is_empty() && kind.how().ends_with('.'));
    }
    assert_eq!(
        GestureKind::parse(" Forehead "),
        Some(GestureKind::Forehead)
    );
    assert_eq!(GestureKind::parse("salute"), None);
}

#[test]
fn two_hands_are_followed_separately() {
    // One hand rests open beside the face while the other does the gesture.
    let mut stage = Stage::new(GestureKind::Forehead);
    let resting = hand(&Pose {
        handedness: Handedness::Left,
        ..open_at(-1.6, 0.8)
    });
    for _ in 0..24 {
        stage.frame(&[resting.clone(), hand(&two_fingers_at(forehead()))]);
    }
    assert_eq!(stage.fired, 1);
    // The tracker gives both hands the same name: they still get a follower each.
    let mut stage = Stage::new(GestureKind::Forehead);
    let resting = hand(&open_at(-1.6, 0.8));
    for _ in 0..24 {
        stage.frame(&[resting.clone(), hand(&two_fingers_at(forehead()))]);
    }
    assert_eq!(stage.fired, 1);
}
