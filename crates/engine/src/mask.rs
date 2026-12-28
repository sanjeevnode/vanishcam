//! Turning the model's outline into the mask the compositor uses.
//!
//! The model gives one number per pixel: how sure it is that the pixel is a
//! person. Its outline is coarse, and hair comes out half-sure. For vanishing
//! that is fine, because the mask can simply be grown: covering a little too
//! much is invisible when the saved background behind it is right, while
//! covering too little leaves bits of a person floating in the room.
//!
//! All the work is done at a quarter of the picture's size, which is plenty
//! for a soft edge and keeps it cheap.

use crate::frame::{H, W};

/// The mask is worked on at a quarter size.
const SCALE: usize = 4;
pub const MW: usize = W / SCALE;
pub const MH: usize = H / SCALE;

/// A box in picture coordinates: left, top, right, bottom (right and bottom
/// are one past the end).
pub type Bounds = (usize, usize, usize, usize);

pub struct MaskMaker {
    low: Vec<f32>,
    scratch: Vec<f32>,
    previous: Vec<f32>,
    /// One byte per picture pixel: 0 is room, 255 is person.
    pub alpha: Vec<u8>,
    /// How much of the picture the person covers, 0 to 1, before growing.
    pub coverage: f32,
    /// The box around the grown mask, if there is a person.
    pub bounds: Option<Bounds>,
}

impl Default for MaskMaker {
    fn default() -> Self {
        MaskMaker {
            low: vec![0.0; MW * MH],
            scratch: vec![0.0; MW * MH],
            previous: vec![0.0; MW * MH],
            alpha: vec![0; W * H],
            coverage: 0.0,
            bounds: None,
        }
    }
}

impl MaskMaker {
    /// Takes the model's mask for one frame and rebuilds `alpha`.
    ///
    /// `grow` and `soften` are in picture pixels: how far past the model's
    /// outline the mask stays solid, and roughly how wide the fade beyond
    /// that is on each side of its middle.
    pub fn update(
        &mut self,
        mask: &[f32],
        mask_w: usize,
        mask_h: usize,
        grow: usize,
        soften: usize,
    ) {
        if mask.len() != mask_w * mask_h || mask_w == 0 || mask_h == 0 {
            self.clear();
            return;
        }
        self.shrink(mask, mask_w, mask_h);

        // The model is rarely sure at the edges. Count a pixel as person from
        // quite low confidence, so hair and fingers are in.
        let mut covered = 0usize;
        for value in &mut self.low {
            if *value > 0.5 {
                covered += 1;
            }
            *value = ((*value - 0.15) / 0.3).clamp(0.0, 1.0);
        }
        self.coverage = covered as f32 / self.low.len() as f32;

        // A mask that flickers shows the person through the gaps. Let it grow
        // at once but shrink slowly.
        for (value, previous) in self.low.iter_mut().zip(&mut self.previous) {
            *value = value.max(*previous * 0.6);
            *previous = *value;
        }

        // Two passes of a box blur reach twice its radius. Push the edge out
        // by that much more than asked, so the mask is still solid `grow`
        // pixels beyond the model's outline and only fades after that.
        // Otherwise the softening would eat into the person and leave a
        // faint outline of them in the room.
        let radius = (soften / SCALE).max(1);
        self.dilate(grow.div_ceil(SCALE) + 2 * radius);
        self.blur(radius);
        self.blur(radius);
        self.find_bounds();
        self.enlarge();
    }

    /// Forgets the mask, as when no frame could be analysed.
    pub fn clear(&mut self) {
        self.low.fill(0.0);
        self.previous.fill(0.0);
        self.alpha.fill(0);
        self.coverage = 0.0;
        self.bounds = None;
    }

