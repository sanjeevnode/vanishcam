//! Where the pictures come from.
//!
//! Normally that is the webcam. For tests it can be a picture file, which
//! stands in for a webcam pointed at a scene that never moves.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context;
use vanishcam_camera_link::FPS;
use vanishcam_engine::frame::{fit_rgb_into, RGB_BYTES};

pub trait FrameSource {
    /// Waits up to `timeout` for a new frame and copies it into `out` as
    /// packed RGB at 1280×720. `Ok(false)` means none came in time.
    fn next(&mut self, timeout: Duration, out: &mut [u8]) -> anyhow::Result<bool>;

    /// When the frame last given by `next` arrived from the webcam, on the
    /// clock the camera part shares. The delay VanishCam adds is counted
    /// from here.
    fn taken_at(&self) -> i64;

    /// What to call this source in `vanishcam status`.
    fn name(&self) -> String;
}

/// A picture file, delivered 30 times a second.
pub struct StillImage {
    rgb: Vec<u8>,
    name: String,
    next_at: Instant,
    /// When the frame last given was "taken".
    taken: i64,
}

impl StillImage {
    pub fn open(path: &Path) -> anyhow::Result<StillImage> {
        let picture = image::open(path)
            .with_context(|| format!("could not read the picture {}", path.display()))?
            .to_rgb8();
        let mut rgb = vec![0u8; RGB_BYTES];
        fit_rgb_into(
            &mut rgb,
            picture.as_raw(),
            picture.width() as usize,
            picture.height() as usize,
        );
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(StillImage {
            rgb,
            name: format!("picture file {name}"),
            next_at: Instant::now(),
            taken: 0,
        })
    }
}

impl FrameSource for StillImage {
    fn next(&mut self, timeout: Duration, out: &mut [u8]) -> anyhow::Result<bool> {
        let wait = self.next_at.saturating_duration_since(Instant::now());
        if wait > timeout {
            std::thread::sleep(timeout);
            return Ok(false);
        }
        std::thread::sleep(wait);
        self.next_at = Instant::now().max(self.next_at) + Duration::from_secs(1) / FPS;
        self.taken = vanishcam_camera_link::clock::now();
        out.copy_from_slice(&self.rgb);
        Ok(true)
    }

    fn taken_at(&self) -> i64 {
        self.taken
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
