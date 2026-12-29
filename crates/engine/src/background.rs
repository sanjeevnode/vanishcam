//! The background: what the room looks like where you are, without you.
//!
//! A webcam cannot see through a person. To take someone out of the picture,
//! the place they cover has to be filled with what is behind them, and that
//! has to come from an earlier moment when it could be seen.
//!
//! So the room is learned as the camera runs. Wherever the person is not,
//! the picture is remembered. When they vanish, the place they cover is
//! filled from that memory. A part of the room that has never been seen,
//! because the person has sat in front of it all along, is filled with a
//! guess made from what surrounds it, until they lean or step aside and it
//! is seen. Nothing has to be photographed first, though a photo of the
//! empty room, taken on purpose, makes the whole room known at once.
//!
//! The hard part is keeping the memory believable: a webcam changes its
//! exposure and colour balance, and daylight drifts. So the room is
//! remembered under one reference light. On every frame the memory is
//! compared with the live picture where both can be seen, which gives the
//! correction from the reference light to the light of that moment, and the
//! same correction is applied to the parts that cannot be seen.

use std::io::{Read, Write};
use std::path::Path;

use crate::frame::{H, RGB_BYTES, W};
use crate::mask::{MH, MW};

/// Every this-many pixels, across and down, is compared. Plenty for a steady
/// estimate, and cheap.
const SAMPLE_STEP: usize = 8;
/// Fewer comparable pixels than this and the frame is not used: the person is
/// covering nearly everything, or hardly any of the room is known yet.
const MIN_SAMPLES: usize = 400;
/// One cell of the coarse grid the learning works on, in pixels.
const CELL: usize = W / MW;
/// A place has to be clear of the person for this many frames in a row before
/// it is remembered: an outline that misses an arm for a few frames must not
/// put the arm into the room.
const CLEAR_FRAMES: u8 = 20;
/// And it has to have held still for this many frames: about a second.
/// Something passing through the room is then never remembered, while a
/// chair that was moved is, once it has stopped.
const STILL_FRAMES: u8 = 30;
/// A place has held still when it differs from the frame before by no more
/// than this, per colour channel.
const STILL_WITHIN: u32 = 20;
/// With the light measured from a picture that mostly disagrees with the
/// memory, nothing is learned while more than this share still disagrees
/// after the fit.
const UNSURE_SHARE: f32 = 0.2;
/// Each pixel of the memory is brought up to date once in this many frames.
const LEARN_EVERY: usize = 4;
/// How far a remembered pixel moves towards what is seen now, each time: one
/// part in this many. Slow enough to smooth out grain, fast enough to follow
/// a chair that was moved.
const LEARN_RATE: i32 = 16;
/// A difference this small between what is remembered and what is seen is
/// not followed.
const UNSEEN: i32 = 2;
/// The guess for the unseen parts is made anew every this many frames.
const GUESS_EVERY: u32 = 15;
/// A place counts as changed when the memory is this far from the picture
/// there, per colour channel.
const CHANGED_BY: u32 = 20;
/// With learning on, the room has changed outright (the webcam was moved)
/// when this share of what can be compared has changed, for this many frames
/// in a row: about a second.
const CHANGED_SHARE: f32 = 0.4;
const JOLT_FRAMES: u8 = 30;
/// This share of the picture has to be known before vanishing is allowed.
const ENOUGH: f32 = 0.2;

/// How well the remembered room still fits the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// Nothing of the room is known yet.
    None,
    Good,
    /// The room has changed a little: light, or something moved.
    Drifting,
    /// The room no longer looks like the memory: the lights changed or the
    /// webcam moved.
    NeedsRecapture,
}

impl Health {
    pub fn name(self) -> &'static str {
        match self {
            Health::None => "none",
            Health::Good => "good",
            Health::Drifting => "drifting",
            Health::NeedsRecapture => "needs recapture",
        }
    }
}

/// A brightness and colour correction, per channel: from the reference light
/// the room is remembered under to the light of this moment.
/// `live ≈ gain × remembered + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match {
    /// Gain in 1/256ths.
    gain: [i32; 3],
    offset: [i32; 3],
}

impl Match {
    /// Applies the correction to one remembered pixel.
    #[inline]
    pub fn apply(&self, px: &[u8]) -> [u8; 3] {
        [
            (((px[0] as i32 * self.gain[0]) >> 8) + self.offset[0]).clamp(0, 255) as u8,
            (((px[1] as i32 * self.gain[1]) >> 8) + self.offset[1]).clamp(0, 255) as u8,
            (((px[2] as i32 * self.gain[2]) >> 8) + self.offset[2]).clamp(0, 255) as u8,
        ]
    }

    /// The other way: what a live pixel would be under the reference light.
    #[inline]
    fn undo(&self, px: &[u8]) -> [i32; 3] {
        // Rounded to the nearest, not cut off: always cutting off would
        // darken what is remembered a little with every look.
        let one = |c: usize| {
            let gain = self.gain[c].max(1);
            ((((px[c] as i32 - self.offset[c]).max(0) << 8) + gain / 2) / gain).clamp(0, 255)
        };
        [one(0), one(1), one(2)]
    }
}

