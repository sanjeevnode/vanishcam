//! A plain card with a few words on it.
//!
//! Shown by the camera when there is no picture to show: no webcam, the
//! webcam is busy, files are missing. An app's camera preview is the one
//! place the person is sure to be looking, so that is where the reason goes.

use crate::frame::{H, W};

const fn glyph(rows: [&str; 7]) -> [u8; 7] {
    let mut bits = [0u8; 7];
    let mut row = 0;
    while row < 7 {
        let text = rows[row].as_bytes();
        let mut column = 0;
        while column < 5 {
            if text[column] == b'#' {
                bits[row] |= 1 << (4 - column);
            }
            column += 1;
        }
        row += 1;
    }
    bits
}

/// A 5×7 dot letter for each character the cards use. Anything else is a gap.
#[rustfmt::skip]
const fn letter(c: u8) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        b'A' => glyph([".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"]),
        b'B' => glyph(["####.", "#...#", "#...#", "####.", "#...#", "#...#", "####."]),
        b'C' => glyph([".###.", "#...#", "#....", "#....", "#....", "#...#", ".###."]),
        b'D' => glyph(["####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####."]),
        b'E' => glyph(["#####", "#....", "#....", "####.", "#....", "#....", "#####"]),
        b'F' => glyph(["#####", "#....", "#....", "####.", "#....", "#....", "#...."]),
        b'G' => glyph([".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###."]),
        b'H' => glyph(["#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"]),
        b'I' => glyph([".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."]),
        b'J' => glyph(["..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##.."]),
        b'K' => glyph(["#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#"]),
        b'L' => glyph(["#....", "#....", "#....", "#....", "#....", "#....", "#####"]),
        b'M' => glyph(["#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#"]),
        b'N' => glyph(["#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#"]),
        b'O' => glyph([".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."]),
        b'P' => glyph(["####.", "#...#", "#...#", "####.", "#....", "#....", "#...."]),
        b'Q' => glyph([".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#"]),
        b'R' => glyph(["####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#"]),
        b'S' => glyph([".####", "#....", "#....", ".###.", "....#", "....#", "####."]),
        b'T' => glyph(["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."]),
        b'U' => glyph(["#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."]),
        b'V' => glyph(["#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#.."]),
        b'W' => glyph(["#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#"]),
        b'X' => glyph(["#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#"]),
        b'Y' => glyph(["#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#.."]),
        b'Z' => glyph(["#####", "....#", "...#.", "..#..", ".#...", "#....", "#####"]),
        b'0' => glyph([".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."]),
        b'1' => glyph(["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."]),
        b'2' => glyph([".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"]),
        b'3' => glyph(["####.", "....#", "....#", ".###.", "....#", "....#", "####."]),
        b'4' => glyph(["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."]),
        b'5' => glyph(["#####", "#....", "####.", "....#", "....#", "#...#", ".###."]),
        b'6' => glyph([".###.", "#....", "#....", "####.", "#...#", "#...#", ".###."]),
        b'7' => glyph(["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."]),
        b'8' => glyph([".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."]),
        b'9' => glyph([".###.", "#...#", "#...#", ".####", "....#", "....#", ".###."]),
        b'.' => glyph([".....", ".....", ".....", ".....", ".....", ".##..", ".##.."]),
        b',' => glyph([".....", ".....", ".....", ".....", ".##..", "..#..", ".#..."]),
        b':' => glyph([".....", ".##..", ".##..", ".....", ".##..", ".##..", "....."]),
        b'-' => glyph([".....", ".....", ".....", "#####", ".....", ".....", "....."]),
        b'\'' | b'`' => glyph(["..#..", "..#..", ".....", ".....", ".....", ".....", "....."]),
        b'"' => glyph([".#.#.", ".#.#.", ".....", ".....", ".....", ".....", "....."]),
        b'/' => glyph(["....#", "....#", "...#.", "..#..", ".#...", "#....", "#...."]),
        b'!' => glyph(["..#..", "..#..", "..#..", "..#..", "..#..", ".....", "..#.."]),
        b'?' => glyph([".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#.."]),
        _ => [0; 7],
    }
}

/// Columns one character takes, gap included, at scale 1.
const ADVANCE: usize = 6;

/// How wide `text` is, in pixels, at `scale`.
pub fn text_width(text: &str, scale: usize) -> usize {
    (text.chars().count() * ADVANCE).saturating_sub(1) * scale
}

/// Writes `text` onto a packed RGB picture, its top-left corner at `(x, y)`.
/// Anything past the picture's edge is left off.
pub fn draw_text(rgb: &mut [u8], x: usize, y: usize, scale: usize, colour: [u8; 3], text: &str) {
    let height = rgb.len() / (W * 3);
    for (index, c) in text.chars().enumerate() {
        let bits = letter(if c.is_ascii() { c as u8 } else { b'?' });
        let left = x + index * ADVANCE * scale;
        for (row, line) in bits.iter().enumerate() {
            for column in 0..5 {
                if line & (1 << (4 - column)) == 0 {
                    continue;
                }
                for py in y + row * scale..(y + (row + 1) * scale).min(height) {
                    for px in left + column * scale..(left + (column + 1) * scale).min(W) {
                        rgb[(py * W + px) * 3..][..3].copy_from_slice(&colour);
                    }
                }
            }
        }
    }
}

