//! The particle dissolve: the body breaks into specks that drift away.
//!
//! The effect keeps nothing between frames. Where every speck is follows from
//! one number, how dissolved the person is (0 to 1), and from the speck's home
//! in the picture. That makes it exactly reversible: reappearing is the same
//! effect with the number running back down, and the specks land where the
//! person is now, even if they have moved.

use crate::frame::W;
use crate::mask::Bounds;

/// Which way the specks drift. The dissolve sweeps across the body from the
/// side they leave towards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    pub fn name(self) -> &'static str {
        match self {
            Direction::Up => "up",
            Direction::Down => "down",
            Direction::Left => "left",
            Direction::Right => "right",
        }
    }

    pub fn parse(text: &str) -> Option<Direction> {
        match text.trim().to_ascii_lowercase().as_str() {
            "up" => Some(Direction::Up),
            "down" => Some(Direction::Down),
            "left" => Some(Direction::Left),
            "right" => Some(Direction::Right),
            _ => None,
        }
    }

    /// The drift as a step in x and y.
    fn step(self) -> (f32, f32) {
        match self {
            Direction::Up => (0.0, -1.0),
            Direction::Down => (0.0, 1.0),
            Direction::Left => (-1.0, 0.0),
            Direction::Right => (1.0, 0.0),
        }
    }
}

/// The share of the transition one speck lives for, from letting go to gone.
const LIFE: f32 = 0.45;
/// Neighbouring pixels let go together in cells this size, which gives the
/// edge of the sweep its grain.
const CELL: usize = 4;
/// How far a speck travels in its life, in pixels.
const DRIFT: f32 = 260.0;

#[derive(Debug, Clone, Copy)]
pub struct Dissolve {
    pub direction: Direction,
    /// Roughly how many specks a whole person becomes.
    pub particles: usize,
}

/// A repeatable scatter of numbers from 0 to 1, one per position and channel.
#[inline]
fn scatter(x: usize, y: usize, channel: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA6B)
        ^ channel.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

impl Dissolve {
    /// When the bit of person at `(x, y)` lets go, on the 0-to-1 scale of the
    /// transition. Always early enough for its speck to finish by 1.
    #[inline]
    fn release(&self, x: usize, y: usize, bounds: Bounds) -> f32 {
        let (left, top, right, bottom) = bounds;
        let (width, height) = ((right - left).max(1) as f32, (bottom - top).max(1) as f32);
        // 0 at the edge the specks leave from, 1 at the far edge.
        let along = match self.direction {
            Direction::Up => (y.saturating_sub(top)) as f32 / height,
            Direction::Down => (bottom.saturating_sub(y)) as f32 / height,
            Direction::Left => (x.saturating_sub(left)) as f32 / width,
            Direction::Right => (right.saturating_sub(x)) as f32 / width,
        };
        let grain = scatter(x / CELL, y / CELL, 0);
        (along.clamp(0.0, 1.0) * 0.82 + grain * 0.18) * (1.0 - LIFE)
    }

    /// True while the bit of person at `(x, y)` has not let go yet.
    #[inline]
    pub fn still_there(&self, x: usize, y: usize, bounds: Bounds, dissolved: f32) -> bool {
        dissolved <= 0.0 || (dissolved < 1.0 && self.release(x, y, bounds) > dissolved)
    }

    /// The distance between specks that gives about `particles` of them for a
    /// person filling `bounds`.
    fn spacing(&self, bounds: Bounds) -> usize {
        let (left, top, right, bottom) = bounds;
        // A person fills a bit over half of the box around them.
        let area = ((right - left) * (bottom - top)) as f32 * 0.6;
        ((area / self.particles.max(1) as f32).sqrt().round() as usize).clamp(2, 16)
    }