pub struct Background {
    /// The room, under the reference light. Where a pixel is not known it
    /// holds the guess.
    plate: Vec<u8>,
    /// One byte a pixel: 1 where the room has been seen.
    known: Vec<u8>,
    known_count: usize,
    /// For each cell of the coarse grid: for how many frames in a row it has
    /// been clear of the person.
    clear_for: Vec<u8>,
    /// And for how many frames in a row it has held still, with what it
    /// looked like in the frame before.
    still_for: Vec<u8>,
    last: Vec<[u8; 3]>,
    learning: bool,
    tick: u32,
    /// For how many frames in a row most of the picture has been unlike the
    /// memory.
    jolted_for: u8,
    /// The correction as it is shown: it follows the light smoothly.
    gain: [f32; 3],
    offset: [f32; 3],
    /// The correction measured in the latest frame alone. Learning uses this
    /// one: taken out of a frame exactly, the light of the moment leaves
    /// nothing behind in what is remembered, so the memory stays under its
    /// reference light however the light moves.
    now_gain: [f32; 3],
    now_offset: [f32; 3],
    /// False when the light of the latest frame could not be measured well.
    sure_of_light: bool,
    /// Average difference, per channel, between the corrected memory and the
    /// live picture where both can be seen. 0 to 255.
    error: f32,
    matched: bool,
}

impl Default for Background {
    fn default() -> Self {
        Background {
            plate: vec![0; RGB_BYTES],
            known: vec![0; W * H],
            known_count: 0,
            clear_for: vec![0; MW * MH],
            still_for: vec![0; MW * MH],
            last: vec![[0; 3]; MW * MH],
            learning: true,
            tick: 0,
            jolted_for: 0,
            gain: [1.0; 3],
            offset: [0.0; 3],
            now_gain: [1.0; 3],
            now_offset: [0.0; 3],
            sure_of_light: true,
            error: 0.0,
            matched: false,
        }
    }
}

impl Background {
    /// The room as remembered, guesses included, once any of it is known.
    pub fn plate(&self) -> Option<&[u8]> {
        (self.known_count > 0).then_some(self.plate.as_slice())
    }

    /// True once any of the room is known.
    pub fn has_plate(&self) -> bool {
        self.known_count > 0
    }

    /// The share of the picture that has been seen without the person in
    /// front of it, 0 to 1.
    pub fn seen(&self) -> f32 {
        self.known_count as f32 / (W * H) as f32
    }

    /// True once enough of the room is known for vanishing to be worth it.
    pub fn ready(&self) -> bool {
        self.seen() >= ENOUGH
    }

    /// Whether the room is learned as the camera runs. With this off, only a
    /// photo taken on purpose is used.
    pub fn set_learning(&mut self, learning: bool) {
        self.learning = learning;
    }

    pub fn learning(&self) -> bool {
        self.learning
    }

    /// Makes the whole room known at once, from a photo of it empty.
    pub fn set_plate(&mut self, rgb: Vec<u8>) {
        assert_eq!(rgb.len(), RGB_BYTES, "background has the wrong size");
        let learning = self.learning;
        *self = Background {
            plate: rgb,
            known: vec![1; W * H],
            known_count: W * H,
            learning,
            ..Background::default()
        };
    }

    /// Forgets the room.
    pub fn clear(&mut self) {
        let learning = self.learning;
        *self = Background {
            learning,
            ..Background::default()
        };
    }

    /// The current correction, for the compositor.
    pub fn matching(&self) -> Match {
        Match {
            gain: self.gain.map(|g| (g * 256.0) as i32),
            offset: self.offset.map(|o| o.round() as i32),
        }
    }

    pub fn error(&self) -> f32 {
        self.error
    }

    pub fn health(&self) -> Health {
        if self.known_count == 0 {
            Health::None
        } else if self.error <= 8.0 {
            Health::Good
        } else if self.error <= 18.0 {
            Health::Drifting
        } else {
            Health::NeedsRecapture
        }
    }