/// Breaks `text` into lines of at most `width` characters, at spaces.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

const BACKDROP: [u8; 3] = [22, 24, 28];
const TITLE: [u8; 3] = [236, 238, 242];
const WORDS: [u8; 3] = [168, 174, 184];
const RULE: [u8; 3] = [86, 132, 255];

/// Draws a card: the name, a line under it, and the message below.
pub fn render(rgb: &mut [u8], message: &str) {
    assert_eq!(rgb.len(), W * H * 3, "rgb has the wrong size");
    for px in rgb.as_chunks_mut::<3>().0 {
        *px = BACKDROP;
    }
    let lines = wrap(message, 44);
    let (title_scale, scale) = (9, 4);
    let line_height = 7 * scale + 18;
    let block = 7 * title_scale + 34 + 44 + lines.len() * line_height;
    let mut y = H.saturating_sub(block) / 2;

    let title = "VANISHCAM";
    draw_text(
        rgb,
        (W - text_width(title, title_scale)) / 2,
        y,
        title_scale,
        TITLE,
        title,
    );
    y += 7 * title_scale + 34;
    for row in y..y + 4 {
        for px in rgb[(row * W + W / 2 - 60) * 3..(row * W + W / 2 + 60) * 3]
            .as_chunks_mut::<3>()
            .0
        {
            *px = RULE;
        }
    }
    y += 44;
    for line in &lines {
        let width = text_width(line, scale);
        draw_text(rgb, W.saturating_sub(width) / 2, y, scale, WORDS, line);
        y += line_height;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_letter_and_digit_has_a_shape_and_no_two_are_the_same() {
        let all: Vec<u8> = (b'A'..=b'Z').chain(b'0'..=b'9').collect();
        for (i, a) in all.iter().enumerate() {
            assert_ne!(letter(*a), [0; 7], "{} has no shape", *a as char);
            for b in &all[i + 1..] {
                // The letter O and the digit 0 differ by the stroke through the zero.
                assert_ne!(
                    letter(*a),
                    letter(*b),
                    "{} and {} look the same",
                    *a as char,
                    *b as char
                );
            }
        }
        assert_eq!(letter(b'a'), letter(b'A'), "small letters use the capitals");
        assert_eq!(letter(b' '), [0; 7]);
    }

    #[test]
    fn long_messages_wrap_at_spaces() {
        let lines = wrap("the quick brown fox jumps over the lazy dog", 16);
        assert_eq!(lines, ["the quick brown", "fox jumps over", "the lazy dog"]);
        assert!(wrap("", 10).is_empty());
        // A word longer than the line is kept whole rather than lost.
        assert_eq!(
            wrap("a supercalifragilistic word", 8),
            ["a", "supercalifragilistic", "word"]
        );
    }

    #[test]
    fn a_card_has_words_on_a_dark_backdrop() {
        let mut rgb = vec![0u8; W * H * 3];
        render(
            &mut rgb,
            "No webcam was found. Plug one in, or run `vanishcam webcams`.",
        );
        let pixels = rgb.as_chunks::<3>().0;
        assert_eq!(pixels[0], BACKDROP);
        assert_eq!(pixels[W * H - 1], BACKDROP);
        let title = pixels.iter().filter(|px| **px == TITLE).count();
        let words = pixels.iter().filter(|px| **px == WORDS).count();
        assert!(
            title > 5_000 && words > 5_000,
            "title {title}, words {words}"
        );
        // Mostly backdrop: a card, not a wall of text.
        assert!(pixels.iter().filter(|px| **px == BACKDROP).count() > W * H * 8 / 10);
    }

    #[test]
    fn text_past_the_edge_is_cut_off_not_a_crash() {
        let mut rgb = vec![0u8; W * H * 3];
        draw_text(&mut rgb, W - 20, H - 10, 6, TITLE, "EDGE");
        draw_text(&mut rgb, 0, 0, 4, TITLE, "héllo");
    }

    /// Writes a card to the folder named by `VANISHCAM_DUMP_FRAMES`, for
    /// looking at. Does nothing without it.
    #[test]
    fn a_card_can_be_written_out() {
        let Some(folder) = std::env::var_os("VANISHCAM_DUMP_FRAMES").map(std::path::PathBuf::from)
        else {
            return;
        };
        std::fs::create_dir_all(&folder).unwrap();
        let mut rgb = vec![0u8; W * H * 3];
        render(&mut rgb, "Another app is using the webcam \"HD Webcam\". In that app, choose the VanishCam camera instead: 0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ . , : - ' / ! ?");
        image::RgbImage::from_raw(W as u32, H as u32, rgb)
            .unwrap()
            .save(folder.join("card.png"))
            .unwrap();
    }
}
