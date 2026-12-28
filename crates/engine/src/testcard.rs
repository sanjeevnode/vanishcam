//! A moving test card, drawn straight into NV12.
//!
//! It exists to prove the camera path end to end before any vision is built:
//! eight colour bars that are easy to recognise, a white line that sweeps
//! across so a frozen picture is obvious, and a row of squares that counts
//! frames in binary.

use vanishcam_camera_link::pixels::{nv12_len, rgb_to_yuv};

/// The bars, left to right, as RGB. Brightness falls from each bar to the next,
/// which is what [`looks_like_test_card`] checks.
pub const BARS: [[u8; 3]; 8] = [
    [255, 255, 255],
    [255, 255, 0],
    [0, 255, 255],
    [0, 255, 0],
    [255, 0, 255],
    [255, 0, 0],
    [0, 0, 255],
    [0, 0, 0],
];

/// Number of counter squares along the bottom.
pub const COUNTER_BITS: usize = 16;

/// An NV12 picture being drawn.
struct Canvas<'a> {
    out: &'a mut [u8],
    width: usize,
    height: usize,
}

impl Canvas<'_> {
    /// Fills a rectangle with one colour, given as `(y, u, v)`.
    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, yuv: (u8, u8, u8)) {
        let (width, height) = (self.width, self.height);
        let (y_plane, uv_plane) = self.out.split_at_mut(width * height);
        let (x1, y1) = ((x + w).min(width), (y + h).min(height));
        for row in y..y1 {
            y_plane[row * width + x..row * width + x1].fill(yuv.0);
        }
        for row in y / 2..y1.div_ceil(2) {
            for col in x / 2..x1.div_ceil(2) {
                if col * 2 + 1 < width && row < height / 2 {
                    uv_plane[row * width + col * 2] = yuv.1;
                    uv_plane[row * width + col * 2 + 1] = yuv.2;
                }
            }
        }
    }
}

/// Draws frame number `frame` of the test card.
pub fn render_nv12(out: &mut [u8], width: usize, height: usize, frame: u64) {
    assert_eq!(out.len(), nv12_len(width, height), "out has the wrong size");
    let mut canvas = Canvas { out, width, height };
    let bar_w = width / BARS.len();
    for (i, rgb) in BARS.iter().enumerate() {
        let w = if i == BARS.len() - 1 {
            width - bar_w * i
        } else {
            bar_w
        };
        canvas.fill(i * bar_w, 0, w, height, rgb_to_yuv(rgb[0], rgb[1], rgb[2]));
    }

    // Counter squares on a dark strip along the bottom.
    let strip_h = height / 9;
    let strip_y = height - strip_h;
    canvas.fill(0, strip_y, width, strip_h, rgb_to_yuv(24, 24, 24));
    let cell = width / (COUNTER_BITS * 2 + 1);
    let size = cell.min(strip_h * 2 / 3) & !1;
    for bit in 0..COUNTER_BITS {
        let on = (frame >> (COUNTER_BITS - 1 - bit)) & 1 == 1;
        let colour = if on {
            rgb_to_yuv(240, 240, 240)
        } else {
            rgb_to_yuv(70, 70, 70)
        };
        let x = cell + bit * 2 * cell;
        canvas.fill(
            x & !1,
            (strip_y + (strip_h - size) / 2) & !1,
            size,
            size,
            colour,
        );
    }

    // The sweeping line, in the upper part only so it never hides the counter.
    let line_w = (width / 160).max(4) & !1;
    let x = ((frame as usize * 8) % (width - line_w)) & !1;
    canvas.fill(x, 0, line_w, strip_y, rgb_to_yuv(255, 255, 255));
}

/// Mean brightness of a small square centred on each bar, a third of the way
/// down. `luma` gives the brightness of one pixel, so any format can be checked.
pub fn bar_brightness_by(
    luma: impl Fn(usize, usize) -> u8,
    width: usize,
    height: usize,
) -> [u8; 8] {
    let bar_w = width / BARS.len();
    let cy = height / 3;
    let mut out = [0u8; 8];
    for (i, slot) in out.iter_mut().enumerate() {
        let cx = i * bar_w + bar_w / 2;
        let mut sum = 0u32;
        let mut n = 0u32;
        for y in cy - 4..cy + 4 {
            for x in cx - 4..cx + 4 {
                sum += luma(x, y) as u32;
                n += 1;
            }
        }
        *slot = (sum / n) as u8;
    }
    out
}

