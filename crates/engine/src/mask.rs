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
    /// Running totals for the blur.
    line: Vec<f32>,
    /// Where the last mask was, so that only that much has to be wiped.
    drawn: Option<Bounds>,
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
            line: Vec::with_capacity(MW + 128),
            drawn: None,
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
            *value = ((*value - 0.15) * (1.0 / 0.3)).clamp(0.0, 1.0);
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
        self.drawn = None;
    }

    /// Averages the model's mask down to the working size.
    fn shrink(&mut self, mask: &[f32], mask_w: usize, mask_h: usize) {
        if mask_w.is_multiple_of(MW) && mask_h.is_multiple_of(MH) && mask_w / MW == mask_h / MH {
            // A whole number of the model's pixels to each of ours: average them.
            let step = mask_w / MW;
            let share = 1.0 / (step * step) as f32;
            for y in 0..MH {
                let out = &mut self.low[y * MW..][..MW];
                out.fill(0.0);
                for row in 0..step {
                    let line = &mask[(y * step + row) * mask_w..][..mask_w];
                    for (slot, group) in out.iter_mut().zip(line.chunks_exact(step)) {
                        *slot += group.iter().sum::<f32>();
                    }
                }
                for slot in out {
                    *slot *= share;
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
    ///
    /// Reaching `radius` to each side would mean looking at every neighbour
    /// of every pixel. Instead the reach is built up in a few passes of three
    /// looks each: a pixel, and the ones a step to either side. A first pass
    /// with a step of one reaches one; a pass with a step of up to twice the
    /// reach so far, plus one, adds that step without leaving a gap. Passes
    /// go across first, then down, and each is a plain sweep over whole rows,
    /// which the processor does many values at a time.
    fn dilate(&mut self, radius: usize) {
        if radius == 0 {
            return;
        }
        // Across: within each row. Reaching past the far edge adds nothing.
        let (across, down) = (radius.min(MW - 1), radius.min(MH - 1));
        let (radius, mut reach) = (across, 0);
        while reach < radius {
            let step = (2 * reach + 1).min(radius - reach);
            for (out, row) in self
                .scratch
                .as_chunks_mut::<MW>()
                .0
                .iter_mut()
                .zip(self.low.as_chunks::<MW>().0)
            {
                out.copy_from_slice(row);
                for (slot, left) in out[step..].iter_mut().zip(&row[..MW - step]) {
                    *slot = slot.max(*left);
                }
                for (slot, right) in out[..MW - step].iter_mut().zip(&row[step..]) {
                    *slot = slot.max(*right);
                }
                // A step that lands outside the row still stands for the
                // values between there and the edge: the edge value holds
                // those.
                let (first, last) = (row[0], row[MW - 1]);
                for slot in &mut out[..step] {
                    *slot = slot.max(first);
                }
                for slot in &mut out[MW - step..] {
                    *slot = slot.max(last);
                }
            }
            std::mem::swap(&mut self.low, &mut self.scratch);
            reach += step;
        }
        // Down: whole rows against the rows a step above and below.
        let (radius, mut reach) = (down, 0);
        while reach < radius {
            let step = (2 * reach + 1).min(radius - reach);
            for y in 0..MH {
                let out = &mut self.scratch[y * MW..][..MW];
                out.copy_from_slice(&self.low[y * MW..][..MW]);
                // As above: a step past the top or bottom takes the edge row.
                let above = y.saturating_sub(step);
                for (slot, above) in out.iter_mut().zip(&self.low[above * MW..][..MW]) {
                    *slot = slot.max(*above);
                }
                let below = (y + step).min(MH - 1);
                for (slot, below) in out.iter_mut().zip(&self.low[below * MW..][..MW]) {
                    *slot = slot.max(*below);
                }
            }
            std::mem::swap(&mut self.low, &mut self.scratch);
            reach += step;
        }
    }

    /// Softens the edge with a box blur of `radius` working pixels: each
    /// value becomes the average of those within `radius` of it, across and
    /// then down. Running totals keep the cost the same however far the
    /// reach, and at the edges the average is of what is there.
    fn blur(&mut self, radius: usize) {
        let whole = 1.0 / (2 * radius + 1) as f32;
        // Across: `line[i]` is the total of the first `i` values of the row.
        let line = &mut self.line;
        for (out, row) in self
            .scratch
            .as_chunks_mut::<MW>()
            .0
            .iter_mut()
            .zip(self.low.as_chunks::<MW>().0)
        {
            line.clear();
            line.push(0.0);
            let mut total = 0.0;
            for value in row {
                total += *value;
                line.push(total);
            }
            for (x, slot) in out.iter_mut().enumerate() {
                let (from, to) = (x.saturating_sub(radius), (x + radius + 1).min(MW));
                let sum = line[to] - line[from];
                *slot = if to - from == 2 * radius + 1 {
                    sum * whole
                } else {
                    sum / (to - from) as f32
                };
            }
        }
        // Down: one row of running totals, a row added and a row dropped at
        // each step.
        line.clear();
        line.resize(MW, 0.0);
        for y in 0..radius.min(MH) {
            for (total, value) in line.iter_mut().zip(&self.scratch[y * MW..][..MW]) {
                *total += *value;
            }
        }
        for y in 0..MH {
            if y + radius < MH {
                for (total, value) in line
                    .iter_mut()
                    .zip(&self.scratch[(y + radius) * MW..][..MW])
                {
                    *total += *value;
                }
            }
            if y > radius {
                for (total, value) in line
                    .iter_mut()
                    .zip(&self.scratch[(y - radius - 1) * MW..][..MW])
                {
                    *total -= *value;
                }
            }
            let rows = (y + radius + 1).min(MH) - y.saturating_sub(radius);
            let share = if rows == 2 * radius + 1 {
                whole
            } else {
                1.0 / rows as f32
            };
            for (slot, total) in self.low[y * MW..][..MW].iter_mut().zip(line.iter()) {
                *slot = *total * share;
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
    ///
    /// Each picture pixel sits between four working pixels and is a mix of
    /// them. The mixing is done in whole numbers, a row at a time: first the
    /// two working rows are mixed into one, then that one is stretched
    /// across. Between two working pixels lie exactly four picture pixels,
    /// always in the same four places, so the stretching needs no looking up.
    fn enlarge(&mut self) {
        // Wipe where the last mask was, not the whole picture.
        if let Some((left, top, right, bottom)) = self.drawn.take() {
            for y in top..bottom {
                self.alpha[y * W + left..y * W + right].fill(0);
            }
        }
        let Some((left, top, right, bottom)) = self.bounds else {
            return;
        };
        self.drawn = self.bounds;
        const _: () = assert!(SCALE == 4, "the four places below are for a scale of four");
        // How far each of the four picture pixels between two working pixels
        // lies towards the second, out of 256.
        const ALONG: [u32; 4] = [32, 96, 160, 224];
        let (first, last) = (left / SCALE, right / SCALE);

        let mut mixed = [0u32; MW + 1];
        for y in top..bottom {
            let fy = ((y as f32 + 0.5) / SCALE as f32 - 0.5).max(0.0);
            let y0 = (fy as usize).min(MH - 1);
            let y1 = (y0 + 1).min(MH - 1);
            let down = ((fy - y0 as f32) * 256.0) as u32;
            let (row0, row1) = (&self.low[y0 * MW..][..MW], &self.low[y1 * MW..][..MW]);
            // The two rows mixed, each value out of 255 times 256.
            let from = first.saturating_sub(1);
            for x in from..last {
                mixed[x] =
                    (row0[x] * 255.0) as u32 * (256 - down) + (row1[x] * 255.0) as u32 * down;
            }
            // Past the last working pixel there is nothing to mix towards.
            if last < MW {
                mixed[last] =
                    (row0[last] * 255.0) as u32 * (256 - down) + (row1[last] * 255.0) as u32 * down;
            } else {
                mixed[last] = mixed[last - 1];
            }

            let out = &mut self.alpha[y * W..][..W];
            // The two picture pixels left of the first working pixel's
            // middle: at the very edge they take its value, otherwise they
            // lie between it and the working pixel before.
            if first == 0 {
                out[0] = (mixed[0] >> 8) as u8;
                out[1] = out[0];
            } else {
                let (a, b) = (mixed[first - 1], mixed[first]);
                out[left] = ((a * (256 - ALONG[2]) + b * ALONG[2]) >> 16) as u8;
                out[left + 1] = ((a * (256 - ALONG[3]) + b * ALONG[3]) >> 16) as u8;
            }
            // Then four at a time, between each working pixel and the next.
            for cell in first..last - 1 {
                let (a, b) = (mixed[cell], mixed[cell + 1]);
                let four = &mut out[cell * SCALE + 2..cell * SCALE + 6];
                for (slot, along) in four.iter_mut().zip(ALONG) {
                    *slot = ((a * (256 - along) + b * along) >> 16) as u8;
                }
            }
            // And the two right of the last working pixel's middle.
            let (a, b) = (mixed[last - 1], mixed[last]);
            out[right - 2] = ((a * (256 - ALONG[0]) + b * ALONG[0]) >> 16) as u8;
            out[right - 1] = ((a * (256 - ALONG[1]) + b * ALONG[1]) >> 16) as u8;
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

    /// A working mask with blobs, gradients and values at every edge and
    /// corner, so a mistake at any of them shows.
    fn busy() -> Vec<f32> {
        let mut low = vec![0.0f32; MW * MH];
        let mut seed = 12345u32;
        for _ in 0..40 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let (x, y) = ((seed >> 8) as usize % MW, (seed >> 20) as usize % MH);
            low[y * MW + x] = ((seed >> 4) % 100) as f32 / 99.0;
        }
        for y in 60..120 {
            for x in 100..200 {
                low[y * MW + x] = ((x - 100) as f32 / 100.0).max(0.3);
            }
        }
        for (x, y) in [(0, 0), (MW - 1, 0), (0, MH - 1), (MW - 1, MH - 1)] {
            low[y * MW + x] = 0.9;
        }
        low
    }

    /// The plain way to push an edge out: look at every neighbour.
    fn plain_dilate(low: &[f32], radius: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; MW * MH];
        for y in 0..MH {
            for x in 0..MW {
                let mut best = 0.0f32;
                for yy in y.saturating_sub(radius)..(y + radius + 1).min(MH) {
                    for xx in x.saturating_sub(radius)..(x + radius + 1).min(MW) {
                        best = best.max(low[yy * MW + xx]);
                    }
                }
                out[y * MW + x] = best;
            }
        }
        out
    }

    /// The plain way to blur: average every neighbour, across then down.
    fn plain_blur(low: &[f32], radius: usize) -> Vec<f32> {
        let mut across = vec![0.0f32; MW * MH];
        for y in 0..MH {
            for x in 0..MW {
                let (a, b) = (x.saturating_sub(radius), (x + radius + 1).min(MW));
                across[y * MW + x] =
                    (a..b).map(|xx| low[y * MW + xx]).sum::<f32>() / (b - a) as f32;
            }
        }
        let mut out = vec![0.0f32; MW * MH];
        for y in 0..MH {
            for x in 0..MW {
                let (a, b) = (y.saturating_sub(radius), (y + radius + 1).min(MH));
                out[y * MW + x] =
                    (a..b).map(|yy| across[yy * MW + x]).sum::<f32>() / (b - a) as f32;
            }
        }
        out
    }

    /// The plain way to stretch the working mask to picture size: every
    /// picture pixel mixed from the four working pixels around it.
    fn plain_enlarge(low: &[f32], bounds: Bounds) -> Vec<u8> {
        let (left, top, right, bottom) = bounds;
        let mut alpha = vec![0u8; W * H];
        for y in top..bottom {
            let fy = ((y as f32 + 0.5) / SCALE as f32 - 0.5).max(0.0);
            let y0 = (fy as usize).min(MH - 1);
            let y1 = (y0 + 1).min(MH - 1);
            let wy = fy - y0 as f32;
            for x in left..right {
                let fx = ((x as f32 + 0.5) / SCALE as f32 - 0.5).max(0.0);
                let x0 = (fx as usize).min(MW - 1);
                let x1 = (x0 + 1).min(MW - 1);
                let wx = fx - x0 as f32;
                let above = low[y0 * MW + x0] + (low[y0 * MW + x1] - low[y0 * MW + x0]) * wx;
                let below = low[y1 * MW + x0] + (low[y1 * MW + x1] - low[y1 * MW + x0]) * wx;
                alpha[y * W + x] = ((above + (below - above) * wy) * 255.0) as u8;
            }
        }
        alpha
    }

    #[test]
    fn the_quick_steps_give_what_the_plain_ones_give() {
        // Pushing the edge out, at every reach in use and beyond.
        for radius in [1, 2, 3, 4, 5, 8, 12, 19] {
            let mut maker = MaskMaker {
                low: busy(),
                ..Default::default()
            };
            maker.dilate(radius);
            assert!(
                maker.low == plain_dilate(&busy(), radius),
                "dilate by {radius} differs"
            );
        }
        // A reach wider than the picture: the largest value, everywhere.
        let mut maker = MaskMaker {
            low: busy(),
            ..Default::default()
        };
        maker.dilate(400);
        let largest = busy().into_iter().fold(0.0, f32::max);
        assert!(maker.low.iter().all(|value| *value == largest));
        // Softening.
        for radius in [1, 2, 5, 10] {
            let mut maker = MaskMaker {
                low: busy(),
                ..Default::default()
            };
            maker.blur(radius);
            let plain = plain_blur(&busy(), radius);
            let worst = maker
                .low
                .iter()
                .zip(&plain)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(worst < 1e-4, "blur by {radius} is off by {worst}");
        }
        // Stretching to picture size, for masks that touch every edge and
        // masks that touch none.
        let mut inner = vec![0.0f32; MW * MH];
        for y in 37..91 {
            for x in 111..112 {
                inner[y * MW + x] = 0.8;
            }
            for x in 150..233 {
                inner[y * MW + x] = (x + y) as f32 % 7.0 / 6.0;
            }
        }
        for low in [busy(), plain_blur(&plain_dilate(&busy(), 6), 2), inner] {
            let mut maker = MaskMaker {
                low: low.clone(),
                ..Default::default()
            };
            maker.find_bounds();
            maker.enlarge();
            let plain = plain_enlarge(&low, maker.bounds.expect("there is a mask"));
            let worst = maker
                .alpha
                .iter()
                .zip(&plain)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(
                worst <= 2,
                "the stretched mask is off by {worst} levels out of 255"
            );
            // Where the mask is solid it must stay solid, which is what
            // keeps the person hidden, and where there is none there must
            // be none, which is what the room is learned from.
            for (quick, plain) in maker.alpha.iter().zip(&plain) {
                assert!(
                    *plain < 255 || *quick >= 254,
                    "a solid pixel came out as {quick}"
                );
                assert!(
                    *plain > 0 || *quick == 0,
                    "an empty pixel came out as {quick}"
                );
            }
        }
    }

    #[test]
    fn a_smaller_mask_leaves_nothing_of_the_last_one_behind() {
        let mut maker = MaskMaker::default();
        maker.update(&block(100, 100, 1100, 700), W, H, 16, 8);
        assert_eq!(maker.alpha[400 * W + 200], 255);
        // The person steps out. The mask fades over a few frames, then
        // every pixel of it must be back to nothing.
        let nobody = vec![0.0f32; W * H];
        for _ in 0..40 {
            maker.update(&nobody, W, H, 16, 8);
        }
        assert!(maker.bounds.is_none());
        assert!(
            maker.alpha.iter().all(|a| *a == 0),
            "some of the old mask is still there"
        );
        // And a small person after a large one is only the small one.
        maker.update(&block(100, 100, 1100, 700), W, H, 16, 8);
        maker.clear();
        maker.update(&block(600, 300, 700, 400), W, H, 16, 8);
        assert_eq!(maker.alpha[350 * W + 650], 255);
        assert_eq!(maker.alpha[150 * W + 150], 0);
    }

    #[test]
    fn a_half_size_mask_from_the_model_gives_the_same_as_a_full_size_one() {
        let full = block(400, 200, 900, 720);
        // The same rectangle at half size.
        let (hw, hh) = (W / 2, H / 2);
        let mut half = vec![0.0f32; hw * hh];
        for y in 100..hh {
            half[y * hw + 200..y * hw + 450].fill(1.0);
        }
        let (mut a, mut b) = (MaskMaker::default(), MaskMaker::default());
        a.update(&full, W, H, 16, 8);
        b.update(&half, hw, hh, 16, 8);
        assert!(a.alpha == b.alpha);
        assert_eq!(a.bounds, b.bounds);
        assert!((a.coverage - b.coverage).abs() < 1e-6);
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
