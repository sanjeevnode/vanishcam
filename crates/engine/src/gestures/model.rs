//! A hand and a face made from numbers, for testing the gesture rules.
//!
//! The hand is a small skeleton: a palm, four fingers of three bones each
//! that fold towards the palm, and a thumb. It is laid flat facing the
//! webcam and turned into the same 21 points the tracker gives, with the
//! same proportions as a real hand measured through the tracker.

use vanishcam_mediapipe::{Face, Hand, Handedness, Point};

use super::blocks::{FACE_KEY_POINTS, V2};
use crate::frame::{H, W};

/// Where the thumb is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Thumb {
    /// Out to the side, as in a relaxed open hand.
    Out,
    /// Its tip pressed against the tip of the middle finger.
    OnMiddle,
    /// Lying along the index finger's knuckle, as after a snap.
    Along,
    /// Part of the way from the middle fingertip to the index knuckle:
    /// 0 is on the fingertip, 1 is along the knuckle.
    Sliding(f32),
}

/// One hand, described the way a person would.
#[derive(Debug, Clone, Copy)]
pub struct Pose {
    /// Where the wrist is, in pixels.
    pub wrist: V2,
    /// Pixels for one metre of hand. 1200 puts a hand about 110 pixels long
    /// in the palm, as it is at arm's length from a webcam.
    pub scale: f32,
    /// Which way the fingers point: 0 is up, a quarter turn is to the right.
    pub angle: f32,
    /// How far each finger is curled, index to little: 0 straight, 1 fist.
    pub curl: [f32; 4],
    pub thumb: Thumb,
    pub handedness: Handedness,
}

impl Pose {
    pub const OPEN: [f32; 4] = [0.0; 4];
    pub const FIST: [f32; 4] = [1.0; 4];
    pub const TWO_FINGERS: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    pub const POINTING: [f32; 4] = [0.0, 1.0, 1.0, 1.0];

    pub fn new(curl: [f32; 4]) -> Pose {
        Pose {
            wrist: V2::new(640.0, 500.0),
            scale: 1200.0,
            angle: 0.0,
            curl,
            thumb: Thumb::Out,
            handedness: Handedness::Right,
        }
    }

    /// The same hand, moved so that `point` of its 21 points is at `target`.
    pub fn with_point_at(mut self, point: usize, target: V2) -> Pose {
        let now = pixels(&hand(&self).points[point]);
        self.wrist = self.wrist + (target - now);
        self
    }

    /// The same hand, moved so that the palm's centre is at `target`.
    pub fn with_palm_at(mut self, target: V2) -> Pose {
        let made = hand(&self);
        let mut palm = pixels(&made.points[0]);
        for knuckle in [5, 9, 13, 17] {
            palm = palm + pixels(&made.points[knuckle]);
        }
        self.wrist = self.wrist + (target - palm.scale(0.2));
        self
    }
}

fn pixels(point: &Point) -> V2 {
    V2::new(point.x * W as f32, point.y * H as f32)
}

/// A place in the hand: along the fingers, towards the thumb, and out of the
/// palm, in metres from the wrist.
#[derive(Clone, Copy)]
struct P3(f32, f32, f32);

/// The knuckle of each finger, and the lengths of its three bones.
const FINGERS: [(P3, [f32; 3]); 4] = [
    (P3(0.092, 0.028, 0.0), [0.040, 0.024, 0.020]),
    (P3(0.095, 0.005, 0.0), [0.045, 0.027, 0.021]),
    (P3(0.088, -0.016, 0.0), [0.041, 0.026, 0.021]),
    (P3(0.078, -0.035, 0.0), [0.032, 0.018, 0.018]),
];

/// The four points of one finger: knuckle, two joints and the tip.
fn finger(index: usize, curl: f32) -> [P3; 4] {
    let (knuckle, bones) = FINGERS[index];
    // How far each joint folds when the finger is fully curled, in degrees.
    let folds = [80.0f32, 100.0, 70.0];
    let mut points = [knuckle; 4];
    let mut angle = 0.0f32;
    for joint in 0..3 {
        angle += (curl * folds[joint]).to_radians();
        let P3(along, side, out) = points[joint];
        points[joint + 1] = P3(
            along + bones[joint] * angle.cos(),
            side,
            out + bones[joint] * angle.sin(),
        );
    }
    points
}

pub fn hand(pose: &Pose) -> Hand {
    let mut places = [P3(0.0, 0.0, 0.0); 21];
    for index in 0..4 {
        let made = finger(index, pose.curl[index]);
        places[5 + index * 4..9 + index * 4].copy_from_slice(&made);
    }
    let middle_tip = places[12];
    let on_middle = P3(
        middle_tip.0 - 0.004,
        middle_tip.1 + 0.004,
        middle_tip.2 + 0.006,
    );
    let along = P3(0.088, 0.050, 0.025);
    let thumb_tip = match pose.thumb {
        Thumb::Out => P3(0.090, 0.085, 0.0),
        Thumb::OnMiddle => on_middle,
        Thumb::Along => along,
        Thumb::Sliding(share) => P3(
            on_middle.0 + (along.0 - on_middle.0) * share,
            on_middle.1 + (along.1 - on_middle.1) * share,
            on_middle.2 + (along.2 - on_middle.2) * share,
        ),
    };
    // The thumb's other joints lie on the way from its base to its tip.
    let base = P3(0.025, 0.030, 0.0);
    for (joint, share) in [(1, 0.0f32), (2, 0.4), (3, 0.72), (4, 1.0)] {
        places[joint] = P3(
            base.0 + (thumb_tip.0 - base.0) * share,
            base.1 + (thumb_tip.1 - base.1) * share,
            base.2 + (thumb_tip.2 - base.2) * share,
        );
    }

    // Lay the hand in the picture: fingers along `up`, thumb towards `side`.
    let up = V2::new(pose.angle.sin(), -pose.angle.cos());
    let thumb_side = if pose.handedness == Handedness::Left {
        -1.0
    } else {
        1.0
    };
    let side = V2::new(pose.angle.cos(), pose.angle.sin()).scale(thumb_side);
    let mut points = [Point::default(); 21];
    let mut world = [Point::default(); 21];
    for (index, P3(along, across, out)) in places.into_iter().enumerate() {
        let at = pose.wrist + up.scale(along * pose.scale) + side.scale(across * pose.scale);
        points[index] = Point {
            x: at.x / W as f32,
            y: at.y / H as f32,
            z: -out,
        };
        world[index] = Point {
            x: across,
            y: -along,
            z: -out,
        };
    }
    Hand {
        points,
        world,
        handedness: pose.handedness,
        handedness_score: 0.95,
    }
}