    /// Compares the memory with the live picture wherever `alpha` says there
    /// is no person and the room is known, and updates the correction and
    /// the score.
    pub fn update(&mut self, live: &[u8], alpha: &[u8]) {
        if self.known_count == 0 {
            return;
        }
        // Sums for a straight-line fit of live against memory, per channel.
        // They are kept twice: over everything that can be compared, and
        // over the part of it that still agrees with the correction as it
        // stood. Something large and new in the picture, a person walking
        // through, is not a change of light, and must not bend the fit.
        #[derive(Default)]
        struct Sums {
            n: usize,
            p: [f64; 3],
            l: [f64; 3],
            pp: [f64; 3],
            pl: [f64; 3],
        }
        let (mut all, mut agreeing) = (Sums::default(), Sums::default());
        let before = self.matching();
        let comparable = |i: usize| alpha[i] == 0 && self.known[i] != 0;
        for y in (SAMPLE_STEP / 2..H).step_by(SAMPLE_STEP) {
            for x in (SAMPLE_STEP / 2..W).step_by(SAMPLE_STEP) {
                let i = y * W + x;
                if !comparable(i) {
                    continue;
                }
                let (kept, seen) = (&self.plate[i * 3..i * 3 + 3], &live[i * 3..i * 3 + 3]);
                let expected = before.apply(kept);
                let apart: u32 = (0..3)
                    .map(|c| (expected[c] as i32 - seen[c] as i32).unsigned_abs())
                    .sum();
                let agrees = apart <= CHANGED_BY * 3;
                for sums in [Some(&mut all), agrees.then_some(&mut agreeing)]
                    .into_iter()
                    .flatten()
                {
                    sums.n += 1;
                    for c in 0..3 {
                        let (p, l) = (kept[c] as f64, seen[c] as f64);
                        sums.p[c] += p;
                        sums.l[c] += l;
                        sums.pp[c] += p * p;
                        sums.pl[c] += p * l;
                    }
                }
            }
        }
        let n = all.n;
        if n < MIN_SAMPLES {
            return;
        }
        // If most of the picture still agrees, the rest is something in the
        // room. If most of it does not, the light itself has changed, or the
        // whole picture has.
        let most_agree = agreeing.n >= MIN_SAMPLES && agreeing.n * 2 >= n;
        let used = if most_agree { agreeing } else { all };
        let (sum_p, sum_l, sum_pp, sum_pl) = (used.p, used.l, used.pp, used.pl);
        let count = used.n as f64;
        for c in 0..3 {
            let (mean_p, mean_l) = (sum_p[c] / count, sum_l[c] / count);
            let variance = sum_pp[c] / count - mean_p * mean_p;
            // A flat scene says nothing about gain; only shift it then.
            let gain = if variance > 40.0 {
                ((sum_pl[c] / count - mean_p * mean_l) / variance).clamp(0.6, 1.6)
            } else {
                1.0
            };
            let offset = (mean_l - gain * mean_p).clamp(-80.0, 80.0);
            // The light of this very frame, for learning.
            self.now_gain[c] = gain as f32;
            self.now_offset[c] = offset as f32;
            if self.matched {
                // What is shown follows slowly, so one odd frame cannot make
                // the room flash.
                self.gain[c] += 0.15 * (gain as f32 - self.gain[c]);
                self.offset[c] += 0.15 * (offset as f32 - self.offset[c]);
            } else {
                self.gain[c] = gain as f32;
                self.offset[c] = offset as f32;
            }
        }

        // How far apart are they after the correction, and in how much of
        // the picture are they far apart?
        let correction = self.matching();
        let mut difference = 0u64;
        let mut changed = 0usize;
        for y in (SAMPLE_STEP / 2..H).step_by(SAMPLE_STEP) {
            for x in (SAMPLE_STEP / 2..W).step_by(SAMPLE_STEP) {
                let i = y * W + x;
                if !comparable(i) {
                    continue;
                }
                let fitted = correction.apply(&self.plate[i * 3..i * 3 + 3]);
                let mut apart = 0u32;
                for c in 0..3 {
                    apart += (fitted[c] as i32 - live[i * 3 + c] as i32).unsigned_abs();
                }
                difference += apart as u64;
                changed += usize::from(apart > CHANGED_BY * 3);
            }
        }
        let error = difference as f32 / (n * 3) as f32;
        self.error = if self.matched {
            self.error + 0.2 * (error - self.error)
        } else {
            error
        };
        self.matched = true;

        // The webcam was moved, or pointed somewhere else: most of the
        // picture is different, and stays different. What is remembered is
        // then wrong everywhere, also behind the person where it cannot be
        // checked. Forget it and learn the room again. Someone walking
        // through changes a part of the picture for a moment, and does not
        // count.
        if self.learning && changed as f32 >= CHANGED_SHARE * n as f32 {
            self.jolted_for = self.jolted_for.saturating_add(1);
            if self.jolted_for >= JOLT_FRAMES {
                self.clear();
                return;
            }
        } else {
            self.jolted_for = 0;
        }
        // The light of this frame is only trusted for learning when it was
        // measured from a picture that mostly agrees with the memory, before
        // the fit or after it.
        self.sure_of_light = most_agree || (changed as f32) < UNSURE_SHARE * n as f32;
    }

