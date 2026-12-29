//! The saved background: a photo of the room with nobody in it.
//!
//! When the person vanishes, this photo fills the space where they were. The
//! hard part is not taking it but keeping it believable: a webcam changes its
//! exposure and colour balance when someone steps out and back in, and
//! daylight drifts. So on every frame the photo is matched to the live picture
//! using the parts of the room the person does not cover, and a score says how
//! well it still fits.

use std::io::{Read, Write};
use std::path::Path;

use crate::frame::{H, RGB_BYTES, W};

/// Every this-many pixels, across and down, is compared. Plenty for a steady
/// estimate, and cheap.
const SAMPLE_STEP: usize = 8;
/// Fewer comparable pixels than this and the frame is not used: the person is
/// covering nearly everything.
const MIN_SAMPLES: usize = 400;

/// How well the saved background still fits the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// No background has been captured.
    None,
    Good,
    /// The room has changed a little: light, or something moved.
    Drifting,
    /// The room no longer looks like the photo: the lights changed or the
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

/// A brightness and colour correction: `live ≈ gain × photo + offset`, per channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match {
    /// Gain in 1/256ths.
    gain: [i32; 3],
    offset: [i32; 3],
}

impl Match {
    /// Applies the correction to one pixel of the photo.
    #[inline]
    pub fn apply(&self, px: &[u8]) -> [u8; 3] {
        [
            (((px[0] as i32 * self.gain[0]) >> 8) + self.offset[0]).clamp(0, 255) as u8,
            (((px[1] as i32 * self.gain[1]) >> 8) + self.offset[1]).clamp(0, 255) as u8,
            (((px[2] as i32 * self.gain[2]) >> 8) + self.offset[2]).clamp(0, 255) as u8,
        ]
    }
}

pub struct Background {
    plate: Option<Vec<u8>>,
    gain: [f32; 3],
    offset: [f32; 3],
    /// Average difference, per channel, between the matched photo and the
    /// live picture where the person is not. 0 to 255.
    error: f32,
    matched: bool,
}

impl Default for Background {
    fn default() -> Self {
        Background {
            plate: None,
            gain: [1.0; 3],
            offset: [0.0; 3],
            error: 0.0,
            matched: false,
        }
    }
}

impl Background {
    pub fn plate(&self) -> Option<&[u8]> {
        self.plate.as_deref()
    }

    pub fn has_plate(&self) -> bool {
        self.plate.is_some()
    }

    /// Replaces the saved background.
    pub fn set_plate(&mut self, rgb: Vec<u8>) {
        assert_eq!(rgb.len(), RGB_BYTES, "background has the wrong size");
        *self = Background {
            plate: Some(rgb),
            ..Background::default()
        };
    }

    pub fn clear(&mut self) {
        *self = Background::default();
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
        if self.plate.is_none() {
            Health::None
        } else if self.error <= 8.0 {
            Health::Good
        } else if self.error <= 18.0 {
            Health::Drifting
        } else {
            Health::NeedsRecapture
        }
    }

    /// Compares the photo with the live picture wherever `alpha` says there is
    /// no person, and updates the correction and the score.
    pub fn update(&mut self, live: &[u8], alpha: &[u8]) {
        let Some(plate) = &self.plate else { return };
        // Sums for a straight-line fit of live against photo, per channel.
        let mut n = 0usize;
        let (mut sum_p, mut sum_l, mut sum_pp, mut sum_pl) =
            ([0f64; 3], [0f64; 3], [0f64; 3], [0f64; 3]);
        for y in (SAMPLE_STEP / 2..H).step_by(SAMPLE_STEP) {
            for x in (SAMPLE_STEP / 2..W).step_by(SAMPLE_STEP) {
                let i = y * W + x;
                if alpha[i] != 0 {
                    continue;
                }
                n += 1;
                for c in 0..3 {
                    let (p, l) = (plate[i * 3 + c] as f64, live[i * 3 + c] as f64);
                    sum_p[c] += p;
                    sum_l[c] += l;
                    sum_pp[c] += p * p;
                    sum_pl[c] += p * l;
                }
            }
        }
        if n < MIN_SAMPLES {
            return;
        }
        let count = n as f64;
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
            if self.matched {
                // Follow slowly, so one odd frame cannot make the photo flash.
                self.gain[c] += 0.15 * (gain as f32 - self.gain[c]);
                self.offset[c] += 0.15 * (offset as f32 - self.offset[c]);
            } else {
                self.gain[c] = gain as f32;
                self.offset[c] = offset as f32;
            }
        }

