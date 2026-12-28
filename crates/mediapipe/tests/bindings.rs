//! Runs the real MediaPipe library on MediaPipe's own sample photo: a person
//! with one hand across the forehead and the other held out towards the camera.
//!
//! Needs `cargo xtask fetch` first. Without the files the tests say so and
//! fail, so a missing download is never mistaken for a pass.

use std::path::PathBuf;

use vanishcam_mediapipe::{
    Handedness, MediaPipe, FACE_MODEL, HAND_MODEL, HAND_POINTS, SEGMENTER_MODEL,
};

fn vendor() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor")
}

fn photo() -> (Vec<u8>, u32, u32) {
    let path = vendor().join("test/woman_hands.jpg");
    let image = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}. Run `cargo xtask fetch` first.", path.display()))
        .to_rgb8();
    let (w, h) = (image.width(), image.height());
    (image.into_raw(), w, h)
}

fn mediapipe() -> MediaPipe {
    MediaPipe::load(vendor().join("mediapipe"))
        .unwrap_or_else(|e| panic!("{e}. Run `cargo xtask fetch` first."))
}

fn model(name: &str) -> PathBuf {
    vendor().join("models").join(name)
}

#[test]
fn the_outline_covers_the_person() {
    let (rgb, w, h) = photo();
    let mut segmenter = mediapipe().segmenter(model(SEGMENTER_MODEL)).unwrap();
    let mut mask = Vec::new();
    let size = segmenter.segment(&rgb, w, h, 0, &mut mask).unwrap();
    assert_eq!(size, (w, h));
    assert_eq!(mask.len(), (w * h) as usize);

    let person = mask.iter().filter(|v| **v > 0.5).count() as f32 / mask.len() as f32;
    assert!(
        (0.35..0.70).contains(&person),
        "person covers {:.0}% of the photo",
        person * 100.0
    );

    // Bottom centre is the jumper; the top corners are the dark wall.
    let at = |x: f32, y: f32| {
        mask[(y * (h - 1) as f32) as usize * w as usize + (x * (w - 1) as f32) as usize]
    };
    assert!(at(0.5, 0.9) > 0.9, "jumper should be person");
    assert!(
        at(0.05, 0.05) < 0.1 && at(0.95, 0.05) < 0.1,
        "wall should be background"
    );

    // A second frame of the "video" works too.
    assert_eq!(
        segmenter.segment(&rgb, w, h, 33, &mut mask).unwrap(),
        (w, h)
    );
}

#[test]
fn both_hands_are_found() {
    let (rgb, w, h) = photo();
    let mut hands = mediapipe().hand_landmarker(model(HAND_MODEL), 2).unwrap();
    let found = hands.detect(&rgb, w, h, 0).unwrap();
    assert_eq!(found.len(), 2, "the photo shows two hands");

    for hand in &found {
        assert_eq!(hand.points.len(), HAND_POINTS);
        assert!(hand
            .points
            .iter()
            .all(|p| (-0.2..1.2).contains(&p.x) && (-0.2..1.2).contains(&p.y)));
        assert!(
            hand.world.iter().any(|p| p.x != 0.0 || p.y != 0.0),
            "world points should be filled in"
        );
        assert_ne!(hand.handedness, Handedness::Unknown);
        assert!(hand.handedness_score > 0.5);
    }

    // One hand lies across the forehead (upper half), the other is held out low.
    let mut wrists: Vec<f32> = found.iter().map(|hand| hand.points[0].y).collect();
    wrists.sort_by(f32::total_cmp);
    assert!(
        wrists[0] < 0.5 && wrists[1] > 0.6,
        "wrist heights {wrists:?}"
    );
}

#[test]
fn the_face_is_found_with_a_hand_across_the_forehead() {
    let (rgb, w, h) = photo();
    let mut faces = mediapipe().face_landmarker(model(FACE_MODEL)).unwrap();
    let face = faces
        .detect(&rgb, w, h, 0)
        .unwrap()
        .expect("the photo shows a face");
    assert_eq!(face.points.len(), 478);

    // The face sits in the middle of the photo.
    let n = face.points.len() as f32;
    let (cx, cy) = face
        .points
        .iter()
        .fold((0.0, 0.0), |(x, y), p| (x + p.x / n, y + p.y / n));
    assert!(
        (0.3..0.7).contains(&cx) && (0.35..0.70).contains(&cy),
        "face centre {cx:.2},{cy:.2}"
    );
}

#[test]
fn a_bad_picture_size_is_refused() {
    let mut segmenter = mediapipe().segmenter(model(SEGMENTER_MODEL)).unwrap();
    let mut mask = Vec::new();
    let err = segmenter
        .segment(&[0u8; 10], 4, 4, 0, &mut mask)
        .unwrap_err();
    assert!(err.to_string().contains("needs 48 bytes"), "{err}");
}

#[test]
fn a_missing_model_says_so() {
    let err = mediapipe()
        .segmenter(model("no-such-model.tflite"))
        .err()
        .expect("should fail");
    assert!(err.to_string().contains("open the outline model"), "{err}");
}