    /// Remembers the room wherever `alpha` says the person is not, and has
    /// not been for a moment. Does nothing with learning switched off.
    ///
    /// Call it only with a trustworthy outline: an outline that has lost the
    /// person would put them into the room.
    pub fn learn(&mut self, live: &[u8], alpha: &[u8]) {
        if !self.learning {
            return;
        }
        self.tick = self.tick.wrapping_add(1);

        // For each place: how long it has been clear of the person, and how
        // long it has held still. The corners of a cell are enough for the
        // first: the outline's edge is soft and smooth. For the second, the
        // middle of the cell is compared with the frame before.
        for cy in 0..MH {
            let (top, bottom) = (cy * CELL * W, (cy * CELL + CELL - 1) * W);
            let middle = (cy * CELL + CELL / 2 - 1) * W;
            for cx in 0..MW {
                let (left, right) = (cx * CELL, cx * CELL + CELL - 1);
                let clear = alpha[top + left] == 0
                    && alpha[top + right] == 0
                    && alpha[bottom + left] == 0
                    && alpha[bottom + right] == 0;
                let cell = cy * MW + cx;
                self.clear_for[cell] = if clear {
                    self.clear_for[cell].saturating_add(1)
                } else {
                    0
                };

                // Four pixels averaged, so that grain is not taken for movement.
                let at = (middle + left + CELL / 2 - 1) * 3;
                let mut now = [0u8; 3];
                for (c, value) in now.iter_mut().enumerate() {
                    let sum = live[at + c] as u16
                        + live[at + 3 + c] as u16
                        + live[at + W * 3 + c] as u16
                        + live[at + W * 3 + 3 + c] as u16;
                    *value = (sum / 4) as u8;
                }
                let before = &mut self.last[cell];
                let moved: u32 = (0..3).map(|c| now[c].abs_diff(before[c]) as u32).sum();
                *before = now;
                self.still_for[cell] = if moved <= STILL_WITHIN * 3 {
                    self.still_for[cell].saturating_add(1)
                } else {
                    0
                };
            }
        }
        if self.jolted_for > 0 || !self.sure_of_light {
            // Most of the picture is unlike the memory, or the light of this
            // frame could not be measured well. Wait before remembering any
            // of it.
            return;
        }

        // Remember what is seen where it is clear and still, as it would
        // look under the reference light. A quarter of the rows each frame
        // keeps this cheap.
        let correction = Match {
            gain: self.now_gain.map(|g| (g * 256.0) as i32),
            offset: self.now_offset.map(|o| o.round() as i32),
        };
        // Worked out once for each value a pixel can have, not once a pixel.
        let mut under_reference = [[0u8; 256]; 3];
        for value in 0..=255u8 {
            let undone = correction.undo(&[value; 3]);
            for c in 0..3 {
                under_reference[c][value as usize] = undone[c] as u8;
            }
        }
        for y in ((self.tick as usize % LEARN_EVERY)..H).step_by(LEARN_EVERY) {
            let row = (y / CELL) * MW;
            for cx in 0..MW {
                if self.clear_for[row + cx] < CLEAR_FRAMES
                    || self.still_for[row + cx] < STILL_FRAMES
                {
                    continue;
                }
                for x in cx * CELL..(cx + 1) * CELL {
                    let i = y * W + x;
                    let seen = &live[i * 3..i * 3 + 3];
                    let seen = [
                        under_reference[0][seen[0] as usize] as i32,
                        under_reference[1][seen[1] as usize] as i32,
                        under_reference[2][seen[2] as usize] as i32,
                    ];
                    let kept = &mut self.plate[i * 3..i * 3 + 3];
                    if self.known[i] == 0 {
                        self.known[i] = 1;
                        self.known_count += 1;
                        for c in 0..3 {
                            kept[c] = seen[c] as u8;
                        }
                    } else {
                        for c in 0..3 {
                            let apart = seen[c] - kept[c] as i32;
                            // A difference too small to see is left alone:
                            // it is grain and rounding, and following it
                            // would let the memory wander. A small one moves
                            // by one, so the memory arrives instead of
                            // stopping just short.
                            let step = if apart.abs() <= UNSEEN {
                                0
                            } else if apart.abs() >= LEARN_RATE {
                                apart / LEARN_RATE
                            } else {
                                apart.signum()
                            };
                            kept[c] = (kept[c] as i32 + step) as u8;
                        }
                    }
                }
            }
        }

        if self.known_count > 0 && self.known_count < W * H && self.tick.is_multiple_of(GUESS_EVERY)
        {
            self.guess();
        }
    }

    /// Forgets how long each place has been clear. For a frame whose outline
    /// cannot be trusted.
    pub fn distrust(&mut self) {
        self.clear_for.fill(0);
    }