        // How far apart are they after the correction?
        let correction = self.matching();
        let mut difference = 0u64;
        for y in (SAMPLE_STEP / 2..H).step_by(SAMPLE_STEP) {
            for x in (SAMPLE_STEP / 2..W).step_by(SAMPLE_STEP) {
                let i = y * W + x;
                if alpha[i] != 0 {
                    continue;
                }
                let fitted = correction.apply(&plate[i * 3..i * 3 + 3]);
                for c in 0..3 {
                    difference += (fitted[c] as i32 - live[i * 3 + c] as i32).unsigned_abs() as u64;
                }
            }
        }
        let error = difference as f32 / (n * 3) as f32;
        self.error = if self.matched {
            self.error + 0.2 * (error - self.error)
        } else {
            error
        };
        self.matched = true;
    }

    /// Writes the photo to a file, so it survives a restart.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let Some(plate) = &self.plate else {
            return Ok(());
        };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut file = std::fs::File::create(path)?;
        file.write_all(FILE_MAGIC)?;
        file.write_all(&(W as u32).to_le_bytes())?;
        file.write_all(&(H as u32).to_le_bytes())?;
        file.write_all(plate)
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

/// Builds the photo from several frames of the empty room. Averaging them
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

    fn adjusted(rgb: &[u8], gain: f32, offset: f32) -> Vec<u8> {
        rgb.iter()
            .map(|v| (*v as f32 * gain + offset).clamp(0.0, 255.0) as u8)
            .collect()
    }

    #[test]
    fn no_background_means_no_health() {
        let background = Background::default();
        assert_eq!(background.health(), Health::None);
        assert!(!background.has_plate());
    }

    #[test]
    fn an_unchanged_room_is_good() {
        let room = room();
        let mut background = Background::default();
        background.set_plate(room.clone());
        background.update(&room, &vec![0; W * H]);
        assert_eq!(background.health(), Health::Good);
        assert!(background.error() < 1.0, "error {}", background.error());
        assert_eq!(
            background.matching().apply(&[100, 150, 200]),
            [100, 150, 200]
        );
    }

    #[test]
    fn a_change_of_exposure_is_matched_away() {
        let room = room();
        let brighter = adjusted(&room, 1.15, 12.0);
        let mut background = Background::default();
        background.set_plate(room.clone());
        background.update(&brighter, &vec![0; W * H]);
        assert_eq!(
            background.health(),
            Health::Good,
            "error {}",
            background.error()
        );
        // The corrected photo now looks like the live picture.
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
        let mut live = room.clone();
        let mut alpha = vec![0u8; W * H];
        // A person-shaped block of very different colour, covered by the mask.
        for y in 150..700 {
            for x in 450..850 {
                live[(y * W + x) * 3..][..3].copy_from_slice(&[230, 20, 20]);
                alpha[y * W + x] = 255;
            }
        }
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

    #[test]
    fn a_different_room_needs_recapture() {
        let mut background = Background::default();
        background.set_plate(room());
        // The webcam was turned to face something else entirely.
        let other: Vec<u8> = room().iter().rev().map(|v| 255 - *v).collect();
        for _ in 0..20 {
            background.update(&other, &vec![0; W * H]);
        }
        assert_eq!(
            background.health(),
            Health::NeedsRecapture,
            "error {}",
            background.error()
        );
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
    fn a_background_survives_saving_and_loading() {
        let path = std::env::temp_dir().join(format!(
            "vanishcam-test-{}-background.bin",
            std::process::id()
        ));
        let mut background = Background::default();
        background.set_plate(room());
        background.save(&path).unwrap();

        let mut loaded = Background::default();
        assert!(loaded.load(&path).unwrap());
        assert_eq!(loaded.plate(), background.plate());

        // Something that is not a saved background is ignored, not trusted.
        std::fs::write(&path, b"not a background").unwrap();
        assert!(!Background::default().load(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(!Background::default().load(&path).unwrap());
    }
}