/// True when the picture has the test card's bars: brightness falling from
/// left to right, from near white to near black.
///
/// The sweeping line can sit on one bar's sample point, so one bar may be
/// brighter than expected; the check allows for that.
pub fn looks_like_test_card_by(
    luma: impl Fn(usize, usize) -> u8,
    width: usize,
    height: usize,
) -> bool {
    let got = bar_brightness_by(luma, width, height);
    let want: Vec<u8> = BARS
        .iter()
        .map(|c| rgb_to_yuv(c[0], c[1], c[2]).0)
        .collect();
    let matching = got
        .iter()
        .zip(&want)
        .filter(|(g, w)| (**g as i32 - **w as i32).abs() <= 24)
        .count();
    matching >= BARS.len() - 1
}

/// Reads the frame counter back from the squares along the bottom.
pub fn read_counter_by(luma: impl Fn(usize, usize) -> u8, width: usize, height: usize) -> u64 {
    let strip_h = height / 9;
    let strip_y = height - strip_h;
    let cell = width / (COUNTER_BITS * 2 + 1);
    let size = cell.min(strip_h * 2 / 3) & !1;
    let mut value = 0u64;
    for bit in 0..COUNTER_BITS {
        let x = ((cell + bit * 2 * cell) & !1) + size / 2;
        let y = ((strip_y + (strip_h - size) / 2) & !1) + size / 2;
        value = (value << 1) | u64::from(luma(x, y) > 128);
    }
    value
}

/// [`bar_brightness_by`] for an NV12 picture.
pub fn bar_brightness(nv12: &[u8], width: usize, height: usize) -> [u8; 8] {
    bar_brightness_by(|x, y| nv12[y * width + x], width, height)
}

/// [`looks_like_test_card_by`] for an NV12 picture.
pub fn looks_like_test_card(nv12: &[u8], width: usize, height: usize) -> bool {
    nv12.len() >= width * height
        && looks_like_test_card_by(|x, y| nv12[y * width + x], width, height)
}

/// [`read_counter_by`] for an NV12 picture.
pub fn read_counter(nv12: &[u8], width: usize, height: usize) -> u64 {
    read_counter_by(|x, y| nv12[y * width + x], width, height)
}

/// Brightness of one pixel of a BGRA picture (the layout Windows calls RGB32)
/// stored top row first with `stride` bytes per row.
pub fn bgra_luma(bgra: &[u8], stride: usize, x: usize, y: usize) -> u8 {
    let px = &bgra[y * stride + x * 4..][..3];
    rgb_to_yuv(px[2], px[1], px[0]).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanishcam_camera_link::{FRAME_BYTES, HEIGHT, WIDTH};

    const W: usize = WIDTH as usize;
    const H: usize = HEIGHT as usize;

    #[test]
    fn the_card_is_recognised() {
        let mut frame = vec![0u8; FRAME_BYTES];
        for n in [0u64, 1, 37, 159, 5000] {
            render_nv12(&mut frame, W, H, n);
            assert!(
                looks_like_test_card(&frame, W, H),
                "frame {n}: {:?}",
                bar_brightness(&frame, W, H)
            );
        }
    }

    #[test]
    fn other_pictures_are_not_the_card() {
        let mut frame = vec![0u8; FRAME_BYTES];
        assert!(!looks_like_test_card(&frame, W, H));
        frame[..W * H].fill(128);
        assert!(!looks_like_test_card(&frame, W, H));
        vanishcam_camera_link::pixels::placeholder_nv12(&mut frame, W, H, 3);
        assert!(!looks_like_test_card(&frame, W, H));
    }

    #[test]
    fn the_counter_reads_back() {
        let mut frame = vec![0u8; FRAME_BYTES];
        for n in [0u64, 1, 2, 255, 12345, 65535] {
            render_nv12(&mut frame, W, H, n);
            assert_eq!(read_counter(&frame, W, H), n);
        }
    }

    #[test]
    fn the_card_is_recognised_after_conversion_to_bgra() {
        let mut frame = vec![0u8; FRAME_BYTES];
        let mut bgra = vec![0u8; W * H * 4];
        for n in [3u64, 777] {
            render_nv12(&mut frame, W, H, n);
            vanishcam_camera_link::pixels::nv12_to_bgra(&frame, W, H, &mut bgra, W * 4);
            assert!(looks_like_test_card_by(
                |x, y| bgra_luma(&bgra, W * 4, x, y),
                W,
                H
            ));
            assert_eq!(
                read_counter_by(|x, y| bgra_luma(&bgra, W * 4, x, y), W, H),
                n
            );
        }
    }

    #[test]
    fn successive_frames_differ() {
        let mut a = vec![0u8; FRAME_BYTES];
        let mut b = vec![0u8; FRAME_BYTES];
        render_nv12(&mut a, W, H, 10);
        render_nv12(&mut b, W, H, 11);
        assert_ne!(a, b);
    }
}
