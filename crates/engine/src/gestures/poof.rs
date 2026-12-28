//! Poof: a raised fist, held, then all the fingers spring open. A movement.
//!
//! Easily mistaken for: stretching the fingers, a raised-fist cheer. The fist
//! has to be held still first, and the hand has to open on the spot.

use super::blocks::{hand_raised, FaceBox, HandShape, V2};
use super::{Rules, Seen};

/// How long the fist is held before opening counts, in seconds.
const FIST_FOR: f32 = 0.3;
/// The hand has to be open within this long of last being a tight fist.
/// Fingers that spring open take a tenth of a second; a hand that relaxes
/// open takes much longer.
const OPEN_WITHIN: f32 = 0.3;
/// A fist lost for longer than this has to be made again.
const FIST_GAP: f32 = 0.2;
/// The palm may move this far while opening, in palm sizes: about half the
/// length of the hand.
const STILL: f32 = 1.0;

#[derive(Default)]
pub struct Poof {
    fist_since: Option<f32>,
    /// When the fist was last seen, and where the palm was.
    fist_last: Option<(f32, V2)>,
}

impl Rules for Poof {
    fn observe(&mut self, time: f32, hand: Option<&HandShape>, face: Option<&FaceBox>) -> Seen {
        if self
            .fist_last
            .is_some_and(|(last, _)| time - last > OPEN_WITHIN)
        {
            self.fist_since = None;
            self.fist_last = None;
        }
        let Some(hand) = hand else {
            return Seen::no("no hand in the picture");
        };

        if hand.tight_fist() {
            if !hand_raised(hand, face) {
                self.fist_since = None;
                self.fist_last = None;
                return Seen::no("raise your fist beside your head");
            }
            if self
                .fist_last
                .is_none_or(|(last, _)| time - last > FIST_GAP)
            {
                self.fist_since = Some(time);
            }
            self.fist_last = Some((time, hand.palm));
            let held = time - self.fist_since.unwrap_or(time);
            return if held >= FIST_FOR {
                Seen::partly(0.7, "now spring your fingers open")
            } else {
                Seen::partly(0.7 * held / FIST_FOR, "hold the fist")
            };
        }

        let (Some(since), Some((last, palm))) = (self.fist_since, self.fist_last) else {
            return Seen::no("make a fist first");
        };
        if !hand.open() {
            // Half open: on the way, or not a poof. Time will tell.
            return Seen::partly(0.8, "open your hand all the way");
        }
        let held_long_enough = last - since >= FIST_FOR;
        let on_the_spot = hand.palm.dist(palm) <= STILL * hand.size;
        self.fist_since = None;
        self.fist_last = None;
        match (held_long_enough, on_the_spot) {
            (true, true) => Seen::done(),
            (false, _) => Seen::no("hold the fist a little longer before opening"),
            (true, false) => Seen::no("open your hand without moving it away"),
        }
    }
}
