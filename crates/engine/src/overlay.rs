//! The debug overlay: what the tracker sees, drawn onto the picture.
//!
//! It shows the hand's bones, the zones the active gesture uses, how far
//! along the gesture is, and in words why it has not counted yet. It is for
//! tuning and for learning a gesture. It is drawn on what others see, so it
//! stays off in a real call.

use crate::card::{draw_text, text_width};
use crate::frame::{H, W};
use crate::gestures::blocks::{FaceBox, HandShape, INDEX, MIDDLE, V2};
use crate::gestures::GestureKind;
use crate::tracker::Tracking;

const BONE: [u8; 3] = [60, 220, 130];
const JOINT: [u8; 3] = [255, 255, 255];
const TIP: [u8; 3] = [255, 200, 40];
const ZONE: [u8; 3] = [86, 160, 255];
const PANEL: [u8; 3] = [16, 18, 22];
const WORDS: [u8; 3] = [236, 238, 242];

/// Which of the hand's 21 points are joined by a bone.
const BONES: [(usize, usize); 21] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 4),
    (0, 5),
    (5, 6),
    (6, 7),
    (7, 8),
    (5, 9),
    (9, 10),
    (10, 11),
    (11, 12),
    (9, 13),
    (13, 14),
    (14, 15),
    (15, 16),
    (13, 17),
    (17, 18),
    (18, 19),
    (19, 20),
    (0, 17),
];

/// A filled square centred on a point; anything off the picture is left off.
fn dot(rgb: &mut [u8], at: V2, half: i32, colour: [u8; 3]) {
    let (cx, cy) = (at.x.round() as i32, at.y.round() as i32);
    for y in (cy - half).max(0)..=(cy + half).min(H as i32 - 1) {
        for x in (cx - half).max(0)..=(cx + half).min(W as i32 - 1) {
            rgb[(y as usize * W + x as usize) * 3..][..3].copy_from_slice(&colour);
        }
    }
}

fn line(rgb: &mut [u8], from: V2, to: V2, colour: [u8; 3]) {
    let steps = from.dist(to).ceil().clamp(1.0, 4000.0) as usize;
    for step in 0..=steps {
        let share = step as f32 / steps as f32;
        dot(
            rgb,
            V2::new(
                from.x + (to.x - from.x) * share,
                from.y + (to.y - from.y) * share,
            ),
            1,
            colour,
        );
    }
}

/// The outline of an oval on the face.
fn oval(rgb: &mut [u8], face: &FaceBox, centre: V2, radii: V2) {
    let point = |index: usize| {
        let turn = index as f32 / 48.0 * std::f32::consts::TAU;
        face.place(V2::new(
            centre.x + radii.x * turn.cos(),
            centre.y + radii.y * turn.sin(),
        ))
    };
    for index in 0..48 {
        line(rgb, point(index), point(index + 1), ZONE);
    }
}

fn panel(rgb: &mut [u8], left: usize, top: usize, width: usize, height: usize) {
    for y in top..(top + height).min(H) {
        for px in rgb[(y * W + left) * 3..(y * W + (left + width).min(W)) * 3]
            .as_chunks_mut::<3>()
            .0
        {
            // Darken rather than cover, so the picture stays readable behind.
            *px = [
                (px[0] as u16 + PANEL[0] as u16 * 3) as u8 / 4,
                (px[1] as u16 + PANEL[1] as u16 * 3) as u8 / 4,
                (px[2] as u16 + PANEL[2] as u16 * 3) as u8 / 4,
            ];
        }
    }
}

