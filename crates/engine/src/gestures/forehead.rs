//! Forehead touch: index and middle fingers up, the other two curled, the
//! fingertips on the forehead. A pose; it counts once it has been held.
//!
//! Easily mistaken for: scratching the forehead, pushing up glasses, resting
//! the head on a hand. Two straight fingers with two curled ones is what
//! sets it apart from all three.

use super::blocks::{FaceBox, HandShape, INDEX, LITTLE, MIDDLE, RING};
use super::{Rules, Seen};

pub struct Forehead;

impl Rules for Forehead {
    fn observe(&mut self, _time: f32, hand: Option<&HandShape>, face: Option<&FaceBox>) -> Seen {
        let Some(hand) = hand else {
            return Seen::no("no hand in the picture");
        };
        let Some(face) = face else {
            return Seen::no("no face in the picture");
        };
        if !hand.raised(INDEX) {
            return Seen::no("raise your index finger");
        }
        if !hand.raised(MIDDLE) {
            return Seen::no("raise your middle finger too");
        }
        if hand.raised(RING) || hand.raised(LITTLE) {
            return Seen::no("curl your ring and little fingers");
        }
        if !face.in_forehead(hand.tip(INDEX).mid(hand.tip(MIDDLE))) {
            return Seen::no("touch the fingertips to your forehead");
        }
        Seen::partly(0.0, "hold it")
    }
}
