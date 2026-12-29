//! Snap: thumb and middle finger pressed together, then snapped. A movement.
//!
//! Only the picture is used; the snap is seen, not heard. It is over in two
//! or three frames, so what is checked is the hand before and after: first
//! the two fingertips together, then, a moment later, the middle finger
//! folded into the palm and the two tips apart.
//!
//! Easily mistaken for: a pinch, counting on fingers. A pinch opens slowly
//! and the middle finger does not end up in the palm.

use super::blocks::{hand_raised, FaceBox, HandShape, MIDDLE};
use super::{Rules, Seen};

/// Thumb tip and middle fingertip count as together within this, in metres.
const TOGETHER: f32 = 0.03;
/// And as apart beyond this.
const APART: f32 = 0.045;
/// After the snap the middle finger is folded well into the palm: its tip is
/// much nearer the wrist than its middle joint.
const FOLDED: f32 = 0.85;
/// How long the fingertips stay together first, in seconds.
const PRESS_FOR: f32 = 0.2;
/// The snap is over within this long of the tips last being together.
const SNAP_WITHIN: f32 = 0.25;
/// A press lost for longer than this has to be made again.
const PRESS_GAP: f32 = 0.15;

#[derive(Default)]
pub struct Snap {
    pressed_since: Option<f32>,
    pressed_last: Option<f32>,
}

impl Rules for Snap {
    fn observe(&mut self, time: f32, hand: Option<&HandShape>, face: Option<&FaceBox>) -> Seen {
        if self
            .pressed_last
            .is_some_and(|last| time - last > SNAP_WITHIN)
        {
            self.pressed_since = None;
            self.pressed_last = None;
        }
        let Some(hand) = hand else {
            return Seen::no("no hand in the picture");
        };
        if !hand_raised(hand, face) {
            self.pressed_since = None;
            self.pressed_last = None;
            return Seen::no("raise your hand");
        }

        let folded = hand.reach[MIDDLE] <= FOLDED;
        if hand.pinch <= TOGETHER && !folded {
            if self.pressed_last.is_none_or(|last| time - last > PRESS_GAP) {
                self.pressed_since = Some(time);
            }
            self.pressed_last = Some(time);
            let held = time - self.pressed_since.unwrap_or(time);
            return if held >= PRESS_FOR {
                Seen::partly(0.7, "now snap")
            } else {
                Seen::partly(
                    0.7 * held / PRESS_FOR,
                    "keep thumb and middle finger together",
                )
            };
        }

        let (Some(since), Some(last)) = (self.pressed_since, self.pressed_last) else {
            return Seen::no("press your thumb and middle finger together");
        };
        if hand.pinch >= APART && folded {
            self.pressed_since = None;
            self.pressed_last = None;
            return if last - since >= PRESS_FOR {
                Seen::done()
            } else {
                Seen::no("press the fingers together a little longer first")
            };
        }
        // Between the two: mid-snap, or a pinch opening slowly. Time will tell.
        Seen::partly(0.8, "snap")
    }
}