/// Draws the overlay onto a packed RGB picture.
pub fn draw(rgb: &mut [u8], tracking: &Tracking, gesture: GestureKind) {
    assert_eq!(rgb.len(), W * H * 3, "rgb has the wrong size");

    // The zones of the active gesture.
    if let Some(face) = &tracking.face {
        match gesture {
            GestureKind::Forehead => {
                let (centre, radii) = face.forehead();
                oval(rgb, face, centre, radii);
            }
            GestureKind::Wipe => {
                // The two lines the palm has to start and end beyond.
                for side in [-0.6, 0.6] {
                    line(
                        rgb,
                        face.place(V2::new(side, face.top)),
                        face.place(V2::new(side, face.chin)),
                        ZONE,
                    );
                }
            }
            _ => {}
        }
    }

    for hand in &tracking.hands {
        let shape = HandShape::from(hand);
        for (from, to) in BONES {
            line(rgb, shape.points[from], shape.points[to], BONE);
        }
        for point in shape.points {
            dot(rgb, point, 3, JOINT);
        }
        for finger in [INDEX, MIDDLE] {
            dot(rgb, shape.tip(finger), 5, TIP);
        }
    }

    // A strip along the bottom: the gesture, what is wanted, how far along.
    let (scale, strip) = (3, 46);
    let top = H - strip;
    panel(rgb, 0, top, W, strip);
    let mut words = format!(
        "{}: {}",
        gesture.title(),
        if tracking.note.is_empty() {
            "ready"
        } else {
            tracking.note
        }
    );
    if tracking.rate > 0.0 {
        words.push_str(&format!("   {:.0}/s", tracking.rate));
    }
    while text_width(&words, scale) > W - 280 && words.pop().is_some() {}
    draw_text(rgb, 16, top + (strip - 7 * scale) / 2, scale, WORDS, &words);
    let (bar_left, bar_width) = (W - 240, 224);
    let filled = (tracking.progress.clamp(0.0, 1.0) * bar_width as f32) as usize;
    for y in top + 18..top + 28 {
        for x in 0..bar_width {
            let colour = if x < filled { BONE } else { [70, 74, 82] };
            rgb[(y * W + bar_left + x) * 3..][..3].copy_from_slice(&colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gestures::model::{face, hand, Pose};

    #[test]
    fn the_overlay_draws_the_hand_the_zone_and_the_words() {
        let mut rgb = vec![40u8; W * H * 3];
        let pose = Pose::new(Pose::TWO_FINGERS).with_point_at(8, V2::new(628.0, 212.0));
        let tracking = Tracking {
            hands: vec![hand(&pose)],
            face: FaceBox::from(&face(V2::new(640.0, 300.0), 180.0, 0.2)),
            note: "hold it",
            progress: 0.5,
            rate: 29.0,
            frame_ms: 20.0,
            time_ms: 0,
        };
        draw(&mut rgb, &tracking, GestureKind::Forehead);
        let count = |colour: [u8; 3]| {
            rgb.as_chunks::<3>()
                .0
                .iter()
                .filter(|px| **px == colour)
                .count()
        };
        assert!(
            count(BONE) > 1500,
            "bones and the filled half of the bar: {}",
            count(BONE)
        );
        assert!(count(JOINT) > 300, "joints: {}", count(JOINT));
        assert!(count(TIP) > 100, "the two fingertips: {}", count(TIP));
        assert!(count(ZONE) > 500, "the forehead zone: {}", count(ZONE));
        assert!(count(WORDS) > 500, "the words: {}", count(WORDS));
        // The picture above the strip is untouched away from the hand and face.
        assert_eq!(&rgb[(50 * W + 50) * 3..][..3], [40, 40, 40]);
    }

    #[test]
    fn a_hand_half_out_of_the_picture_does_not_crash_the_overlay() {
        let mut rgb = vec![0u8; W * H * 3];
        let edge = Pose::new(Pose::OPEN).with_palm_at(V2::new(-40.0, 730.0));
        let tracking = Tracking { hands: vec![hand(&edge)], note: "a very long note that goes on and on and on and on and on and on and on and on and on and on and on and on and on", ..Tracking::default() };
        for gesture in GestureKind::ALL {
            draw(&mut rgb, &tracking, gesture);
        }
    }

    /// Writes an overlaid picture to the folder named by
    /// `VANISHCAM_DUMP_FRAMES`, for looking at. Does nothing without it.
    #[test]
    fn an_overlay_can_be_written_out() {
        let Some(folder) = std::env::var_os("VANISHCAM_DUMP_FRAMES").map(std::path::PathBuf::from)
        else {
            return;
        };
        std::fs::create_dir_all(&folder).unwrap();
        let mut rgb = vec![70u8; W * H * 3];
        let pose = Pose::new(Pose::TWO_FINGERS).with_point_at(8, V2::new(628.0, 212.0));
        let tracking = Tracking {
            hands: vec![hand(&pose)],
            face: FaceBox::from(&face(V2::new(640.0, 300.0), 180.0, 0.0)),
            note: "hold it",
            progress: 0.6,
            rate: 29.0,
            frame_ms: 20.0,
            time_ms: 0,
        };
        draw(&mut rgb, &tracking, GestureKind::Forehead);
        image::RgbImage::from_raw(W as u32, H as u32, rgb)
            .unwrap()
            .save(folder.join("overlay.png"))
            .unwrap();
    }
}