    /// Averages the model's mask down to the working size.
    fn shrink(&mut self, mask: &[f32], mask_w: usize, mask_h: usize) {
        if (mask_w, mask_h) == (W, H) {
            for y in 0..MH {
                for x in 0..MW {
                    let mut sum = 0.0;
                    for row in 0..SCALE {
                        let start = (y * SCALE + row) * W + x * SCALE;
                        sum += mask[start..start + SCALE].iter().sum::<f32>();
                    }
                    self.low[y * MW + x] = sum / (SCALE * SCALE) as f32;
                }
            }
        } else {
            // Any other size: take the nearest value.
            for y in 0..MH {
                let sy = (y * mask_h / MH).min(mask_h - 1);
                for x in 0..MW {
                    let sx = (x * mask_w / MW).min(mask_w - 1);
                    self.low[y * MW + x] = mask[sy * mask_w + sx];
                }
            }
        }
    }

    /// Pushes the edge out by `radius` working pixels.
    fn dilate(&mut self, radius: usize) {
        if radius == 0 {
            return;
        }
        for y in 0..MH {
            let row = &self.low[y * MW..][..MW];
            for x in 0..MW {
                let (a, b) = (x.saturating_sub(radius), (x + radius + 1).min(MW));
                self.scratch[y * MW + x] = row[a..b].iter().copied().fold(0.0, f32::max);
            }
        }
        for x in 0..MW {
            for y in 0..MH {
                let (a, b) = (y.saturating_sub(radius), (y + radius + 1).min(MH));
                let mut best = 0.0f32;
                for yy in a..b {
                    best = best.max(self.scratch[yy * MW + x]);
                }
                self.low[y * MW + x] = best;
            }
        }
    }

    /// Softens the edge with a box blur of `radius` working pixels.
    fn blur(&mut self, radius: usize) {
        for y in 0..MH {
            let row = &self.low[y * MW..][..MW];
            for x in 0..MW {
                let (a, b) = (x.saturating_sub(radius), (x + radius + 1).min(MW));
                self.scratch[y * MW + x] = row[a..b].iter().sum::<f32>() / (b - a) as f32;
            }
        }
        for x in 0..MW {
            for y in 0..MH {
                let (a, b) = (y.saturating_sub(radius), (y + radius + 1).min(MH));
                let mut sum = 0.0;
                for yy in a..b {
                    sum += self.scratch[yy * MW + x];
                }
                self.low[y * MW + x] = sum / (b - a) as f32;
            }
        }
    }

    fn find_bounds(&mut self) {
        let (mut left, mut top, mut right, mut bottom) = (MW, MH, 0, 0);
        for y in 0..MH {
            for x in 0..MW {
                if self.low[y * MW + x] > 0.02 {
                    left = left.min(x);
                    right = right.max(x + 1);
                    top = top.min(y);
                    bottom = bottom.max(y + 1);
                }
            }
        }
        self.bounds = (right > left && bottom > top).then_some((
            left * SCALE,
            top * SCALE,
            right * SCALE,
            bottom * SCALE,
        ));
    }

