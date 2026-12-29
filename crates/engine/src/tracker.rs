//! Following the hands and the face, on a thread of its own.
//!
//! Finding hands and a face takes about as long as everything else put
//! together, so it does not happen in the path of the picture. The pipeline
//! hands each frame over and carries on; this thread always works on the
//! newest one and reports what the gesture rules made of it.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use vanishcam_mediapipe::{Face, Hand, MediaPipe, Point};

use crate::engine::VisionFiles;
use crate::frame::{H, RGB_BYTES, W};
use crate::gestures::blocks::{FaceBox, V2};
use crate::gestures::{track, GestureKind, Recognizer};

/// What the tracker is asked to look for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackerSettings {
    pub gesture: GestureKind,
    /// How long a pose has to be held, in seconds.
    pub hold: f32,
    /// False switches gesture recognition off; tracking still runs while a
    /// recording is being made.
    pub enabled: bool,
}

/// What the tracker last saw, for the overlay and `status`.
#[derive(Debug, Clone, Default)]
pub struct Tracking {
    pub hands: Vec<Hand>,
    pub face: Option<FaceBox>,
    /// Why the gesture has not counted, or what is wanted next.
    pub note: &'static str,
    /// How far along the gesture is, 0 to 1.
    pub progress: f32,
    /// Frames tracked a second.
    pub rate: f32,
    /// Milliseconds one frame of tracking takes.
    pub frame_ms: f32,
    /// The time of the frame this was seen in, as given to
    /// [`Tracker::submit`]. Tracking takes a while, so by the time it is
    /// known the picture may have moved on a frame or two.
    pub time_ms: i64,
}

/// Where a recording has got to.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Recording {
    #[default]
    Idle,
    Running {
        seconds_left: f32,
    },
    Done {
        frames: u32,
        path: PathBuf,
    },
    Failed(String),
}

struct Job {
    frame: Vec<u8>,
    time_ms: i64,
    busy: bool,
    fresh: bool,
    stop: bool,
    settings: TrackerSettings,
    /// A recording to begin: where, and for how many seconds.
    record: Option<(PathBuf, f32)>,
}

#[derive(Default)]
struct Results {
    toggles: u32,
    tracking: Tracking,
    recording: Recording,
    problem: Option<String>,
}

struct Shared {
    job: Mutex<Job>,
    wake: Condvar,
    results: Mutex<Results>,
    /// Told each time a frame has been looked at.
    looked: Condvar,
}

pub struct Tracker {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Tracker {
    /// Starts the tracking thread. The models load on that thread; if they
    /// cannot, [`Tracker::problem`] says why.
    pub fn spawn(files: &VisionFiles, settings: TrackerSettings) -> std::io::Result<Tracker> {
        let shared = Arc::new(Shared {
            job: Mutex::new(Job {
                frame: vec![0; RGB_BYTES],
                time_ms: 0,
                busy: false,
                fresh: false,
                stop: false,
                settings,
                record: None,
            }),
            wake: Condvar::new(),
            results: Mutex::new(Results::default()),
            looked: Condvar::new(),
        });
        let thread = {
            let (shared, files) = (Arc::clone(&shared), files.clone());
            std::thread::Builder::new()
                .name("vanishcam-tracker".into())
                .spawn(move || {
                    if let Err(problem) = run(&shared, &files) {
                        lock(&shared.results).problem = Some(problem);
                        // Nobody should go on waiting for a tracker that
                        // has stopped.
                        shared.looked.notify_all();
                    }
                })?
        };
        Ok(Tracker {
            shared,
            thread: Some(thread),
        })
    }

    /// Hands over a frame. Never waits for tracking: if the last frame has
    /// not been looked at yet, this one takes its place.
    ///
    /// `busy` is true while a transition is playing.
    pub fn submit(&self, rgb: &[u8], time_ms: i64, busy: bool) {
        let mut job = lock(&self.shared.job);
        job.frame.copy_from_slice(rgb);
        job.time_ms = time_ms;
        job.busy = busy;
        job.fresh = true;
        drop(job);
        self.shared.wake.notify_one();
    }

    pub fn set(&self, settings: TrackerSettings) {
        lock(&self.shared.job).settings = settings;
    }