/// A face `width` pixels wide at `centre`, tilted by `tilt` radians, with the
/// proportions of a real face measured through the tracker.
pub fn face(centre: V2, width: f32, tilt: f32) -> Face {
    let across = V2::new(tilt.cos(), tilt.sin());
    let down = V2::new(-tilt.sin(), tilt.cos());
    // Top of the forehead, chin, the two cheeks, the two eyebrows: across and
    // down from the centre, in face widths.
    let places = [
        (0.0, -0.62),
        (0.0, 0.62),
        (-0.5, -0.1),
        (0.5, -0.1),
        (-0.25, -0.40),
        (0.25, -0.40),
    ];
    let middle = Point {
        x: centre.x / W as f32,
        y: centre.y / H as f32,
        z: 0.0,
    };
    let mut points = vec![middle; 478];
    for (index, (x, y)) in FACE_KEY_POINTS.into_iter().zip(places) {
        let at = centre + across.scale(x * width) + down.scale(y * width);
        points[index] = Point {
            x: at.x / W as f32,
            y: at.y / H as f32,
            z: 0.0,
        };
    }
    Face { points }
}

#[cfg(test)]
mod tests {
    use super::super::blocks::{FaceBox, HandShape, INDEX, LITTLE, MIDDLE, RING};
    use super::*;

    #[test]
    fn the_model_hand_measures_like_a_real_one() {
        // A real open hand through the tracker: each fingertip 1.2 to 1.3
        // times as far from the wrist as its middle joint, a palm about 9.5 cm.
        let open = HandShape::from(&hand(&Pose::new(Pose::OPEN)));
        for (finger, reach) in open.reach.iter().enumerate() {
            assert!((1.18..1.40).contains(reach), "finger {finger}: {reach}");
        }
        assert!(open.open() && !open.fist());
        assert!((105.0..125.0).contains(&open.size), "palm {} px", open.size);
        assert!(
            open.pinch > 0.08,
            "thumb and middle finger are far apart: {}",
            open.pinch
        );

        let fist = HandShape::from(&hand(&Pose::new(Pose::FIST)));
        assert!(fist.fist() && !fist.open(), "{:?}", fist.reach);
        let two = HandShape::from(&hand(&Pose::new(Pose::TWO_FINGERS)));
        assert!(two.raised(INDEX) && two.raised(MIDDLE) && two.curled(RING) && two.curled(LITTLE));
        // Half curled is neither.
        let half = HandShape::from(&hand(&Pose::new([0.45; 4])));
        assert!(!half.open() && !half.fist(), "{:?}", half.reach);
    }

    #[test]
    fn a_hand_can_be_put_where_it_is_wanted() {
        let target = V2::new(300.0, 200.0);
        let moved = HandShape::from(&hand(&Pose::new(Pose::OPEN).with_palm_at(target)));
        assert!(moved.palm.dist(target) < 0.5, "{:?}", moved.palm);
        let tip = HandShape::from(&hand(&Pose::new(Pose::POINTING).with_point_at(8, target)));
        assert!(tip.tip(INDEX).dist(target) < 0.5);
    }

    #[test]
    fn a_tilted_face_is_measured_along_its_own_directions() {
        let centre = V2::new(640.0, 300.0);
        for tilt in [0.0f32, 0.35, -0.5] {
            let found = FaceBox::from(&face(centre, 180.0, tilt)).expect("a face");
            assert!((found.width - 180.0).abs() < 0.5);
            assert!(
                (found.top + 0.57).abs() < 0.02 && (found.chin - 0.67).abs() < 0.02,
                "top {} chin {}",
                found.top,
                found.chin
            );
            // The middle of the forehead is in the zone, the nose and the hair well above are not.
            assert!(
                found.in_forehead(found.place(V2::new(0.0, (found.top + found.brow) / 2.0))),
                "tilt {tilt}"
            );
            assert!(
                !found.in_forehead(found.place(V2::new(0.0, 0.1))),
                "the nose, tilt {tilt}"
            );
            assert!(
                !found.in_forehead(found.place(V2::new(0.0, found.top - 0.4))),
                "above the head, tilt {tilt}"
            );
            assert!(
                !found.in_forehead(found.place(V2::new(0.7, found.top))),
                "beside the head, tilt {tilt}"
            );
            // Going there and back gives the same place.
            let somewhere = V2::new(700.0, 250.0);
            assert!(found.place(found.local(somewhere)).dist(somewhere) < 0.01);
        }
    }
}