    /// Fills the parts of the room that have never been seen with a guess:
    /// the colours around them, spread smoothly across the gap.
    ///
    /// The known parts are shrunk again and again, each step averaging what
    /// is known, until the gap has closed; then the picture is grown back,
    /// and wherever a finer step knows nothing it takes the coarser one's
    /// answer.
    fn guess(&mut self) {
        struct Level {
            w: usize,
            h: usize,
            /// Colour, summed with its weight.
            colour: Vec<[f32; 3]>,
            /// How much of this cell is known, 0 to 1.
            weight: Vec<f32>,
        }

        // The finest level: one cell of the coarse grid each, from two of
        // its pixels.
        let mut first = Level {
            w: MW,
            h: MH,
            colour: vec![[0.0; 3]; MW * MH],
            weight: vec![0.0; MW * MH],
        };
        for cy in 0..MH {
            for cx in 0..MW {
                let mut sum = [0.0f32; 3];
                let mut found = 0.0f32;
                for (dx, dy) in [(1, 1), (2, 2)] {
                    let i = (cy * CELL + dy) * W + cx * CELL + dx;
                    if self.known[i] != 0 {
                        for c in 0..3 {
                            sum[c] += self.plate[i * 3 + c] as f32;
                        }
                        found += 1.0;
                    }
                }
                if found > 0.0 {
                    first.colour[cy * MW + cx] = sum.map(|s| s / found);
                    first.weight[cy * MW + cx] = 1.0;
                }
            }
        }

        // Shrink.
        let mut levels = vec![first];
        while levels
            .last()
            .is_some_and(|level| level.w > 1 || level.h > 1)
        {
            let fine = levels.last().expect("not empty");
            let (w, h) = (fine.w.div_ceil(2), fine.h.div_ceil(2));
            let mut coarse = Level {
                w,
                h,
                colour: vec![[0.0; 3]; w * h],
                weight: vec![0.0; w * h],
            };
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0.0f32; 3];
                    let mut weight = 0.0f32;
                    for (fx, fy) in [
                        (x * 2, y * 2),
                        (x * 2 + 1, y * 2),
                        (x * 2, y * 2 + 1),
                        (x * 2 + 1, y * 2 + 1),
                    ] {
                        if fx < fine.w && fy < fine.h {
                            let from = fy * fine.w + fx;
                            let known = fine.weight[from];
                            for c in 0..3 {
                                sum[c] += fine.colour[from][c] * known;
                            }
                            weight += known;
                        }
                    }
                    if weight > 0.0 {
                        coarse.colour[y * w + x] = sum.map(|s| s / weight);
                        coarse.weight[y * w + x] = (weight / 4.0).min(1.0);
                    }
                }
            }
            levels.push(coarse);
        }

        // Grow back.
        for index in (0..levels.len() - 1).rev() {
            let (fine, coarse) = {
                let (head, tail) = levels.split_at_mut(index + 1);
                (&mut head[index], &tail[0])
            };
            for y in 0..fine.h {
                for x in 0..fine.w {
                    let at = y * fine.w + x;
                    let known = fine.weight[at];
                    if known >= 1.0 {
                        continue;
                    }
                    let below = coarse.colour[(y / 2) * coarse.w + x / 2];
                    for c in 0..3 {
                        fine.colour[at][c] = fine.colour[at][c] * known + below[c] * (1.0 - known);
                    }
                }
            }
        }

        // The guess is blocky where it came from far up. Smooth it, leaving
        // what is known alone.
        let first = &mut levels[0];
        for _ in 0..12 {
            for y in 0..MH {
                for x in 0..MW {
                    let at = y * MW + x;
                    if first.weight[at] >= 1.0 {
                        continue;
                    }
                    let mut sum = [0.0f32; 3];
                    let mut count = 0.0;
                    for (nx, ny) in [
                        (x.wrapping_sub(1), y),
                        (x + 1, y),
                        (x, y.wrapping_sub(1)),
                        (x, y + 1),
                    ] {
                        if nx < MW && ny < MH {
                            for c in 0..3 {
                                sum[c] += first.colour[ny * MW + nx][c];
                            }
                            count += 1.0;
                        }
                    }
                    first.colour[at] = sum.map(|s| s / count);
                }
            }
        }

        // Write the guess into every pixel that is not known, stretched
        // smoothly from the coarse grid.
        let cells = &first.colour;
        for y in 0..H {
            let row = &self.known[y * W..][..W];
            if row.iter().all(|known| *known != 0) {
                continue;
            }
            let fy = ((y as f32 + 0.5) / CELL as f32 - 0.5).max(0.0);
            let y0 = (fy as usize).min(MH - 1);
            let y1 = (y0 + 1).min(MH - 1);
            let wy = fy - y0 as f32;
            for (x, known) in row.iter().enumerate() {
                if *known != 0 {
                    continue;
                }
                let fx = ((x as f32 + 0.5) / CELL as f32 - 0.5).max(0.0);
                let x0 = (fx as usize).min(MW - 1);
                let x1 = (x0 + 1).min(MW - 1);
                let wx = fx - x0 as f32;
                let i = (y * W + x) * 3;
                for c in 0..3 {
                    let above = cells[y0 * MW + x0][c]
                        + (cells[y0 * MW + x1][c] - cells[y0 * MW + x0][c]) * wx;
                    let below = cells[y1 * MW + x0][c]
                        + (cells[y1 * MW + x1][c] - cells[y1 * MW + x0][c]) * wx;
                    self.plate[i + c] = (above + (below - above) * wy).clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    /// Writes the room to a file, so it survives a restart. Only a room that
    /// is known all over is written: a photo taken on purpose.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if self.known_count < W * H {
            return Ok(());
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut file = std::fs::File::create(path)?;
        file.write_all(FILE_MAGIC)?;
        file.write_all(&(W as u32).to_le_bytes())?;
        file.write_all(&(H as u32).to_le_bytes())?;
        file.write_all(&self.plate)
    }

    /// Reads a photo written by [`Background::save`]. A file of another size
    /// or kind is ignored: `Ok(false)`.
    pub fn load(&mut self, path: &Path) -> std::io::Result<bool> {
        let mut file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut header = [0u8; 12];
        if file.read_exact(&mut header).is_err() || &header[..4] != FILE_MAGIC {
            return Ok(false);
        }
        let width = u32::from_le_bytes(header[4..8].try_into().expect("four bytes")) as usize;
        let height = u32::from_le_bytes(header[8..12].try_into().expect("four bytes")) as usize;
        if (width, height) != (W, H) {
            return Ok(false);
        }
        let mut plate = vec![0u8; RGB_BYTES];
        if file.read_exact(&mut plate).is_err() {
            return Ok(false);
        }
        self.set_plate(plate);
        Ok(true)
    }
}

const FILE_MAGIC: &[u8; 4] = b"VCBG";

/// Builds a photo of the room from several frames of it empty. Averaging them
/// removes the grain and flicker any one frame has.
pub struct Capture {
    sum: Vec<u32>,
    frames: u32,
}

impl Default for Capture {
    fn default() -> Self {
        Capture {
            sum: vec![0; RGB_BYTES],
            frames: 0,
        }
    }
}

impl Capture {
    pub fn add(&mut self, rgb: &[u8]) {
        assert_eq!(rgb.len(), RGB_BYTES, "frame has the wrong size");
        for (sum, value) in self.sum.iter_mut().zip(rgb) {
            *sum += *value as u32;
        }
        self.frames += 1;
    }

    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Starts again, as when someone walked into the picture.
    pub fn reset(&mut self) {
        self.sum.fill(0);
        self.frames = 0;
    }

    pub fn finish(&self) -> Option<Vec<u8>> {
        (self.frames > 0).then(|| {
            self.sum
                .iter()
                .map(|sum| ((sum + self.frames / 2) / self.frames) as u8)
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room with some structure in it: a gradient and a few blocks.
    fn room() -> Vec<u8> {
        let mut rgb = vec![0u8; RGB_BYTES];
        for y in 0..H {
            for x in 0..W {
                let i = (y * W + x) * 3;
                let block = ((x / 160) + (y / 120)) % 3;
                rgb[i] = (40 + x * 150 / W + block * 20) as u8;
                rgb[i + 1] = (60 + y * 120 / H + block * 10) as u8;
                rgb[i + 2] = (90 + (x + y) * 60 / (W + H)) as u8;
            }
        }
        rgb
    }

    /// A different room altogether: other colours, other shapes.
    fn other_room() -> Vec<u8> {
        let mut rgb = vec![0u8; RGB_BYTES];
        for y in 0..H {
            for x in 0..W {
                let i = (y * W + x) * 3;
                let stripe = (x / 90 + y / 70) % 4;
                rgb[i] = (200 - stripe * 45) as u8;
                rgb[i + 1] = (30 + stripe * 50 + y * 40 / H) as u8;
                rgb[i + 2] = (220 - x * 160 / W) as u8;
            }
        }
        rgb
    }

    fn adjusted(rgb: &[u8], gain: f32, offset: f32) -> Vec<u8> {
        rgb.iter()
            .map(|v| (*v as f32 * gain + offset).clamp(0.0, 255.0) as u8)
            .collect()
    }

    /// The room with a red person standing in a box of it, and the outline
    /// of that person, grown a little as the real outline is.
    fn with_person(room: &[u8], left: usize, right: usize) -> (Vec<u8>, Vec<u8>) {
        let mut live = room.to_vec();
        let mut alpha = vec![0u8; W * H];
        for y in 140..H {
            for x in left..right {
                live[(y * W + x) * 3..][..3].copy_from_slice(&[230, 20, 20]);
            }
            for x in left - 24..right + 24 {
                alpha[y * W + x] = 255;
            }
        }
        for y in 116..140 {
            for x in left - 24..right + 24 {
                alpha[y * W + x] = 255;
            }
        }
        (live, alpha)
    }

    /// Shows the same frame for `frames` frames, as a still scene would.
    fn watch(background: &mut Background, live: &[u8], alpha: &[u8], frames: usize) {
        for _ in 0..frames {
            background.update(live, alpha);
            background.learn(live, alpha);
        }
    }

    /// Checks that what is remembered is `room`, to within `within` levels,
    /// and names the worst place if it is not.
    #[track_caller]
    fn assert_remembers(background: &Background, room: &[u8], within: u8) {
        let plate = background.plate().expect("something should be remembered");
        let (at, apart) = plate
            .iter()
            .zip(room)
            .map(|(kept, real)| kept.abs_diff(*real))
            .enumerate()
            .max_by_key(|(_, apart)| *apart)
            .expect("not empty");
        let (x, y) = ((at / 3) % W, (at / 3) / W);
        assert!(
            apart <= within,
            "remembered {} where the room is {}, at {x},{y}",
            plate[at],
            room[at]
        );
    }

    fn pixel(rgb: &[u8], x: usize, y: usize) -> [i32; 3] {
        let i = (y * W + x) * 3;
        [rgb[i] as i32, rgb[i + 1] as i32, rgb[i + 2] as i32]
    }

    fn close(a: [i32; 3], b: [i32; 3], within: i32) -> bool {
        (0..3).all(|c| (a[c] - b[c]).abs() <= within)
    }

    #[test]
    fn nothing_is_known_at_first() {
        let background = Background::default();
        assert_eq!(background.health(), Health::None);
        assert!(!background.has_plate() && !background.ready());
        assert_eq!(background.seen(), 0.0);
        assert_eq!(background.plate(), None);
    }

    #[test]
    fn an_empty_room_is_learned_by_looking_at_it() {
        let room = room();
        let mut background = Background::default();
        let nobody = vec![0u8; W * H];
        // Not at once: a place has to stay clear and still for a moment first.
        watch(&mut background, &room, &nobody, 25);
        assert_eq!(background.seen(), 0.0);
        watch(&mut background, &room, &nobody, 15);
        assert_eq!(
            background.seen(),
            1.0,
            "after a good second the whole room is known"
        );
        assert!(background.ready());
        assert_remembers(&background, &room, 0);
        assert_eq!(background.health(), Health::Good);
    }

    #[test]
    fn the_room_is_learned_around_a_person_and_guessed_behind_them() {
        let room = room();
        let (live, alpha) = with_person(&room, 520, 760);
        let mut background = Background::default();
        watch(&mut background, &live, &alpha, 60);

        let seen = background.seen();
        assert!(
            (0.78..0.84).contains(&seen),
            "all but the person and their margin: {seen}"
        );
        assert!(background.ready());
        let plate = background.plate().unwrap();
        // Away from the person, the room is remembered as it is.
        assert_eq!(pixel(plate, 100, 400), pixel(&room, 100, 400));
        assert_eq!(pixel(plate, 1100, 600), pixel(&room, 1100, 600));
        // Behind them nothing was seen, and nothing of them got in: the
        // guess is made of the colours around, so it is close to the room.
        for (x, y) in [(640, 300), (560, 500), (720, 650), (640, 716)] {
            let guessed = pixel(plate, x, y);
            assert!(
                guessed[0] < 180 && guessed[1] > 40,
                "the person's red is in the room at {x},{y}: {guessed:?}"
            );
            assert!(
                close(guessed, pixel(&room, x, y), 45),
                "the guess at {x},{y} is far off: {guessed:?} for {:?}",
                pixel(&room, x, y)
            );
        }
        assert_eq!(
            background.health(),
            Health::Good,
            "error {}",
            background.error()
        );
    }

    #[test]
    fn stepping_aside_shows_the_rest_of_the_room() {
        let room = room();
        let mut background = Background::default();
        let (live, alpha) = with_person(&room, 520, 760);
        watch(&mut background, &live, &alpha, 60);
        let before = background.seen();

        // The person moves well to the left.
        let (live, alpha) = with_person(&room, 120, 360);
        watch(&mut background, &live, &alpha, 60);
        let plate = background.plate().unwrap();
        // Where they were is now known, exactly.
        for (x, y) in [(640, 300), (560, 500), (720, 650)] {
            assert_eq!(pixel(plate, x, y), pixel(&room, x, y), "at {x},{y}");
        }
        // Where they are now was known before, and still is: they were not
        // learned into the room.
        assert_eq!(pixel(plate, 240, 400), pixel(&room, 240, 400));
        assert!(background.seen() > before);

        // Out of the picture altogether: everything is known.
        watch(&mut background, &room, &vec![0u8; W * H], 40);
        assert_eq!(background.seen(), 1.0);
        assert_remembers(&background, &room, 0);
    }

    #[test]
    fn an_outline_that_misses_the_person_for_a_moment_does_not_put_them_in_the_room() {
        let room = room();
        let (live, alpha) = with_person(&room, 520, 760);
        let mut background = Background::default();
        watch(&mut background, &live, &alpha, 60);
        // The outline is lost for a third of a second: the person is in the
        // picture with nothing marking them.
        watch(&mut background, &live, &vec![0u8; W * H], 10);
        watch(&mut background, &live, &alpha, 30);
        let plate = background.plate().unwrap();
        for (x, y) in [(640, 300), (560, 500), (720, 650)] {
            let kept = pixel(plate, x, y);
            assert!(
                kept[0] < 180 && kept[1] > 40,
                "the person's red is in the room at {x},{y}: {kept:?}"
            );
        }
        // And a frame known to be untrustworthy starts the wait over.
        let mut background = Background::default();
        for _ in 0..100 {
            watch(&mut background, &room, &vec![0u8; W * H], 15);
            background.distrust();
        }
        assert_eq!(background.seen(), 0.0);
    }

    #[test]
    fn a_change_of_light_reaches_the_part_that_cannot_be_seen() {
        let room = room();
        let nobody = vec![0u8; W * H];
        let mut background = Background::default();
        watch(&mut background, &room, &nobody, 40);
        // The person sits down, and over the next while the light comes up.
        for step in 0..=30 {
            let lit = adjusted(&room, 1.0 + 0.006 * step as f32, 0.4 * step as f32);
            let (live, alpha) = with_person(&lit, 520, 760);
            watch(&mut background, &live, &alpha, 6);
        }
        let lit = adjusted(&room, 1.18, 12.0);
        let (live, alpha) = with_person(&lit, 520, 760);
        watch(&mut background, &live, &alpha, 30);
        assert_eq!(
            background.health(),
            Health::Good,
            "error {}",
            background.error()
        );
        // What will be shown behind the person is the room in today's light,
        // though it was last seen in yesterday's.
        let correction = background.matching();
        let plate = background.plate().unwrap();
        for (x, y) in [(640, 300), (560, 500), (720, 650)] {
            let i = (y * W + x) * 3;
            let shown = correction.apply(&plate[i..i + 3]).map(|v| v as i32);
            assert!(
                close(shown, pixel(&lit, x, y), 6),
                "at {x},{y}: shown {shown:?}, the room is {:?}",
                pixel(&lit, x, y)
            );
        }
    }

    #[test]
    fn a_moved_webcam_is_noticed_and_the_room_learned_again() {
        let room = room();
        let nobody = vec![0u8; W * H];
        let mut background = Background::default();
        watch(&mut background, &room, &nobody, 40);
        assert_eq!(background.seen(), 1.0);
        // The webcam is turned to face something else entirely. For a moment
        // nothing happens: it might be something passing.
        let other = other_room();
        watch(&mut background, &other, &nobody, 15);
        assert_eq!(background.seen(), 1.0);
        // Nothing is learned while most of the picture is unlike the memory.
        assert_remembers(&background, &room, 0);
        // It stays that way, so the old room is forgotten.
        watch(&mut background, &other, &nobody, 20);
        assert_eq!(background.seen(), 0.0, "the old room should be forgotten");
        watch(&mut background, &other, &nobody, 40);
        assert_eq!(background.seen(), 1.0);
        assert_remembers(&background, &other, 0);
        assert_eq!(background.health(), Health::Good);
    }

    #[test]
    fn something_passing_through_does_not_make_it_forget_the_room() {
        let room = room();
        let nobody = vec![0u8; W * H];
        let mut background = Background::default();
        watch(&mut background, &room, &nobody, 40);
        // A large bright thing, a quarter of the picture, crosses in two
        // seconds. Nothing marks it as a person.
        for step in 0..60 {
            let mut live = room.clone();
            let left = step * 16;
            for y in 100..620 {
                for x in left..(left + 440).min(W) {
                    live[(y * W + x) * 3..][..3].copy_from_slice(&[250, 250, 240]);
                }
            }
            watch(&mut background, &live, &nobody, 1);
            assert_eq!(background.seen(), 1.0, "at step {step}");
        }
        // And once it has gone, the room is remembered as it is again, to
        // within what cannot be seen.
        watch(&mut background, &room, &nobody, 400);
        assert_remembers(&background, &room, UNSEEN as u8);
        assert_eq!(background.health(), Health::Good);
    }

    #[test]
    fn with_learning_off_only_a_photo_counts() {
        let room = room();
        let nobody = vec![0u8; W * H];
        let mut background = Background::default();
        background.set_learning(false);
        watch(&mut background, &room, &nobody, 60);
        assert_eq!(background.seen(), 0.0);

        background.set_plate(room.clone());
        assert_eq!(background.seen(), 1.0);
        assert!(
            !background.learning(),
            "a photo does not switch learning on"
        );
        // A different room is then reported, not learned.
        let other = other_room();
        watch(&mut background, &other, &nobody, 60);
        assert_eq!(
            background.health(),
            Health::NeedsRecapture,
            "error {}",
            background.error()
        );
        assert_remembers(&background, &room, 0);
    }

    #[test]
    fn a_photo_makes_the_whole_room_known_at_once() {
        let room = room();
        let mut background = Background::default();
        background.set_plate(room.clone());
        assert_eq!(background.seen(), 1.0);
        background.update(&room, &vec![0; W * H]);
        assert_eq!(background.health(), Health::Good);
        assert!(background.error() < 1.0, "error {}", background.error());
        assert_eq!(
            background.matching().apply(&[100, 150, 200]),
            [100, 150, 200]
        );
        background.clear();
        assert_eq!(background.seen(), 0.0);
        assert!(
            background.learning(),
            "forgetting the room does not switch learning off"
        );
    }

    #[test]
    fn a_change_of_exposure_is_matched_away() {
        let room = room();
        let brighter = adjusted(&room, 1.15, 12.0);
        let mut background = Background::default();
        background.set_learning(false);
        background.set_plate(room.clone());
        background.update(&brighter, &vec![0; W * H]);
        assert_eq!(
            background.health(),
            Health::Good,
            "error {}",
            background.error()
        );
        // The corrected memory now looks like the live picture.
        let i = (300 * W + 500) * 3;
        let fitted = background.matching().apply(&room[i..i + 3]);
        for c in 0..3 {
            assert!(
                (fitted[c] as i32 - brighter[i + c] as i32).abs() <= 3,
                "channel {c}: {fitted:?} vs {:?}",
                &brighter[i..i + 3]
            );
        }
    }

    #[test]
    fn the_person_is_left_out_of_the_comparison() {
        let room = room();
        let (live, alpha) = with_person(&room, 450, 850);
        let mut background = Background::default();
        background.set_plate(room);
        background.update(&live, &alpha);
        assert_eq!(
            background.health(),
            Health::Good,
            "error {}",
            background.error()
        );
    }

    /// Writes the guess for a room never seen behind a person to the folder
    /// named by `VANISHCAM_DUMP_FRAMES`, for looking at. Does nothing
    /// without it.
    #[test]
    fn a_guess_can_be_written_out() {
        let Some(folder) = std::env::var_os("VANISHCAM_DUMP_FRAMES").map(std::path::PathBuf::from)
        else {
            return;
        };
        std::fs::create_dir_all(&folder).unwrap();
        // A busier room than a plain wall: shelves and a window.
        let mut room = room();
        for y in 0..H {
            for x in 0..W {
                let i = (y * W + x) * 3;
                if (y / 90) % 2 == 0 && (x / 14) % 3 == 0 {
                    room[i..i + 3].copy_from_slice(&[
                        (60 + (x * 7) % 160) as u8,
                        (50 + (x * 13) % 120) as u8,
                        (70 + (x * 3) % 100) as u8,
                    ]);
                }
                if (500..800).contains(&x) && (80..300).contains(&y) {
                    room[i..i + 3].copy_from_slice(&[200, 215, 235]);
                }
            }
        }
        let (live, alpha) = with_person(&room, 520, 760);
        let mut background = Background::default();
        watch(&mut background, &live, &alpha, 60);
        let save = |name: &str, rgb: &[u8]| {
            image::RgbImage::from_raw(W as u32, H as u32, rgb.to_vec())
                .unwrap()
                .save(folder.join(name))
                .unwrap();
        };
        save("guess-live.png", &live);
        save("guess-room.png", &room);
        save("guess-plate.png", background.plate().unwrap());
    }

    #[test]
    fn capture_averages_its_frames() {
        let mut capture = Capture::default();
        assert_eq!(capture.finish(), None);
        capture.add(&vec![100u8; RGB_BYTES]);
        capture.add(&vec![110u8; RGB_BYTES]);
        capture.add(&vec![103u8; RGB_BYTES]);
        let plate = capture.finish().unwrap();
        assert!(plate.iter().all(|v| *v == 104), "{}", plate[0]);
        capture.reset();
        assert_eq!(capture.frames(), 0);
    }

    #[test]
    fn a_photo_survives_saving_and_loading_and_a_half_known_room_is_not_saved() {
        let path = std::env::temp_dir().join(format!(
            "vanishcam-test-{}-background.bin",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);

        // A room learned around a person is not written: only a photo is.
        let room = room();
        let (live, alpha) = with_person(&room, 520, 760);
        let mut learned = Background::default();
        watch(&mut learned, &live, &alpha, 60);
        learned.save(&path).unwrap();
        assert!(!path.exists());

        let mut background = Background::default();
        background.set_plate(room);
        background.save(&path).unwrap();

        let mut loaded = Background::default();
        assert!(loaded.load(&path).unwrap());
        assert!(
            loaded.plate() == background.plate(),
            "the photo should read back as it was written"
        );
        assert_eq!(loaded.seen(), 1.0);

        // Something that is not a saved background is ignored, not trusted.
        std::fs::write(&path, b"not a background").unwrap();
        assert!(!Background::default().load(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(!Background::default().load(&path).unwrap());
    }
}
