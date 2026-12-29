//! Air circle: pointing with the index finger, draw one full circle in the
//! air, about the size of the face. A movement, in either direction.
//!
//! Easily mistaken for: pointing and stirring the air while talking. The
//! circle has to be round, go one way only, be big enough, and close.

use std::collections::VecDeque;

use super::blocks::{face_width_or, FaceBox, HandShape, INDEX, LITTLE, MIDDLE, RING, V2};
use super::{Rules, Seen};

/// The whole circle is drawn within this long, in seconds.
const WITHIN: f32 = 1.5;
/// Pointing lost for longer than this starts the path over.
const GAP: f32 = 0.25;
/// How far round the fingertip has to go: 330 degrees.
const TURN: f32 = 330.0 * std::f32::consts::PI / 180.0;
/// How much of it may be against the main direction: a wobble, not a reversal.
const BACKWARDS: f32 = 30.0 * std::f32::consts::PI / 180.0;
/// The circle is between half and twice the face's width across.
const SMALLEST: f32 = 0.25;
const LARGEST: f32 = 1.0;

#[derive(Default)]
pub struct Circle {
    path: VecDeque<(f32, V2)>,
}

/// How far the path turns around its own middle, in radians, and whether it
/// is a circle of an acceptable size that closes.
fn measure(points: &[V2], face_width: f32) -> (f32, bool) {
    let mut centre = V2::default();
    for point in points {
        centre = centre + *point;
    }
    let centre = centre.scale(1.0 / points.len() as f32);
    let radii: Vec<f32> = points.iter().map(|point| point.dist(centre)).collect();
    let mean = radii.iter().sum::<f32>() / radii.len() as f32;
    let (mut total, mut forwards, mut backwards) = (0.0f32, 0.0f32, 0.0f32);
    for pair in points.windows(2) {
        let (a, b) = (pair[0] - centre, pair[1] - centre);
        let step = a.cross(b).atan2(a.dot(b));
        total += step;
        if step >= 0.0 {
            forwards += step;
        } else {
            backwards -= step;
        }
    }
    let against = if total >= 0.0 { backwards } else { forwards };
    let round = radii
        .iter()
        .all(|radius| *radius >= 0.45 * mean && *radius <= 1.8 * mean);
    let sized = mean >= SMALLEST * face_width && mean <= LARGEST * face_width;
    let closed = points[0].dist(points[points.len() - 1]) <= 0.9 * mean;
    (
        total.abs(),
        total.abs() >= TURN && against <= BACKWARDS && round && sized && closed,
    )
}

impl Rules for Circle {
    fn observe(&mut self, time: f32, hand: Option<&HandShape>, face: Option<&FaceBox>) -> Seen {
        if self.path.back().is_some_and(|(last, _)| time - last > GAP) {
            self.path.clear();
        }
        while self.path.front().is_some_and(|(at, _)| time - at > WITHIN) {
            self.path.pop_front();
        }
        let Some(hand) = hand else {
            return Seen::no("no hand in the picture");
        };
        if !hand.raised(INDEX) {
            return Seen::no("point with your index finger");
        }
        if hand.raised(MIDDLE) || hand.raised(RING) || hand.raised(LITTLE) {
            return Seen::no("curl the other three fingers");
        }
        self.path.push_back((time, hand.tip(INDEX)));

        let points: Vec<V2> = self.path.iter().map(|(_, point)| *point).collect();
        let face_width = face_width_or(face, hand);
        let mut furthest = 0.0f32;
        // The circle may have begun at any moment in the path so far.
        for start in 0..points.len().saturating_sub(7) {
            let (turned, is_circle) = measure(&points[start..], face_width);
            if is_circle {
                self.path.clear();
                return Seen::done();
            }
            furthest = furthest.max(turned);
        }
        Seen::partly(furthest / TURN * 0.95, "draw one full circle")
    }
}
