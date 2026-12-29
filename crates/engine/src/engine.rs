//! The engine: one webcam frame in, one output frame out.

use std::path::{Path, PathBuf};

use vanishcam_mediapipe::{
    MediaPipe, Segmenter, FACE_MODEL, HAND_MODEL, LIBRARY_FILE, SEGMENTER_MODEL,
};

use crate::background::{Background, Capture, Health};
use crate::compositor::compose;
use crate::effects::particles::{Direction, Dissolve};
use crate::frame::{halve, HALF_H, HALF_W, RGB_BYTES};
use crate::mask::MaskMaker;
use crate::state::{Refused, Trigger, Visibility};

/// Where the vision library and its models are.
#[derive(Debug, Clone)]
pub struct VisionFiles {
    pub library: PathBuf,
    pub segmenter: PathBuf,
    pub hands: PathBuf,
    pub face: PathBuf,
}

impl VisionFiles {
    /// The layout of a release folder and of `vendor/`: the library in
    /// `mediapipe/`, the models in `models/`.
    pub fn in_folder(folder: &Path) -> VisionFiles {
        VisionFiles {
            library: folder.join("mediapipe").join(LIBRARY_FILE),
            segmenter: folder.join("models").join(SEGMENTER_MODEL),
            hands: folder.join("models").join(HAND_MODEL),
            face: folder.join("models").join(FACE_MODEL),
        }
    }

    /// The files that are not there.
    pub fn missing(&self) -> Vec<&Path> {
        [&self.library, &self.segmenter, &self.hands, &self.face]
            .into_iter()
            .filter(|p| !p.exists())
            .map(|p| p.as_path())
            .collect()
    }
}

/// What can be tuned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// How far, in pixels, the mask stays solid past the model's outline.
    pub grow: usize,
    /// How wide, in pixels, the fade beyond that is.
    pub soften: usize,
    /// How long a transition takes, in seconds.
    pub duration: f32,
    /// Roughly how many specks the person becomes.
    pub particles: usize,
    /// Which way the specks drift.
    pub direction: Direction,
    /// Whether the room is learned as the camera runs, so that no photo of it
    /// has to be taken first.
    pub learn: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            grow: 16,
            soften: 8,
            duration: 1.2,
            particles: 30_000,
            direction: Direction::Up,
            learn: true,
        }
    }
}

/// Where a background capture has got to.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureProgress {
    /// No capture is running.
    Idle,
    /// Counting down, to give the person time to step out.
    CountingDown { seconds_left: f32 },
    /// The countdown is over but someone is still in the picture.
    WaitingForEmptyRoom,
    /// Collecting frames of the empty room.
    Collecting,
    /// The last capture finished and the background is saved.
    Done,
    /// The last capture gave up.
    Failed(String),
}

impl CaptureProgress {
    pub fn is_running(&self) -> bool {
        matches!(
            self,
            CaptureProgress::CountingDown { .. }
                | CaptureProgress::WaitingForEmptyRoom
                | CaptureProgress::Collecting
        )
    }
}

/// What happened in one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameReport {
    pub visibility: Visibility,
    /// How much of the picture the person covers, 0 to 1.
    pub person: f32,
    pub health: Health,
    /// The share of the room that has been seen without the person in front
    /// of it, 0 to 1. The rest is filled with a guess.
    pub seen: f32,
    pub capture: CaptureProgress,
    /// True in the frame a capture finished, so the caller can save it.
    pub background_changed: bool,
    /// False when the outline could not be found while the person is meant to
    /// be hidden. The output must then not be shown: without an outline it
    /// would show the person. The caller keeps showing the last good frame.
    pub safe_to_show: bool,
}

/// Frames of empty room that make up one background.
const CAPTURE_FRAMES: u32 = 30;
/// A person covering less of the picture than this counts as nobody: the
/// model always finds a speck or two.
const EMPTY_ROOM: f32 = 0.004;
/// How long, after the countdown, to wait for the room to be empty.
const CAPTURE_PATIENCE_MS: i64 = 20_000;

struct CaptureJob {
    /// When collecting may begin.
    start_at: i64,
    frames: Capture,
    /// Take the photo whatever the outline model sees in it.
    anyway: bool,
}

pub struct Engine {
    segmenter: Segmenter,
    /// The picture at half size, which is what the outline model is given.
    small: Vec<u8>,
    model_mask: Vec<f32>,
    mask: MaskMaker,
    background: Background,
    visibility: Visibility,
    settings: Settings,
    capture: Option<CaptureJob>,
    capture_progress: CaptureProgress,
    last_frame: Option<i64>,
}

impl Engine {
    /// Loads the vision library and the outline model.
    pub fn new(
        files: &VisionFiles,
        settings: Settings,
    ) -> Result<Engine, vanishcam_mediapipe::Error> {
        let mediapipe = MediaPipe::load(&files.library)?;
        let mut background = Background::default();
        background.set_learning(settings.learn);
        Ok(Engine {
            segmenter: mediapipe.segmenter(&files.segmenter)?,
            small: vec![0; HALF_W * HALF_H * 3],
            model_mask: Vec::with_capacity(HALF_W * HALF_H),
            mask: MaskMaker::default(),
            background,
            visibility: Visibility::Visible,
            settings,
            capture: None,
            capture_progress: CaptureProgress::Idle,
            last_frame: None,
        })
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.background.set_learning(settings.learn);
        self.settings = settings;
    }

    pub fn visibility(&self) -> Visibility {
        self.visibility
    }

    pub fn background(&self) -> &Background {
        &self.background
    }

