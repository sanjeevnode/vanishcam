//! Putting the output picture together.
//!
//! | How dissolved | What the output shows |
//! |---|---|
//! | 0: visible | The live picture, untouched |
//! | In between | Live where the person has not let go yet, the saved background where they have, and the specks in flight |
//! | 1: invisible | Live outside the mask, the saved background inside it |
//!
//! Outside the mask the room is always live, so a clock keeps ticking and the
//! light follows the day.

use crate::background::Background;
use crate::effects::particles::Dissolve;
use crate::frame::W;
use crate::mask::Bounds;

/// Writes the output picture for one frame into `out`.
pub fn compose(
    out: &mut [u8],
    live: &[u8],
    alpha: &[u8],
    bounds: Option<Bounds>,
    background: &Background,
    dissolved: f32,
    effect: &Dissolve,
) {
    out.copy_from_slice(live);
    let (Some(bounds), Some(plate)) = (bounds, background.plate()) else {
        return;
    };
    if dissolved <= 0.0 {
        return;
    }
    let correction = background.matching();
    let (left, top, right, bottom) = bounds;
    let in_transition = dissolved < 1.0;

    for y in top..bottom {
        let row = y * W;
        for x in left..right {
            let cover = alpha[row + x] as i32;
            if cover == 0 || (in_transition && effect.still_there(x, y, bounds, dissolved)) {
                continue;
            }
            let i = (row + x) * 3;
            let room = correction.apply(&plate[i..i + 3]);
            if cover == 255 {
                out[i..i + 3].copy_from_slice(&room);
            } else {
                // The soft edge: part room as it was, part room as it is.
                for channel in 0..3 {
                    let now = out[i + channel] as i32;
                    out[i + channel] = (now + (((room[channel] as i32 - now) * cover) >> 8)) as u8;
                }
            }
        }
    }
    if in_transition {
        effect.draw(out, live, alpha, bounds, dissolved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::particles::Direction;
    use crate::frame::{H, RGB_BYTES};

    const PERSON: Bounds = (500, 200, 780, 720);
    const EFFECT: Dissolve = Dissolve {
        direction: Direction::Up,
        particles: 30_000,
    };

    /// A grey room, the same room with a red person in it, and the mask.
    fn scene() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let room = vec![90u8; RGB_BYTES];
        let mut live = room.clone();
        let mut alpha = vec![0u8; W * H];
        for y in PERSON.1..PERSON.3 {
            for x in PERSON.0..PERSON.2 {
                live[(y * W + x) * 3..][..3].copy_from_slice(&[200, 40, 40]);
                alpha[y * W + x] = 255;
            }
        }
        (room, live, alpha)
    }

    fn background_of(room: &[u8]) -> Background {
        let mut background = Background::default();
        background.set_plate(room.to_vec());
        background
    }

    #[test]
    fn visible_is_the_live_picture() {
        let (room, live, alpha) = scene();
        let mut out = vec![0u8; RGB_BYTES];
        compose(
            &mut out,
            &live,
            &alpha,
            Some(PERSON),
            &background_of(&room),
            0.0,
            &EFFECT,
        );
        assert_eq!(out, live);
    }

    #[test]
    fn invisible_is_the_empty_room() {
        let (room, live, alpha) = scene();
        let mut out = vec![0u8; RGB_BYTES];
        compose(
            &mut out,
            &live,
            &alpha,
            Some(PERSON),
            &background_of(&room),
            1.0,
            &EFFECT,
        );
        assert_eq!(out, room, "the person should be gone without a trace");
    }

    #[test]
    fn without_a_background_the_person_stays() {
        let (_, live, alpha) = scene();
        let mut out = vec![0u8; RGB_BYTES];
        compose(
            &mut out,
            &live,
            &alpha,
            Some(PERSON),
            &Background::default(),
            1.0,
            &EFFECT,
        );
        assert_eq!(out, live);
    }

    #[test]
    fn the_room_outside_the_mask_stays_live() {
        let (room, mut live, alpha) = scene();
        // Something in the room changes after the background was captured.
        live[(50 * W + 50) * 3..][..3].copy_from_slice(&[10, 250, 10]);
        let mut out = vec![0u8; RGB_BYTES];
        compose(
            &mut out,
            &live,
            &alpha,
            Some(PERSON),
            &background_of(&room),
            1.0,
            &EFFECT,
        );
        assert_eq!(&out[(50 * W + 50) * 3..][..3], [10, 250, 10]);
    }

    #[test]
    fn half_way_shows_some_person_some_room_and_specks() {
        let (room, live, alpha) = scene();
        let mut out = vec![0u8; RGB_BYTES];
        compose(
            &mut out,
            &live,
            &alpha,
            Some(PERSON),
            &background_of(&room),
            0.25,
            &EFFECT,
        );
        let share = |rows: std::ops::Range<usize>, wanted: fn(&[u8]) -> bool| {
            let width = PERSON.2 - PERSON.0;
            let hits: usize = rows
                .clone()
                .map(|y| {
                    (PERSON.0..PERSON.2)
                        .filter(|x| wanted(&out[(y * W + x) * 3..][..3]))
                        .count()
                })
                .sum();
            hits as f32 / (rows.len() * width) as f32
        };
        let is_room: fn(&[u8]) -> bool = |px| px == [90, 90, 90];
        let is_person: fn(&[u8]) -> bool = |px| px == [200, 40, 40];
        // The effect drifts up, so the top has let go and the room shows
        // through between the specks, while the feet are untouched.
        assert!(
            share(PERSON.1..PERSON.1 + 60, is_room) > 0.3,
            "room should show at the top"
        );
        assert!(
            share(PERSON.1..PERSON.1 + 60, is_person) < 0.05,
            "no solid person at the top"
        );
        assert!(
            share(PERSON.3 - 60..PERSON.3, is_person) > 0.95,
            "the bottom should still be there"
        );
        // Specks above the person, where the room used to be untouched.
        let specks = (0..PERSON.1 * W).filter(|i| out[i * 3] != 90).count();
        assert!(specks > 200, "specks: {specks}");
    }

    #[test]
    fn a_soft_edge_mixes_room_and_live() {
        let (room, live, mut alpha) = scene();
        let (x, y) = (PERSON.0 + 5, PERSON.1 + 50);
        alpha[y * W + x] = 128;
        let mut out = vec![0u8; RGB_BYTES];
        compose(
            &mut out,
            &live,
            &alpha,
            Some(PERSON),
            &background_of(&room),
            1.0,
            &EFFECT,
        );
        let mixed = out[(y * W + x) * 3];
        assert!(
            (140..150).contains(&mixed),
            "half-way between 200 and 90: {mixed}"
        );
    }
}
