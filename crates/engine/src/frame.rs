//! Pictures as the engine handles them: packed RGB, top row first, always
//! 1280×720. Whatever a webcam delivers is fitted into that once, on the way in.

use vanishcam_camera_link::{HEIGHT, WIDTH};

pub const W: usize = WIDTH as usize;
pub const H: usize = HEIGHT as usize;
/// Bytes in one RGB picture.
pub const RGB_BYTES: usize = W * H * 3;

/// Where a source picture lands inside the 1280×720 frame when its shape is
/// kept: `(left, top, width, height)`. A 4:3 webcam gets black bars at the sides.
pub fn fitted_rect(src_w: usize, src_h: usize) -> (usize, usize, usize, usize) {
    if src_w == 0 || src_h == 0 {
        return (0, 0, W, H);
    }
    // Compare src_w / src_h with W / H without dividing.
    let (w, h) = if src_w * H >= src_h * W {
        (W, (src_h * W / src_w).max(1))
    } else {
        ((src_w * H / src_h).max(1), H)
    };
    let (w, h) = (w.min(W) & !1, h.min(H) & !1);
    ((W - w) / 2, (H - h) / 2, w, h)
}

/// Fits a picture of any size into `out`, keeping its shape and filling the
/// rest with black. `pixel(x, y)` returns the source pixel as `[r, g, b]`.
pub fn fit_into(
    out: &mut [u8],
    src_w: usize,
    src_h: usize,
    pixel: impl Fn(usize, usize) -> [u8; 3],
) {
    assert_eq!(out.len(), RGB_BYTES, "out has the wrong size");
    let (left, top, w, h) = fitted_rect(src_w, src_h);
    if (w, h) != (W, H) {
        out.fill(0);
    }
    if src_w == 0 || src_h == 0 {
        return;
    }
    // Nearest source column for each output column, worked out once.
    let columns: Vec<usize> = (0..w)
        .map(|x| ((x * 2 + 1) * src_w / (w * 2)).min(src_w - 1))
        .collect();
    for y in 0..h {
        let sy = ((y * 2 + 1) * src_h / (h * 2)).min(src_h - 1);
        let row = &mut out[((top + y) * W + left) * 3..][..w * 3];
        for (px, &sx) in row.as_chunks_mut::<3>().0.iter_mut().zip(&columns) {
            *px = pixel(sx, sy);
        }
    }
}

/// Fits a BGRA picture (the layout Windows calls RGB32) into `out`.
///
/// # Safety
/// Every row `scanline + y * pitch` for `y < src_h` must hold `src_w * 4`
/// readable bytes. `pitch` is negative when the bottom row is stored first.
pub unsafe fn fit_bgra_into(
    out: &mut [u8],
    scanline: *const u8,
    pitch: isize,
    src_w: usize,
    src_h: usize,
) {
    fit_into(out, src_w, src_h, |x, y| {
        // Safety: guaranteed by the caller; x < src_w and y < src_h.
        let px = unsafe { scanline.offset(y as isize * pitch).add(x * 4) };
        unsafe { [*px.add(2), *px.add(1), *px] }
    });
}

/// Fits a packed RGB picture into `out`.
pub fn fit_rgb_into(out: &mut [u8], rgb: &[u8], src_w: usize, src_h: usize) {
    assert_eq!(rgb.len(), src_w * src_h * 3, "rgb has the wrong size");
    if (src_w, src_h) == (W, H) {
        out.copy_from_slice(rgb);
        return;
    }
    fit_into(out, src_w, src_h, |x, y| {
        let i = (y * src_w + x) * 3;
        [rgb[i], rgb[i + 1], rgb[i + 2]]
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_pictures_fill_the_frame() {
        assert_eq!(fitted_rect(1280, 720), (0, 0, 1280, 720));
        assert_eq!(fitted_rect(1920, 1080), (0, 0, 1280, 720));
        assert_eq!(fitted_rect(640, 360), (0, 0, 1280, 720));
    }

    #[test]
    fn other_shapes_keep_their_shape() {
        // 4:3 gets bars at the sides, a tall picture wider ones.
        assert_eq!(fitted_rect(640, 480), (160, 0, 960, 720));
        assert_eq!(fitted_rect(640, 960), (400, 0, 480, 720));
        // Wider than 16:9 gets bars above and below.
        assert_eq!(fitted_rect(2560, 1080), (0, 90, 1280, 540));
    }

    #[test]
    fn a_fitted_picture_is_centred_on_black() {
        let (sw, sh) = (4, 4);
        let red = vec![[200u8, 10, 10]; sw * sh].concat();
        let mut out = vec![9u8; RGB_BYTES];
        fit_rgb_into(&mut out, &red, sw, sh);
        let at = |x: usize, y: usize| &out[(y * W + x) * 3..][..3];
        assert_eq!(at(0, 360), [0, 0, 0]);
        assert_eq!(at(W - 1, 360), [0, 0, 0]);
        assert_eq!(at(640, 0), [200, 10, 10]);
        assert_eq!(at(640, H - 1), [200, 10, 10]);
    }

    #[test]
    fn bgra_is_read_in_either_row_order() {
        // Two rows: top blue, bottom green, stored as BGRA.
        let top_down: Vec<u8> = [[255u8, 0, 0, 255]; 2]
            .concat()
            .into_iter()
            .chain([[0u8, 255, 0, 255]; 2].concat())
            .collect();
        let mut out = vec![0u8; RGB_BYTES];
        unsafe { fit_bgra_into(&mut out, top_down.as_ptr(), 8, 2, 2) };
        assert_eq!(
            &out[(10 * W + 640) * 3..][..3],
            [0, 0, 255],
            "top should be blue"
        );
        assert_eq!(
            &out[((H - 10) * W + 640) * 3..][..3],
            [0, 255, 0],
            "bottom should be green"
        );

        // The same memory read bottom row first shows the picture flipped.
        unsafe { fit_bgra_into(&mut out, top_down.as_ptr().add(8), -8, 2, 2) };
        assert_eq!(&out[(10 * W + 640) * 3..][..3], [0, 255, 0]);
    }
}