    /// Draws the specks that are in flight onto `out`.
    ///
    /// Each takes its colour from `live` at its home, so the specks always
    /// match the person as they are now. `alpha` says where the person is.
    pub fn draw(&self, out: &mut [u8], live: &[u8], alpha: &[u8], bounds: Bounds, dissolved: f32) {
        if dissolved <= 0.0 || dissolved >= 1.0 {
            return;
        }
        let height = alpha.len() / W;
        let (left, top, right, bottom) = bounds;
        let spacing = self.spacing(bounds);
        let (dx, dy) = self.direction.step();
        // Sideways is at right angles to the drift.
        let (sx, sy) = (-dy, dx);

        for home_y in (top..bottom.min(height)).step_by(spacing) {
            for home_x in (left..right.min(W)).step_by(spacing) {
                if alpha[home_y * W + home_x] < 128 {
                    continue;
                }
                let age = (dissolved - self.release(home_x, home_y, bounds)) / LIFE;
                if age <= 0.0 || age >= 1.0 {
                    continue;
                }
                let (a, b, c) = (
                    scatter(home_x, home_y, 1),
                    scatter(home_x, home_y, 2),
                    scatter(home_x, home_y, 3),
                );
                // Specks start slowly and speed up, each at its own pace,
                // wandering sideways as they go.
                let travelled = age * age * DRIFT * (0.55 + 0.9 * a);
                let wander =
                    (age * 7.0 + b * std::f32::consts::TAU).sin() * age * 46.0 * (c - 0.5) * 2.0;
                let x = home_x as f32 + dx * travelled + sx * wander + (b - 0.5) * age * 30.0;
                let y = home_y as f32 + dy * travelled + sy * wander + (c - 0.5) * age * 30.0;

                // A speck starts the size of the gap it leaves and shrinks.
                let size = ((spacing as f32 * (1.0 - age * 0.7)).round() as usize).max(1);
                let strength = ((1.0 - age) * 256.0) as i32;
                let colour = &live[(home_y * W + home_x) * 3..][..3];
                let (x0, y0) = (x.round() as isize, y.round() as isize);
                for py in y0..y0 + size as isize {
                    if py < 0 || py >= height as isize {
                        continue;
                    }
                    for px in x0..x0 + size as isize {
                        if px < 0 || px >= W as isize {
                            continue;
                        }
                        let i = (py as usize * W + px as usize) * 3;
                        for channel in 0..3 {
                            let under = out[i + channel] as i32;
                            out[i + channel] = (under
                                + (((colour[channel] as i32 - under) * strength) >> 8))
                                as u8;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{H, RGB_BYTES};

    const BOUNDS: Bounds = (400, 100, 880, 700);

    fn dissolve(direction: Direction) -> Dissolve {
        Dissolve {
            direction,
            particles: 30_000,
        }
    }

    fn person() -> (Vec<u8>, Vec<u8>) {
        let mut live = vec![30u8; RGB_BYTES];
        let mut alpha = vec![0u8; W * H];
        for y in BOUNDS.1..BOUNDS.3 {
            for x in BOUNDS.0..BOUNDS.2 {
                live[(y * W + x) * 3..][..3].copy_from_slice(&[220, 180, 140]);
                alpha[y * W + x] = 255;
            }
        }
        (live, alpha)
    }

    fn remaining(effect: &Dissolve, dissolved: f32) -> f32 {
        let mut there = 0;
        let mut all = 0;
        for y in (BOUNDS.1..BOUNDS.3).step_by(7) {
            for x in (BOUNDS.0..BOUNDS.2).step_by(7) {
                all += 1;
                there += effect.still_there(x, y, BOUNDS, dissolved) as usize;
            }
        }
        there as f32 / all as f32
    }

    #[test]
    fn the_person_goes_steadily_and_completely() {
        let effect = dissolve(Direction::Up);
        assert_eq!(remaining(&effect, 0.0), 1.0);
        let steps: Vec<f32> = (1..=10)
            .map(|i| remaining(&effect, i as f32 / 10.0))
            .collect();
        assert!(
            steps.windows(2).all(|pair| pair[1] <= pair[0]),
            "should only shrink: {steps:?}"
        );
        assert!(
            steps[2] < 0.75 && steps[2] > 0.25,
            "about half-way through the sweep: {steps:?}"
        );
        // Everything has let go well before the end, leaving time for the last specks to fade.
        assert_eq!(steps[5], 0.0, "{steps:?}");
        assert_eq!(remaining(&effect, 1.0), 0.0);
    }

    #[test]
    fn the_sweep_starts_at_the_side_the_specks_leave_from() {
        let (x, y_top, y_bottom) = (640, BOUNDS.1 + 20, BOUNDS.3 - 20);
        // Drifting up: the top goes first.
        let up = dissolve(Direction::Up);
        assert!(!up.still_there(x, y_top, BOUNDS, 0.2) && up.still_there(x, y_bottom, BOUNDS, 0.2));
        // Drifting down: the bottom goes first.
        let down = dissolve(Direction::Down);
        assert!(
            down.still_there(x, y_top, BOUNDS, 0.2) && !down.still_there(x, y_bottom, BOUNDS, 0.2)
        );
        let (y, x_left, x_right) = (400, BOUNDS.0 + 20, BOUNDS.2 - 20);
        let left = dissolve(Direction::Left);
        assert!(
            !left.still_there(x_left, y, BOUNDS, 0.2) && left.still_there(x_right, y, BOUNDS, 0.2)
        );
        let right = dissolve(Direction::Right);
        assert!(
            right.still_there(x_left, y, BOUNDS, 0.2)
                && !right.still_there(x_right, y, BOUNDS, 0.2)
        );
    }

    #[test]
    fn nothing_is_drawn_before_or_after() {
        let (live, alpha) = person();
        let effect = dissolve(Direction::Up);
        for dissolved in [0.0, 1.0] {
            let mut out = vec![30u8; RGB_BYTES];
            effect.draw(&mut out, &live, &alpha, BOUNDS, dissolved);
            assert!(out.iter().all(|v| *v == 30), "at {dissolved}");
        }
    }

    #[test]
    fn specks_fly_in_the_chosen_direction_in_the_person_s_colour() {
        let (live, alpha) = person();
        let effect = dissolve(Direction::Up);
        let mut out = vec![30u8; RGB_BYTES];
        effect.draw(&mut out, &live, &alpha, BOUNDS, 0.3);

        let lit = |rows: std::ops::Range<usize>| -> usize {
            rows.map(|y| (0..W).filter(|x| out[(y * W + x) * 3] > 60).count())
                .sum()
        };
        let above = lit(0..BOUNDS.1);
        let below = lit(BOUNDS.3..H);
        assert!(
            above > 500,
            "specks should have risen above the person: {above}"
        );
        assert_eq!(below, 0, "none should fall below");
        // A speck is the person's colour, faded towards what is behind it.
        let speck = (0..BOUNDS.1 * W)
            .map(|i| &out[i * 3..i * 3 + 3])
            .max_by_key(|px| px[0])
            .unwrap();
        assert!(speck[0] > speck[1] && speck[1] > speck[2], "{speck:?}");
    }

    #[test]
    fn the_effect_is_the_same_every_time() {
        let (live, alpha) = person();
        let effect = dissolve(Direction::Right);
        let mut first = vec![30u8; RGB_BYTES];
        let mut second = vec![30u8; RGB_BYTES];
        effect.draw(&mut first, &live, &alpha, BOUNDS, 0.42);
        effect.draw(&mut second, &live, &alpha, BOUNDS, 0.42);
        assert_eq!(first, second);
    }

    #[test]
    fn the_number_of_specks_follows_the_setting() {
        let few = Dissolve {
            direction: Direction::Up,
            particles: 10_000,
        }
        .spacing(BOUNDS);
        let many = Dissolve {
            direction: Direction::Up,
            particles: 60_000,
        }
        .spacing(BOUNDS);
        assert!(few > many, "{few} vs {many}");
        let count =
            |spacing: usize| ((BOUNDS.2 - BOUNDS.0) / spacing) * ((BOUNDS.3 - BOUNDS.1) / spacing);
        // Within a factor of two of what was asked, for a box-shaped person.
        assert!((10_000..40_000).contains(&count(few)), "{}", count(few));
        assert!((60_000..200_000).contains(&count(many)), "{}", count(many));
    }

    #[test]
    fn directions_have_names() {
        for direction in [
            Direction::Up,
            Direction::Down,
            Direction::Left,
            Direction::Right,
        ] {
            assert_eq!(Direction::parse(direction.name()), Some(direction));
        }
        assert_eq!(Direction::parse(" UP "), Some(Direction::Up));
        assert_eq!(Direction::parse("sideways"), None);
    }
}