    /// Stretches the working mask back to picture size, smoothly.
    fn enlarge(&mut self) {
        let Some((left, top, right, bottom)) = self.bounds else {
            self.alpha.fill(0);
            return;
        };
        self.alpha.fill(0);
        // Each picture pixel sits between four working pixels; mix them.
        for y in top..bottom {
            let fy = ((y as f32 + 0.5) / SCALE as f32 - 0.5).max(0.0);
            let y0 = (fy as usize).min(MH - 1);
            let y1 = (y0 + 1).min(MH - 1);
            let wy = fy - y0 as f32;
            let (row0, row1) = (&self.low[y0 * MW..][..MW], &self.low[y1 * MW..][..MW]);
            let out = &mut self.alpha[y * W..][..W];
            for (x, slot) in out.iter_mut().enumerate().take(right).skip(left) {
                let fx = ((x as f32 + 0.5) / SCALE as f32 - 0.5).max(0.0);
                let x0 = (fx as usize).min(MW - 1);
                let x1 = (x0 + 1).min(MW - 1);
                let wx = fx - x0 as f32;
                let above = row0[x0] + (row0[x1] - row0[x0]) * wx;
                let below = row1[x0] + (row1[x1] - row1[x0]) * wx;
                *slot = ((above + (below - above) * wy) * 255.0) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model mask with a sure rectangle of person in the middle.
    fn block(left: usize, top: usize, right: usize, bottom: usize) -> Vec<f32> {
        let mut mask = vec![0.0; W * H];
        for y in top..bottom {
            mask[y * W + left..y * W + right].fill(1.0);
        }
        mask
    }

    #[test]
    fn an_empty_room_gives_an_empty_mask() {
        let mut maker = MaskMaker::default();
        maker.update(&vec![0.0; W * H], W, H, 16, 12);
        assert_eq!(maker.coverage, 0.0);
        assert_eq!(maker.bounds, None);
        assert!(maker.alpha.iter().all(|a| *a == 0));
    }

    #[test]
    fn the_mask_covers_the_person_and_a_margin() {
        let mut maker = MaskMaker::default();
        maker.update(&block(400, 200, 800, 600), W, H, 16, 8);
        assert!(
            (maker.coverage - 0.1736).abs() < 0.01,
            "coverage {}",
            maker.coverage
        );
        let at = |x: usize, y: usize| maker.alpha[y * W + x];
        // Solid inside, and still solid some way outside the model's edge:
        // nothing of the person may show through.
        assert_eq!(at(600, 400), 255);
        assert_eq!(
            at(400, 400),
            255,
            "the model's own edge must be fully covered"
        );
        assert!(
            at(388, 400) >= 250,
            "and so must a margin beyond it: {}",
            at(388, 400)
        );
        // Clear well away from the person.
        assert_eq!(at(300, 400), 0);
        assert_eq!(at(600, 100), 0);
        // The edge fades rather than stepping.
        let edge: Vec<u8> = (340..400).map(|x| at(x, 400)).collect();
        assert!(
            edge.windows(2).all(|pair| pair[1] >= pair[0]),
            "edge should rise steadily: {edge:?}"
        );
        assert!(
            edge.iter().any(|a| (30..220).contains(a)),
            "edge should have in-between values: {edge:?}"
        );

        let (left, top, right, bottom) = maker.bounds.unwrap();
        assert!(left < 400 && top < 200 && right > 800 && bottom > 600);
        assert!(left > 300 && top > 100 && right < 900 && bottom < 700);
    }

    #[test]
    fn a_mask_shrinks_slowly_so_it_cannot_flicker() {
        let mut maker = MaskMaker::default();
        maker.update(&block(400, 200, 800, 600), W, H, 16, 12);
        // The model loses the person for one frame.
        maker.update(&vec![0.0; W * H], W, H, 16, 12);
        assert!(
            maker.alpha[400 * W + 600] > 100,
            "one missed frame must not uncover the person"
        );
        // After a while of nothing, the mask is gone.
        for _ in 0..30 {
            maker.update(&vec![0.0; W * H], W, H, 16, 12);
        }
        assert_eq!(maker.bounds, None);
    }

    #[test]
    fn a_mask_of_another_size_is_accepted() {
        let mut maker = MaskMaker::default();
        let (mw, mh) = (256, 144);
        let mut mask = vec![0.0; mw * mh];
        for y in 40..100 {
            mask[y * mw + 100..y * mw + 160].fill(1.0);
        }
        maker.update(&mask, mw, mh, 16, 12);
        assert_eq!(maker.alpha[(350) * W + 650], 255);
        assert_eq!(maker.alpha[50 * W + 100], 0);
    }

    #[test]
    fn a_wrong_sized_mask_clears_instead_of_panicking() {
        let mut maker = MaskMaker::default();
        maker.update(&block(400, 200, 800, 600), W, H, 16, 12);
        maker.update(&[0.5; 10], 100, 100, 16, 12);
        assert_eq!(maker.bounds, None);
    }
}
