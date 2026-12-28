//! Face wipe: an open hand sweeps across in front of the face, from one side
//! to the other. A movement, in either direction.
//!
//! Easily mistaken for: brushing hair aside, waving close to the face. The
//! sweep has to start well to one side, end well to the other, and stay level
//! with the face the whole way.

use std::collections::VecDeque;

use super::blocks::{FaceBox, HandShape};
use super::{Rules, Seen};

/// The palm must start and end at least this far from the middle of the
/// face, in face widths.
const SIDE: f32 = 0.6;
/// The sweep takes between this long and this long, in seconds. Faster is a
/// tracking jump, not a hand; slower is not a wipe.
const FASTEST: f32 = 0.15;
const SLOWEST: f32 = 1.0;
/// How far above the forehead or below the chin the palm may stray, in face
/// widths.
const BAND_MARGIN: f32 = 0.25;
/// How far the palm may go back on itself during the sweep, in face widths.
const WOBBLE: f32 = 0.15;

struct Sample {
    time: f32,
    /// How far across the face the palm is: negative one side, positive the other.
    across: f32,
    open: bool,
}

#[derive(Default)]
pub struct Wipe {
    path: VecDeque<Sample>,
}

impl Rules for Wipe {
    fn observe(&mut self, time: f32, hand: Option<&HandShape>, face: Option<&FaceBox>) -> Seen {
        while self
            .path
            .front()
            .is_some_and(|sample| time - sample.time > SLOWEST + 0.2)
        {
            self.path.pop_front();
        }
        let Some(face) = face else {
            self.path.clear();
            return Seen::no("no face in the picture");
        };
        // A fast hand blurs and the tracker loses it for a frame or two:
        // a missing hand leaves a gap in the path, it does not break it.
        let Some(hand) = hand else {
            return Seen::no("no hand in the picture");
        };
        let palm = face.local(hand.palm);
        if palm.y < face.top - BAND_MARGIN || palm.y > face.chin + BAND_MARGIN {
            // Above or below the face: whatever came before was not a wipe.
            self.path.clear();
            return Seen::no("keep your hand level with your face");
        }
        // Blur also bends the fingers the tracker sees, so three straight
        // fingers are enough in the middle of a sweep.
        let open = (0..4).filter(|finger| hand.raised(*finger)).count() >= 3;
        self.path.push_back(Sample {
            time,
            across: palm.x,
            open,
        });

        let now = self.path.back().expect("just pushed");
        if !hand.open() || now.across.abs() < SIDE {
            let begun = self
                .path
                .iter()
                .any(|sample| sample.open && sample.across.abs() >= SIDE);
            return match (hand.open(), begun) {
                (false, _) => Seen::no("open your hand"),
                (true, false) => Seen::no("start with your hand beside your face"),
                (true, true) => Seen::partly(0.5, "sweep across to the other side"),
            };
        }
        // The palm is well to one side with the hand open. Was it, a moment
        // ago, as far out on the other side?
        let mut open_samples = 0;
        let mut samples = 0;
        let mut later = now.across;
        for sample in self.path.iter().rev().skip(1) {
            samples += 1;
            open_samples += usize::from(sample.open);
            let took = now.time - sample.time;
            if took > SLOWEST {
                break;
            }
            // Going back in time, the palm must only get nearer to the side
            // it started from. A hand that doubles back did not sweep, and
            // neither did a tracker that jumped from one hand to another.
            if (sample.across - later) * now.across.signum() > WOBBLE {
                break;
            }
            later = sample.across;
            let other_side =
                sample.across.abs() >= SIDE && sample.across.signum() != now.across.signum();
            if other_side && sample.open && took >= FASTEST && open_samples * 2 >= samples {
                self.path.clear();
                return Seen::done();
            }
        }
        Seen::partly(0.2, "sweep across to the other side")
    }
}
