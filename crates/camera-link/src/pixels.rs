//! Pixel format helpers shared by both sides.
//!
//! NV12 is what the Windows camera stack prefers: a full-size brightness (Y)
//! plane followed by a half-size plane of interleaved colour (U, V) pairs.
//! Conversions use the BT.601 "studio range" most webcams use.

/// Bytes in one NV12 frame of this size.
pub const fn nv12_len(width: usize, height: usize) -> usize {
    width * height * 3 / 2
}

#[inline]
fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8
}

#[inline]
fn rgb_to_u(r: i32, g: i32, b: i32) -> u8 {
    (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8
}

#[inline]
fn rgb_to_v(r: i32, g: i32, b: i32) -> u8 {
    (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8
}

/// The NV12 bytes for one RGB colour: `(y, u, v)`.
pub fn rgb_to_yuv(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    (rgb_to_y(r, g, b), rgb_to_u(r, g, b), rgb_to_v(r, g, b))
}

/// Converts packed RGB (3 bytes per pixel, top row first) to NV12.
///
/// `width` and `height` must be even.
pub fn rgb_to_nv12(rgb: &[u8], width: usize, height: usize, out: &mut [u8]) {
    assert!(
        width.is_multiple_of(2) && height.is_multiple_of(2),
        "size must be even"
    );
    assert_eq!(rgb.len(), width * height * 3, "rgb has the wrong size");
    assert_eq!(out.len(), nv12_len(width, height), "out has the wrong size");
    let (y_plane, uv_plane) = out.split_at_mut(width * height);

    for (row, y_row) in rgb
        .chunks_exact(width * 3)
        .zip(y_plane.chunks_exact_mut(width))
    {
        for (px, y) in row.as_chunks::<3>().0.iter().zip(y_row.iter_mut()) {
            *y = rgb_to_y(px[0] as i32, px[1] as i32, px[2] as i32);
        }
    }

    for (block_row, uv_row) in uv_plane.chunks_exact_mut(width).enumerate() {
        let top = &rgb[(block_row * 2) * width * 3..][..width * 3];
        let bottom = &rgb[(block_row * 2 + 1) * width * 3..][..width * 3];
        for (block, uv) in uv_row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let i = block * 6;
            let r =
                (top[i] as i32 + top[i + 3] as i32 + bottom[i] as i32 + bottom[i + 3] as i32) / 4;
            let g = (top[i + 1] as i32
                + top[i + 4] as i32
                + bottom[i + 1] as i32
                + bottom[i + 4] as i32)
                / 4;
            let b = (top[i + 2] as i32
                + top[i + 5] as i32
                + bottom[i + 2] as i32
                + bottom[i + 5] as i32)
                / 4;
            uv[0] = rgb_to_u(r, g, b);
            uv[1] = rgb_to_v(r, g, b);
        }
    }
}

/// Converts NV12 to BGRA (the layout Windows calls RGB32), top row first.
///
/// `stride` is the number of bytes from one output row to the next.
pub fn nv12_to_bgra(nv12: &[u8], width: usize, height: usize, out: &mut [u8], stride: usize) {
    assert!(stride >= width * 4, "stride is too small");
    assert!(
        out.len() >= stride * (height - 1) + width * 4,
        "out is too small"
    );
    // Safety: the checks above keep every row inside `out`.
    unsafe { nv12_to_bgra_raw(nv12, width, height, out.as_mut_ptr(), stride as isize) }
}

/// Like [`nv12_to_bgra`], writing through a raw pointer with a signed pitch,
/// as Media Foundation hands out for locked buffers.
///
/// # Safety
/// Every row `dst + y * pitch` for `y < height` must have `width * 4` writable bytes.
pub unsafe fn nv12_to_bgra_raw(
    nv12: &[u8],
    width: usize,
    height: usize,
    dst: *mut u8,
    pitch: isize,
) {
    assert_eq!(
        nv12.len(),
        nv12_len(width, height),
        "nv12 has the wrong size"
    );
    let (y_plane, uv_plane) = nv12.split_at(width * height);
    for y in 0..height {
        let y_row = &y_plane[y * width..][..width];
        let uv_row = &uv_plane[(y / 2) * width..][..width];
        // Safety: guaranteed by the caller.
        let row =
            unsafe { core::slice::from_raw_parts_mut(dst.offset(y as isize * pitch), width * 4) };
        for x in 0..width {
            let c = y_row[x] as i32 - 16;
            let d = uv_row[x & !1] as i32 - 128;
            let e = uv_row[x | 1] as i32 - 128;
            let r = (298 * c + 409 * e + 128) >> 8;
            let g = (298 * c - 100 * d - 208 * e + 128) >> 8;
            let b = (298 * c + 516 * d + 128) >> 8;
            let px = &mut row[x * 4..x * 4 + 4];
            px[0] = b.clamp(0, 255) as u8;
            px[1] = g.clamp(0, 255) as u8;
            px[2] = r.clamp(0, 255) as u8;
            px[3] = 255;
        }
    }
}

/// Copies a tightly packed NV12 frame into a buffer whose rows are `pitch`
/// bytes apart. The colour plane follows the brightness plane at the same pitch.
///
/// # Safety
/// `dst` must have `pitch * height * 3 / 2` writable bytes and `pitch >= width`.
pub unsafe fn copy_nv12_pitched(
    nv12: &[u8],
    width: usize,
    height: usize,
    dst: *mut u8,
    pitch: usize,
) {
    assert_eq!(
        nv12.len(),
        nv12_len(width, height),
        "nv12 has the wrong size"
    );
    assert!(pitch >= width, "pitch is too small");
    if pitch == width {
        // Safety: guaranteed by the caller.
        unsafe { core::ptr::copy_nonoverlapping(nv12.as_ptr(), dst, nv12.len()) };
        return;
    }
    for (row_index, row) in nv12.chunks_exact(width).enumerate() {
        // Safety: guaranteed by the caller; there are height * 3 / 2 rows.
        unsafe { core::ptr::copy_nonoverlapping(row.as_ptr(), dst.add(row_index * pitch), width) };
    }
}

/// The plain card the camera shows when no frames are arriving: a dark picture
/// with a soft bar that slides, so it is visibly alive and never the raw webcam.
pub fn placeholder_nv12(out: &mut [u8], width: usize, height: usize, tick: u64) {
    assert_eq!(out.len(), nv12_len(width, height), "out has the wrong size");
    let (y_plane, uv_plane) = out.split_at_mut(width * height);
    y_plane.fill(28);
    uv_plane.fill(128);

    let bar_w = width / 6;
    let bar_h = (height / 90).max(4);
    let track = width / 2;
    let left = (width - track) / 2;
    let top = height / 2 - bar_h / 2;
    let period = (track - bar_w) as u64 * 2;
    let phase = (tick * 6) % period.max(1);
    let offset = if phase < period / 2 {
        phase
    } else {
        period - phase
    } as usize;

    for y in top..top + bar_h {
        let row = &mut y_plane[y * width..][..width];
        row[left..left + track].fill(48);
        row[left + offset..left + offset + bar_w].fill(150);
    }
}

/// True when the picture is the plain card of [`placeholder_nv12`]: dark all
/// over except for the one bar across the middle.
pub fn looks_like_placeholder(nv12: &[u8], width: usize, height: usize) -> bool {
    if nv12.len() < nv12_len(width, height) {
        return false;
    }
    // A scatter of points above and below the bar.
    let rows = [height / 10, height / 4, height * 3 / 4, height * 9 / 10];
    rows.iter().all(|&y| {
        (0..16).all(|i| {
            let x = width / 32 + i * width / 16;
            nv12[y * width + x].abs_diff(28) <= 3
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_placeholder_is_recognised_and_other_pictures_are_not() {
        let (w, h) = (1280, 720);
        let mut frame = vec![0u8; nv12_len(w, h)];
        placeholder_nv12(&mut frame, w, h, 17);
        assert!(looks_like_placeholder(&frame, w, h));
        frame[..w * h].fill(120);
        assert!(!looks_like_placeholder(&frame, w, h));
        assert!(!looks_like_placeholder(&frame[..100], w, h));
    }

    #[test]
    fn primary_colours_convert_to_the_expected_values() {
        assert_eq!(rgb_to_yuv(255, 255, 255), (235, 128, 128));
        assert_eq!(rgb_to_yuv(0, 0, 0), (16, 128, 128));
        let (y, u, v) = rgb_to_yuv(255, 0, 0);
        assert!((80..=83).contains(&y) && (88..=92).contains(&u) && v >= 238);
    }

    #[test]
    fn rgb_survives_a_round_trip_through_nv12() {
        let (w, h) = (16, 8);
        let colours = [
            [200u8, 30, 40],
            [20, 180, 60],
            [30, 40, 220],
            [128, 128, 128],
        ];
        // 2x2 blocks of one colour each, so chroma averaging loses nothing.
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let c = colours[((x / 2) + (y / 2)) % colours.len()];
                rgb[(y * w + x) * 3..][..3].copy_from_slice(&c);
            }
        }
        let mut nv12 = vec![0u8; nv12_len(w, h)];
        rgb_to_nv12(&rgb, w, h, &mut nv12);
        let stride = w * 4 + 8;
        let mut bgra = vec![0u8; stride * h];
        nv12_to_bgra(&nv12, w, h, &mut bgra, stride);
        for y in 0..h {
            for x in 0..w {
                let want = &rgb[(y * w + x) * 3..][..3];
                let got = &bgra[y * stride + x * 4..][..4];
                for (a, b) in [(want[0], got[2]), (want[1], got[1]), (want[2], got[0])] {
                    assert!(
                        (a as i32 - b as i32).abs() <= 3,
                        "pixel {x},{y}: {want:?} vs {got:?}"
                    );
                }
                assert_eq!(got[3], 255);
            }
        }
    }

    #[test]
    fn pitched_copy_keeps_rows_apart() {
        let (w, h) = (8, 4);
        let nv12: Vec<u8> = (0..nv12_len(w, h) as u8).collect();
        let pitch = 12;
        let mut dst = vec![0xEEu8; pitch * h * 3 / 2];
        unsafe { copy_nv12_pitched(&nv12, w, h, dst.as_mut_ptr(), pitch) };
        for row in 0..h * 3 / 2 {
            assert_eq!(&dst[row * pitch..][..w], &nv12[row * w..][..w]);
            assert!(dst[row * pitch + w..(row + 1) * pitch]
                .iter()
                .all(|b| *b == 0xEE));
        }
    }

    #[test]
    fn the_placeholder_moves_and_stays_dark() {
        let (w, h) = (1280, 720);
        let mut a = vec![0u8; nv12_len(w, h)];
        let mut b = vec![0u8; nv12_len(w, h)];
        placeholder_nv12(&mut a, w, h, 0);
        placeholder_nv12(&mut b, w, h, 20);
        assert_ne!(a, b);
        let mean = a[..w * h].iter().map(|v| *v as u64).sum::<u64>() / (w * h) as u64;
        assert!(mean < 40, "placeholder should be dark, mean {mean}");
    }
}