    /// Replaces the saved background, as when one is loaded from disk.
    pub fn background_mut(&mut self) -> &mut Background {
        &mut self.background
    }

    /// Asks for a change of visibility.
    pub fn trigger(&mut self, trigger: Trigger) -> Result<(), Refused> {
        self.visibility.trigger(trigger, self.background.ready())
    }

    /// Finishes a playing transition at once. Used when no app is watching,
    /// so there is nobody to play the effect to.
    pub fn settle(&mut self) {
        self.visibility.advance(f32::MAX, 1.0);
    }

    pub fn capture_progress(&self) -> &CaptureProgress {
        &self.capture_progress
    }

    /// Starts capturing a background after `delay_seconds`. `now_ms` is the
    /// same clock `process` is given.
    ///
    /// Normally the photo is only taken once nobody is in the picture.
    /// `anyway` takes it regardless: the outline model sometimes sees a
    /// person in a coat on a chair, and then the room would never count as
    /// empty.
    pub fn start_capture(&mut self, now_ms: i64, delay_seconds: f32, anyway: bool) {
        // A capture replaces the background, so the person must be showing.
        self.visibility.force_visible();
        self.capture = Some(CaptureJob {
            start_at: now_ms + (delay_seconds.max(0.0) * 1000.0) as i64,
            frames: Capture::default(),
            anyway,
        });
        self.capture_progress = CaptureProgress::CountingDown {
            seconds_left: delay_seconds.max(0.0),
        };
    }

    /// Gives up a running capture, with the reason.
    pub fn fail_capture(&mut self, reason: &str) {
        if self.capture.take().is_some() {
            self.capture_progress = CaptureProgress::Failed(reason.to_string());
        }
    }

    /// Throws the saved background away. Without one there is nothing to put
    /// in the person's place, so they are shown again at once.
    pub fn clear_background(&mut self) {
        self.capture = None;
        self.capture_progress = CaptureProgress::Idle;
        self.background.clear();
        self.visibility.force_visible();
    }

    /// Turns one webcam frame into one output frame.
    ///
    /// `live` and `out` are packed RGB at 1280×720. `now_ms` must grow from
    /// frame to frame.
    pub fn process(&mut self, live: &[u8], now_ms: i64, out: &mut [u8]) -> FrameReport {
        assert_eq!(live.len(), RGB_BYTES, "live has the wrong size");
        assert_eq!(out.len(), RGB_BYTES, "out has the wrong size");
        let elapsed = self
            .last_frame
            .map_or(0.0, |last| (now_ms - last).clamp(0, 500) as f32 / 1000.0);
        self.last_frame = Some(now_ms);

        // Where is the person? The model works on a small picture of its
        // own, so it is given one at half size: there is a quarter as much to
        // hand over and a quarter as much mask to take back, and it sees
        // nothing less.
        halve(live, &mut self.small);
        let outlined = match self.segmenter.segment(
            &self.small,
            HALF_W as u32,
            HALF_H as u32,
            now_ms,
            &mut self.model_mask,
        ) {
            Ok((w, h)) => {
                self.mask.update(
                    &self.model_mask,
                    w as usize,
                    h as usize,
                    self.settings.grow,
                    self.settings.soften,
                );
                true
            }
            Err(_) => {
                self.mask.clear();
                false
            }
        };

        let background_changed = self.step_capture(live, now_ms);
        self.background.update(live, &self.mask.alpha);
        if outlined {
            // Remember the room wherever the person is not.
            self.background.learn(live, &self.mask.alpha);
        } else {
            // With no outline, the person would be taken for the room.
            self.background.distrust();
        }
        self.visibility.advance(elapsed, self.settings.duration);

        let effect = Dissolve {
            direction: self.settings.direction,
            particles: self.settings.particles,
        };
        compose(
            out,
            live,
            &self.mask.alpha,
            self.mask.bounds,
            &self.background,
            self.visibility.dissolved(),
            &effect,
        );

        FrameReport {
            visibility: self.visibility,
            person: self.mask.coverage,
            health: self.background.health(),
            seen: self.background.seen(),
            capture: self.capture_progress.clone(),
            background_changed,
            safe_to_show: outlined || self.visibility == Visibility::Visible,
        }
    }

    /// Moves a running capture on by one frame. True when it just finished.
    fn step_capture(&mut self, live: &[u8], now_ms: i64) -> bool {
        let Some(job) = &mut self.capture else {
            return false;
        };
        if now_ms < job.start_at {
            self.capture_progress = CaptureProgress::CountingDown {
                seconds_left: (job.start_at - now_ms) as f32 / 1000.0,
            };
            return false;
        }
        if !job.anyway && self.mask.coverage > EMPTY_ROOM {
            // Someone is in the picture: throw away what was collected.
            job.frames.reset();
            if now_ms - job.start_at > CAPTURE_PATIENCE_MS {
                self.capture = None;
                self.capture_progress = CaptureProgress::Failed(String::from(
                    "something shaped like a person was still in the picture",
                ));
            } else {
                self.capture_progress = CaptureProgress::WaitingForEmptyRoom;
            }
            return false;
        }
        job.frames.add(live);
        self.capture_progress = CaptureProgress::Collecting;
        if job.frames.frames() < CAPTURE_FRAMES {
            return false;
        }
        let plate = job.frames.finish();
        self.capture = None;
        match plate {
            Some(plate) => {
                self.background.set_plate(plate);
                self.capture_progress = CaptureProgress::Done;
                true
            }
            None => {
                self.capture_progress =
                    CaptureProgress::Failed(String::from("no frames were collected"));
                false
            }
        }
    }
}