    /// How many times the gesture has fired since this was last asked.
    pub fn take_toggles(&self) -> u32 {
        std::mem::take(&mut lock(&self.shared.results).toggles)
    }

    pub fn tracking(&self) -> Tracking {
        lock(&self.shared.results).tracking.clone()
    }

    /// What was seen in the frame handed over with `time_ms`, waiting up to
    /// `patience` for the tracker to get through it.
    ///
    /// The overlay uses this, so that what it draws is from the very frame
    /// it is drawn on: without the wait the drawing trails a frame or two
    /// behind the hand. If the tracker does not get there in time, what it
    /// saw last comes back instead; [`Tracking::time_ms`] tells which.
    pub fn tracking_of(&self, time_ms: i64, patience: Duration) -> Tracking {
        let results = lock(&self.shared.results);
        let (results, _) = self
            .shared
            .looked
            .wait_timeout_while(results, patience, |results| {
                results.tracking.time_ms < time_ms && results.problem.is_none()
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        results.tracking.clone()
    }

    /// Why tracking is not running, if it is not.
    pub fn problem(&self) -> Option<String> {
        lock(&self.shared.results).problem.clone()
    }

    /// Starts writing what is tracked to `path` for `seconds`. Only numbers
    /// are written: the points of the hands and the face, never a picture.
    pub fn record(&self, path: &Path, seconds: f32) {
        lock(&self.shared.results).recording = Recording::Running {
            seconds_left: seconds,
        };
        lock(&self.shared.job).record = Some((path.to_path_buf(), seconds));
    }

    pub fn recording(&self) -> Recording {
        lock(&self.shared.results).recording.clone()
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        lock(&self.shared.job).stop = true;
        self.shared.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The square part of the picture the face is looked for in.
///
/// The face model is made for faces that fill a good part of its picture. In
/// a wide webcam picture, someone sitting back from the desk has a small
/// face, and a hand in front of it is then enough to lose it. So the face is
/// looked for in a close-up: a square cut out around where it last was.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Window {
    left: usize,
    top: usize,
    size: usize,
}

impl Window {
    /// A square of about `size` pixels centred on `centre`, kept inside the
    /// picture.
    fn around(centre: V2, size: f32) -> Window {
        let size = (size as usize).clamp(192, H) & !1;
        let left = (centre.x - size as f32 / 2.0).clamp(0.0, (W - size) as f32) as usize;
        let top = (centre.y - size as f32 / 2.0).clamp(0.0, (H - size) as f32) as usize;
        Window { left, top, size }
    }

    /// Where to look when there is no face to go by: the middle of the
    /// picture first, then each side.
    fn search(attempt: u32) -> Window {
        let left = match attempt % 3 {
            0 => (W - H) / 2,
            1 => 0,
            _ => W - H,
        };
        Window {
            left,
            top: 0,
            size: H,
        }
    }

    /// True while the face sits comfortably inside: not near the edge, and
    /// neither too small nor too large in it. The window stays put for as
    /// long as that holds, because the model follows the face from one frame
    /// to the next and loses it when its picture jumps.
    fn holds(&self, face: &FaceBox) -> bool {
        let size = self.size as f32;
        let (across, down) = (
            face.centre.x - self.left as f32,
            face.centre.y - self.top as f32,
        );
        let fills = face.width / size;
        (0.28 * size..0.72 * size).contains(&across)
            && (0.28 * size..0.72 * size).contains(&down)
            && (0.18..0.45).contains(&fills)
    }

    /// Copies this part of `frame` into `out`.
    fn cut(&self, frame: &[u8], out: &mut Vec<u8>) {
        out.clear();
        for row in self.top..self.top + self.size {
            out.extend_from_slice(
                &frame[(row * W + self.left) * 3..(row * W + self.left + self.size) * 3],
            );
        }
    }

    /// A face found in this part, placed back in the whole picture.
    fn place(&self, mut face: Face) -> Face {
        for point in &mut face.points {
            *point = Point {
                x: (self.left as f32 + point.x * self.size as f32) / W as f32,
                y: (self.top as f32 + point.y * self.size as f32) / H as f32,
                z: point.z,
            };
        }
        face
    }
}

/// A recording being written.
struct Writing {
    file: BufWriter<File>,
    path: PathBuf,
    began_ms: i64,
    seconds: f32,
    frames: u32,
}

fn run(shared: &Shared, files: &VisionFiles) -> Result<(), String> {
    let mediapipe = MediaPipe::load(&files.library)
        .map_err(|error| format!("the vision library could not start: {error}"))?;
    let mut hand_finder = mediapipe
        .hand_landmarker(&files.hands, 2)
        .map_err(|error| format!("the hand model could not start: {error}"))?;
    let mut face_finder = mediapipe
        .face_landmarker(&files.face)
        .map_err(|error| format!("the face model could not start: {error}"))?;

    let mut frame = vec![0u8; RGB_BYTES];
    let mut settings = lock(&shared.job).settings;
    let mut recognizer = Recognizer::new(settings.gesture, settings.hold);
    let mut writing: Option<Writing> = None;
    let mut window = Window::search(0);
    let mut close_up = Vec::with_capacity(H * H * 3);
    let mut searches = 0u32;
    let mut last_time = i64::MIN;
    let mut count = 0u64;
    let (mut rate, mut frame_ms) = (0.0f32, 0.0f32);
    let (mut window_began, mut window_frames) = (Instant::now(), 0u32);

    loop {
        // Wait for a frame, then take it by swapping buffers, so the lock is
        // not held while it is looked at.
        let (time_ms, busy, wanted, record) = {
            let mut job = lock(&shared.job);
            while !job.fresh && !job.stop {
                job = shared
                    .wake
                    .wait(job)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if job.stop {
                return Ok(());
            }
            std::mem::swap(&mut job.frame, &mut frame);
            job.fresh = false;
            (job.time_ms, job.busy, job.settings, job.record.take())
        };
        if wanted != settings {
            if wanted.gesture != settings.gesture || wanted.hold != settings.hold {
                recognizer = Recognizer::new(wanted.gesture, wanted.hold);
            }
            settings = wanted;
        }
        if let Some((path, seconds)) = record {
            writing = match File::create(&path).and_then(|file| {
                let mut file = BufWriter::new(file);
                writeln!(file, "{}", track::header(settings.gesture))?;
                Ok(file)
            }) {
                Ok(file) => Some(Writing {
                    file,
                    path,
                    began_ms: time_ms,
                    seconds,
                    frames: 0,
                }),
                Err(error) => {
                    lock(&shared.results).recording = Recording::Failed(format!(
                        "{} could not be written: {error}",
                        path.display()
                    ));
                    None
                }
            };
        }
        // The models want each frame to be later than the last.
        if time_ms <= last_time {
            continue;
        }
        last_time = time_ms;
        if !settings.enabled && writing.is_none() {
            let mut results = lock(&shared.results);
            results.tracking = Tracking {
                note: "gestures are switched off",
                time_ms,
                ..Tracking::default()
            };
            drop(results);
            shared.looked.notify_all();
            continue;
        }

        let began = Instant::now();
        let hands: Vec<Hand> = hand_finder
            .detect(&frame, W as u32, H as u32, time_ms)
            .unwrap_or_default();
        // A face moves little between frames, so it is looked for less often.
        let face: Option<Face> = if count.is_multiple_of(3) || recognizer.face().is_none() {
            window = match recognizer.face() {
                Some(known) if window.holds(known) => window,
                Some(known) => Window::around(known.centre, known.width * 3.2),
                None => Window::search(searches),
            };
            window.cut(&frame, &mut close_up);
            let found = face_finder
                .detect(&close_up, window.size as u32, window.size as u32, time_ms)
                .ok()
                .flatten()
                .map(|face| window.place(face));
            if found.is_none() {
                searches = searches.wrapping_add(1);
            }
            found
        } else {
            None
        };
        count += 1;
        let time = time_ms as f32 / 1000.0;
        let reading = if settings.enabled {
            recognizer.observe(time, &hands, face.as_ref(), busy)
        } else {
            Default::default()
        };

        let spent = began.elapsed().as_secs_f32() * 1000.0;
        frame_ms = if frame_ms == 0.0 {
            spent
        } else {
            frame_ms + 0.1 * (spent - frame_ms)
        };
        window_frames += 1;
        if window_began.elapsed().as_secs_f32() >= 1.0 {
            rate = window_frames as f32 / window_began.elapsed().as_secs_f32();
            window_frames = 0;
            window_began = Instant::now();
        }

        let mut finished = None;
        if let Some(open) = &mut writing {
            let elapsed = (time_ms - open.began_ms) as f32 / 1000.0;
            let written = writeln!(open.file, "{}", track::line(elapsed, &hands, face.as_ref()));
            open.frames += 1;
            finished = match written {
                Err(error) => Some(Recording::Failed(format!(
                    "{} could not be written: {error}",
                    open.path.display()
                ))),
                Ok(()) if elapsed >= open.seconds => Some(match open.file.flush() {
                    Ok(()) => Recording::Done {
                        frames: open.frames,
                        path: open.path.clone(),
                    },
                    Err(error) => Recording::Failed(format!(
                        "{} could not be written: {error}",
                        open.path.display()
                    )),
                }),
                Ok(()) => {
                    lock(&shared.results).recording = Recording::Running {
                        seconds_left: open.seconds - elapsed,
                    };
                    None
                }
            };
        }
        if finished.is_some() {
            writing = None;
        }

        let mut results = lock(&shared.results);
        results.toggles += u32::from(reading.fired);
        results.tracking = Tracking {
            hands,
            face: recognizer.face().copied(),
            note: reading.note,
            progress: reading.progress,
            rate,
            frame_ms,
            time_ms,
        };
        if let Some(recording) = finished {
            results.recording = recording;
        }
        drop(results);
        shared.looked.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gestures::model::face;

    #[test]
    fn the_face_window_stays_inside_the_picture() {
        for (x, y, size) in [
            (640.0, 360.0, 400.0),
            (0.0, 0.0, 400.0),
            (1280.0, 720.0, 400.0),
            (640.0, 360.0, 5000.0),
            (640.0, 360.0, 10.0),
        ] {
            let window = Window::around(V2::new(x, y), size);
            assert!(
                window.left + window.size <= W && window.top + window.size <= H,
                "{window:?}"
            );
            assert!(
                (192..=H).contains(&window.size) && window.size.is_multiple_of(2),
                "{window:?}"
            );
        }
        for attempt in 0..6 {
            let window = Window::search(attempt);
            assert!(window.left + window.size <= W && window.size == H);
        }
        // The three places searched cover the whole picture between them.
        assert_eq!(Window::search(1).left, 0);
        assert_eq!(Window::search(2).left + H, W);
    }

    #[test]
    fn the_window_follows_the_face_only_when_it_has_to() {
        let found =
            |x: f32, width: f32| FaceBox::from(&face(V2::new(x, 300.0), width, 0.0)).unwrap();
        let window = Window::around(V2::new(640.0, 300.0), 150.0 * 3.2);
        // Small movements leave the window where it is.
        assert!(window.holds(&found(640.0, 150.0)));
        assert!(window.holds(&found(700.0, 150.0)));
        assert!(window.holds(&found(640.0, 120.0)));
        // Moving to its edge, or coming much closer or going much further away, moves it.
        assert!(!window.holds(&found(820.0, 150.0)));
        assert!(!window.holds(&found(640.0, 60.0)));
        assert!(!window.holds(&found(640.0, 260.0)));
    }

    #[test]
    fn a_face_found_in_the_window_is_placed_back_in_the_picture() {
        let window = Window {
            left: 400,
            top: 100,
            size: 480,
        };
        let mut picture = vec![0u8; RGB_BYTES];
        let marked = (220 * W + 500) * 3;
        picture[marked..marked + 3].copy_from_slice(&[9, 8, 7]);
        let mut cut = Vec::new();
        window.cut(&picture, &mut cut);
        assert_eq!(cut.len(), 480 * 480 * 3);
        // The marked pixel is 100 across and 120 down in the cut.
        assert_eq!(&cut[(120 * 480 + 100) * 3..][..3], [9, 8, 7]);
        // And a point found there goes back to where it was.
        let placed = window.place(Face {
            points: vec![Point {
                x: 100.0 / 480.0,
                y: 120.0 / 480.0,
                z: 0.0,
            }],
        });
        assert!(
            (placed.points[0].x * W as f32 - 500.0).abs() < 0.01
                && (placed.points[0].y * H as f32 - 220.0).abs() < 0.01
        );
    }
}
