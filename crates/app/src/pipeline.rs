//! The pipeline: webcam in, engine, camera out.
//!
//! One thread owns the webcam, the engine and the shared memory the camera
//! reads. Commands reach it through a channel and are answered between
//! frames, so nothing here needs a lock while a frame is being worked on.
//! Finding hands and the face happens on the tracker's own thread, which is
//! handed each frame and says when the gesture has been made.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use vanishcam_camera_link::pixels::rgb_to_nv12;
use vanishcam_camera_link::{clock, FPS, FRAME_BYTES};
use vanishcam_engine::background::Health;
use vanishcam_engine::frame::{H, RGB_BYTES, W};
use vanishcam_engine::state::Refused;
use vanishcam_engine::tracker::{Recording, Tracker, Tracking};
use vanishcam_engine::{
    card, overlay, testcard, CaptureProgress, Engine, Trigger, Visibility, VisionFiles,
};

use crate::logfile::log;
use crate::paths;
use crate::platform::{self, FrameLink};
use crate::settings::Settings;
use crate::source::{FrameSource, StillImage};

/// What a command can ask of the pipeline.
pub enum Command {
    Trigger(Trigger),
    Capture { delay: f32, anyway: bool },
    ClearBackground,
    SettingsChanged,
    UseSource(String),
    TestCard { seconds: u32 },
    Record { path: String, seconds: f32 },
}

type Answer = Result<String, String>;

/// What `vanishcam status` reports about the picture. The pipeline keeps it
/// up to date; anyone may read it.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub picture: String,
    pub test_card: bool,
    pub watched: bool,
    pub frames_sent: u64,
    pub frames_shown: u64,
    pub visibility: String,
    pub person: f32,
    pub background: String,
    pub room_seen: f32,
    pub learn_room: bool,
    pub capture: String,
    pub capture_seconds: f32,
    pub capture_problem: Option<String>,
    pub fps: f32,
    pub frame_ms: f32,
    /// The delay VanishCam adds, in milliseconds: working on a frame, and
    /// the frame waiting to be handed to the app.
    pub delay_work_ms: f32,
    pub delay_wait_ms: f32,
    pub problem: Option<String>,
    pub gesture: String,
    pub gestures_on: bool,
    pub gesture_note: String,
    /// How far along the gesture is, 0 to 1.
    pub gesture_progress: f32,
    pub hands: u32,
    pub tracking_rate: f32,
    /// Milliseconds the tracker takes over one frame.
    pub tracking_ms: f32,
    pub overlay: bool,
    /// How far behind the picture the overlay is drawn, in milliseconds.
    pub overlay_behind_ms: f32,
    pub recording: String,
    pub recording_note: String,
}

/// The size of the dashboard's preview: half the picture each way.
pub const PREVIEW_W: usize = W / 2;
pub const PREVIEW_H: usize = H / 2;
/// The preview counts as wanted for this long after it was last asked for.
const PREVIEW_WANTED_FOR: Duration = Duration::from_millis(1500);

struct PreviewFrame {
    rgb: Vec<u8>,
    /// Counts pictures, so a viewer can tell a new one from one it has had.
    number: u64,
    wanted_at: Option<Instant>,
}

/// The newest picture the camera was sent, at half size, for the dashboard.
/// It is only kept up to date while somebody is asking for it.
pub struct Preview {
    frame: Mutex<PreviewFrame>,
    arrived: Condvar,
}

impl Preview {
    fn new() -> Preview {
        Preview {
            frame: Mutex::new(PreviewFrame {
                rgb: vec![0; PREVIEW_W * PREVIEW_H * 3],
                number: 0,
                wanted_at: None,
            }),
            arrived: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PreviewFrame> {
        self.frame.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Says that someone is looking. Has to be repeated to keep it so.
    pub fn want(&self) {
        self.lock().wanted_at = Some(Instant::now());
    }

    pub fn wanted(&self) -> bool {
        self.lock()
            .wanted_at
            .is_some_and(|at| at.elapsed() < PREVIEW_WANTED_FOR)
    }

    /// Waits up to `timeout` for a picture newer than number `seen`.
    pub fn newer_than(&self, seen: u64, timeout: Duration) -> Option<(u64, Vec<u8>)> {
        let frame = self.lock();
        let (frame, _) = self
            .arrived
            .wait_timeout_while(frame, timeout, |frame| frame.number == seen)
            .unwrap_or_else(|p| p.into_inner());
        (frame.number != seen).then(|| (frame.number, frame.rgb.clone()))
    }

    /// Takes a full-size picture and keeps it at half size.
    fn publish(&self, rgb: &[u8]) {
        let mut frame = self.lock();
        for (y, row) in frame
            .rgb
            .as_chunks_mut::<{ PREVIEW_W * 3 }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let upper = &rgb[y * 2 * W * 3..][..W * 3];
            let lower = &rgb[(y * 2 + 1) * W * 3..][..W * 3];
            // Each pixel is the average of a square of four.
            for (at, value) in row.iter_mut().enumerate() {
                let (x, channel) = (at / 3, at % 3);
                let from = x * 6 + channel;
                let sum = upper[from] as u16
                    + upper[from + 3] as u16
                    + lower[from] as u16
                    + lower[from + 3] as u16;
                *value = (sum / 4) as u8;
            }
        }
        frame.number += 1;
        drop(frame);
        self.arrived.notify_all();
    }
}

#[derive(Clone)]
pub struct Handle {
    commands: mpsc::Sender<(Command, mpsc::Sender<Answer>)>,
    live: Arc<Mutex<Live>>,
    preview: Arc<Preview>,
}

impl Handle {
    /// Sends a command and waits for the pipeline's answer.
    pub fn ask(&self, command: Command) -> Answer {
        let (reply, answer) = mpsc::channel();
        self.commands
            .send((command, reply))
            .map_err(|_| String::from("the picture pipeline has stopped"))?;
        // Opening a webcam can hold the pipeline up for several seconds.
        answer
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| {
                Err(String::from(
                    "the picture pipeline did not answer within 20 seconds",
                ))
            })
    }

    pub fn live(&self) -> Live {
        self.live.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn preview(&self) -> Arc<Preview> {
        Arc::clone(&self.preview)
    }
}

/// Starts the pipeline on its own thread.
pub fn spawn(stop: Arc<AtomicBool>) -> std::io::Result<(Handle, std::thread::JoinHandle<()>)> {
    let (commands, inbox) = mpsc::channel();
    let live = Arc::new(Mutex::new(Live {
        visibility: String::from("visible"),
        background: String::from("none"),
        capture: String::from("idle"),
        recording: String::from("idle"),
        ..Live::default()
    }));
    let preview = Arc::new(Preview::new());
    let handle = Handle {
        commands,
        live: Arc::clone(&live),
        preview: Arc::clone(&preview),
    };
    let thread = std::thread::Builder::new()
        .name("vanishcam-pipeline".into())
        .spawn(move || Pipeline::new(stop, live, preview, inbox).run())?;
    Ok((handle, thread))
}

/// Where pictures should come from.
#[derive(Debug, Clone, PartialEq)]
enum Wanted {
    Webcam,
    File(PathBuf),
}

impl Wanted {
    fn parse(text: &str) -> Wanted {
        match text.trim() {
            "" | "webcam" => Wanted::Webcam,
            path => Wanted::File(PathBuf::from(path)),
        }
    }
}

/// How long to wait before trying a webcam again after it failed to open.
const RETRY_SOURCE: Duration = Duration::from_secs(2);
/// A webcam that sends nothing for this long is treated as gone.
const QUIET_FOR: Duration = Duration::from_secs(3);
/// With the overlay on, a frame is held back until the tracker has looked
/// at it, so that the drawing sits on the hand it was measured from. This is
/// the longest a frame is held, counted from when it came in: long enough
/// for a tracker slower than the picture, short enough to keep 25 frames a
/// second.
const OVERLAY_PATIENCE: Duration = Duration::from_millis(40);
/// A tracker that needs longer than this for a frame, in milliseconds, would
/// make every frame wait the full time and still not be done. Then the
/// overlay goes back to drawing what was seen last, a little behind.
const OVERLAY_TOO_SLOW: f32 = 36.0;

struct Pipeline {
    stop: Arc<AtomicBool>,
    live: Arc<Mutex<Live>>,
    /// The dashboard's copy of the picture, kept while it is being watched.
    preview: Arc<Preview>,
    inbox: mpsc::Receiver<(Command, mpsc::Sender<Answer>)>,
    started: Instant,
    settings: Settings,

    link: FrameLink,
    last_open_attempt: Option<Instant>,
    last_open_error: Option<String>,
    was_watched: bool,

    engine: Option<Engine>,
    /// Why there is no engine, when there is none.
    engine_problem: Option<String>,
    /// Follows the hands and the face, and says when the gesture is made.
    tracker: Option<Tracker>,
    /// What the tracker last saw, kept for the overlay and `status`.
    tracking: Tracking,
    /// The time of the frame in hand, if the tracker was given it.
    tracked_frame: Option<i64>,
    /// How far behind the picture the overlay is drawn, in milliseconds,
    /// smoothed. Nothing when the tracker keeps up.
    overlay_behind_ms: f32,
    /// Why the last gesture could not be acted on, and when. Shown for a few
    /// seconds, so the person who made it sees why nothing happened.
    gesture_refused: Option<(&'static str, Instant)>,

    wanted: Wanted,
    source: Option<Box<dyn FrameSource>>,
    source_problem: Option<String>,
    retry_source_at: Instant,
    /// When the source last gave a picture, or was opened.
    last_picture_at: Instant,

    live_rgb: Vec<u8>,
    out_rgb: Vec<u8>,
    /// The last picture that was safe to show, ready for the camera.
    frame: Vec<u8>,
    have_frame: bool,
    /// A message card, kept so it is drawn once and not thirty times a second.
    card: (String, Vec<u8>),
    /// The same card as a plain picture, for the dashboard's preview.
    card_rgb: Vec<u8>,

    test_card_until: Option<Instant>,
    test_frames: u64,
    next_frame: Instant,

    sent: u64,
    /// How much of the picture the person covered in the last frame.
    person: f32,
    counted_from: Instant,
    counted: u32,
    fps: f32,
    frame_ms: f32,
    /// From a frame arriving from the webcam to it being handed to the
    /// camera part, in milliseconds, smoothed.
    delay_work_ms: f32,
}

impl Pipeline {
    fn new(
        stop: Arc<AtomicBool>,
        live: Arc<Mutex<Live>>,
        preview: Arc<Preview>,
        inbox: mpsc::Receiver<(Command, mpsc::Sender<Answer>)>,
    ) -> Pipeline {
        let settings = Settings::load().unwrap_or_else(|error| {
            log!("settings ignored: {error:#}");
            Settings::default()
        });
        let now = Instant::now();
        Pipeline {
            stop,
            live,
            preview,
            inbox,
            started: now,
            settings,
            link: FrameLink::new(),
            last_open_attempt: None,
            last_open_error: None,
            was_watched: false,
            engine: None,
            engine_problem: None,
            tracker: None,
            tracking: Tracking::default(),
            tracked_frame: None,
            overlay_behind_ms: 0.0,
            gesture_refused: None,
            wanted: Wanted::parse(&std::env::var("VANISHCAM_SOURCE").unwrap_or_default()),
            source: None,
            source_problem: None,
            retry_source_at: now,
            last_picture_at: now,
            live_rgb: vec![0; RGB_BYTES],
            out_rgb: vec![0; RGB_BYTES],
            frame: vec![0; FRAME_BYTES],
            have_frame: false,
            card: (String::new(), vec![0; FRAME_BYTES]),
            card_rgb: vec![0; RGB_BYTES],
            test_card_until: None,
            test_frames: 0,
            next_frame: now,
            sent: 0,
            person: 0.0,
            counted_from: now,
            counted: 0,
            fps: 0.0,
            frame_ms: 0.0,
            delay_work_ms: 0.0,
        }
    }

    fn now_ms(&self) -> i64 {
        self.started.elapsed().as_millis() as i64
    }

    fn load_engine(&mut self) {
        let files = VisionFiles::in_folder(&paths::vision_folder());
        let missing = files.missing();
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(|p| p.display().to_string()).collect();
            self.engine_problem = Some(format!(
                "files are missing: {}. Unzip the whole download into one folder.",
                names.join(", ")
            ));
            log!(
                "engine not started: {}",
                self.engine_problem.as_deref().unwrap_or_default()
            );
            return;
        }
        match Engine::new(&files, self.settings.for_engine()) {
            Ok(mut engine) => {
                match engine.background_mut().load(&paths::background_file()) {
                    Ok(true) => log!("saved background loaded"),
                    Ok(false) => {}
                    Err(error) => log!("saved background could not be read: {error}"),
                }
                log!("engine started");
                self.engine = Some(engine);
            }
            Err(error) => {
                self.engine_problem = Some(format!("the vision library could not start: {error}"));
                log!("engine not started: {error}");
                return;
            }
        }
        match Tracker::spawn(&files, self.settings.for_tracker()) {
            Ok(tracker) => self.tracker = Some(tracker),
            Err(error) => log!("gesture tracking could not start: {error}"),
        }
    }

    fn run(mut self) {
        self.publish();
        self.load_engine();
        self.publish();
        while !self.stop.load(Ordering::SeqCst) {
            self.answer_commands();
            self.step();
            self.publish();
        }
    }

    // ------------------------------------------------------------- commands

    fn answer_commands(&mut self) {
        while let Ok((command, reply)) = self.inbox.try_recv() {
            let answer = self.handle(command);
            // Whoever asked may look at the status straight after the answer.
            self.publish();
            let _ = reply.send(answer);
        }
    }

    fn engine_or_problem(&mut self) -> Result<&mut Engine, String> {
        match &mut self.engine {
            Some(engine) => Ok(engine),
            None => Err(self
                .engine_problem
                .clone()
                .unwrap_or_else(|| String::from("the engine is still starting"))),
        }
    }

    fn handle(&mut self, command: Command) -> Answer {
        match command {
            Command::Trigger(trigger) => {
                let watched = self.was_watched;
                let engine = self.engine_or_problem()?;
                match engine.trigger(trigger) {
                    Ok(()) if !watched => {
                        // No app is looking, so there is nobody to play the
                        // effect to: go straight to the end.
                        engine.settle();
                        Ok(format!(
                            "You are now {}. No app is using the camera at the moment.",
                            engine.visibility().name()
                        ))
                    }
                    Ok(()) => Ok(match engine.visibility() {
                        Visibility::Disappearing { .. } => String::from("Disappearing."),
                        _ => String::from("Reappearing."),
                    }),
                    Err(Refused::AlreadyThere) => {
                        Ok(format!("You are already {}.", engine.visibility().name()))
                    }
                    Err(Refused::NoBackground) if !self.settings.learn_room => Err(String::from(
                        "not done: there is no photo of the room. Run `vanishcam background capture`, or let VanishCam learn the room by itself with `vanishcam set learn_room on`",
                    )),
                    Err(refused) => Err(format!("not done: {}", refused.explain())),
                }
            }
            Command::Capture { delay, anyway } => {
                let now = self.now_ms();
                self.engine_or_problem()?.start_capture(now, delay, anyway);
                // Try the webcam at once rather than at the next retry.
                self.retry_source_at = Instant::now();
                Ok(String::from("Capture started."))
            }
            Command::ClearBackground => {
                self.engine_or_problem()?.clear_background();
                match std::fs::remove_file(paths::background_file()) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(format!(
                            "the saved background could not be deleted: {error}"
                        ))
                    }
                }
                log!("saved background cleared");
                Ok(String::from(if self.settings.learn_room {
                    "The room is forgotten, and the photo of it is gone. VanishCam learns it again while the picture runs."
                } else {
                    "The photo of the room is gone."
                }))
            }
            Command::SettingsChanged => {
                let settings = Settings::load().map_err(|error| format!("{error:#}"))?;
                if settings.webcam != self.settings.webcam && self.wanted == Wanted::Webcam {
                    self.close_source();
                }
                if let Some(engine) = &mut self.engine {
                    engine.set_settings(settings.for_engine());
                }
                if let Some(tracker) = &self.tracker {
                    tracker.set(settings.for_tracker());
                }
                if settings.gesture != self.settings.gesture
                    || settings.gestures_on != self.settings.gestures_on
                {
                    self.tracking = Tracking::default();
                    self.gesture_refused = None;
                }
                self.settings = settings;
                Ok(String::from("Settings applied."))
            }
            Command::UseSource(text) => {
                self.wanted = Wanted::parse(&text);
                self.close_source();
                Ok(match &self.wanted {
                    Wanted::Webcam => String::from("Pictures now come from the webcam."),
                    Wanted::File(path) => {
                        format!("Pictures now come from the file {}.", path.display())
                    }
                })
            }
            Command::TestCard { seconds } => {
                self.test_card_until =
                    (seconds > 0).then(|| Instant::now() + Duration::from_secs(seconds as u64));
                self.next_frame = Instant::now();
                Ok(String::from(if seconds > 0 {
                    "The test card is showing."
                } else {
                    "The test card is off."
                }))
            }
            Command::Record { path, seconds } => {
                let Some(tracker) = &self.tracker else {
                    return Err(self
                        .engine_problem
                        .clone()
                        .unwrap_or_else(|| String::from("gesture tracking is not running")));
                };
                if let Some(problem) = tracker.problem() {
                    return Err(problem);
                }
                tracker.record(std::path::Path::new(&path), seconds);
                self.retry_source_at = Instant::now();
                Ok(String::from("Recording started."))
            }
        }
    }

    // --------------------------------------------------------------- source

    fn close_source(&mut self) {
        if self.source.take().is_some() {
            log!("picture source closed");
        }
        self.source_problem = None;
        self.retry_source_at = Instant::now();
        self.have_frame = false;
    }

    fn open_source(&mut self) {
        if Instant::now() < self.retry_source_at {
            return;
        }
        let opened: anyhow::Result<Box<dyn FrameSource>> = match &self.wanted {
            Wanted::Webcam => platform::open_webcam(&self.settings.webcam),
            Wanted::File(path) => {
                StillImage::open(path).map(|still| Box::new(still) as Box<dyn FrameSource>)
            }
        };
        match opened {
            Ok(source) => {
                log!("picture source opened: {}", source.name());
                self.last_picture_at = Instant::now();
                self.source = Some(source);
                self.source_problem = None;
            }
            Err(error) => self.source_failed(format!("{error:#}")),
        }
    }

    fn source_failed(&mut self, problem: String) {
        if self.source_problem.as_deref() != Some(problem.as_str()) {
            log!("no picture: {problem}");
        }
        self.source = None;
        self.retry_source_at = Instant::now() + RETRY_SOURCE;
        // A capture cannot go on without pictures; say why instead of hanging.
        if let Some(engine) = &mut self.engine {
            engine.fail_capture(&problem);
        }
        self.source_problem = Some(problem);
    }

    // ------------------------------------------------------------ one frame

    fn recording(&self) -> bool {
        self.tracker
            .as_ref()
            .is_some_and(|tracker| matches!(tracker.recording(), Recording::Running { .. }))
    }

    fn step(&mut self) {
        self.keep_link_open();
        let now = clock::now();
        let watched = self.link.is_watched(now);
        if watched != self.was_watched {
            log!(
                "{}",
                if watched {
                    "an app started using the camera"
                } else {
                    "no app is using the camera any more"
                }
            );
            self.was_watched = watched;
            self.next_frame = Instant::now();
        }

        if self
            .test_card_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.test_card_until = None;
        }
        if self.test_card_until.is_some() {
            // The test card stands in for everything else, so the webcam rests.
            if self.source.is_some() {
                self.close_source();
            }
            if watched {
                testcard::render_nv12(&mut self.frame, W, H, self.test_frames);
                self.test_frames += 1;
                self.have_frame = false;
                self.send(true);
                self.pace();
            } else {
                std::thread::sleep(Duration::from_millis(40));
            }
            return;
        }

        let capturing = self
            .engine
            .as_ref()
            .is_some_and(|engine| engine.capture_progress().is_running());
        let recording = self.recording();
        // The dashboard's preview counts as someone looking, like an app.
        let previewed = self.preview.wanted();
        if !watched && !capturing && !recording && !previewed {
            // Nobody is looking: let go of the webcam, so its light goes out.
            if self.source.is_some() {
                self.close_source();
            }
            if let Some(engine) = &mut self.engine {
                // And nobody to play a transition to.
                engine.settle();
            }
            self.fps = 0.0;
            self.tracking = Tracking::default();
            std::thread::sleep(Duration::from_millis(40));
            return;
        }

        if self.engine.is_none() {
            let problem = self.engine_problem.clone().unwrap_or_default();
            self.show_card(&problem, watched);
            return;
        }
        if self.source.is_none() {
            self.open_source();
        }
        let Some(source) = &mut self.source else {
            self.show_fallback(watched);
            return;
        };

        let got = source
            .next(Duration::from_millis(250), &mut self.live_rgb)
            .map(|came| came.then(|| source.taken_at()));
        match got {
            Ok(Some(taken)) => {
                let began = Instant::now();
                self.last_picture_at = began;
                let now_ms = self.now_ms();
                self.follow_gesture(now_ms, capturing, recording);
                let engine = self.engine.as_mut().expect("checked above");
                let report = engine.process(&self.live_rgb, now_ms, &mut self.out_rgb);
                self.person = report.person;
                if report.safe_to_show {
                    if self.settings.overlay && self.tracker.is_some() {
                        self.tracking_for_overlay(now_ms, began);
                        overlay::draw(
                            &mut self.out_rgb,
                            &self.tracking,
                            self.settings.gesture_kind(),
                        );
                    }
                    rgb_to_nv12(&self.out_rgb, W, H, &mut self.frame);
                    self.have_frame = true;
                }
                // The frame goes out before anything else is done with it:
                // whatever comes after would only make it late.
                if self.have_frame {
                    self.send(watched);
                    let took = ((clock::now() - taken) as f32 / 10_000.0).clamp(0.0, 1000.0);
                    self.delay_work_ms = if self.delay_work_ms == 0.0 {
                        took
                    } else {
                        self.delay_work_ms + 0.1 * (took - self.delay_work_ms)
                    };
                } else {
                    // The outline failed while the person is hidden, and
                    // there is no earlier frame to hold: show the room.
                    self.show_fallback(watched);
                }
                if report.safe_to_show && previewed {
                    self.preview.publish(&self.out_rgb);
                }
                if report.background_changed {
                    let engine = self.engine.as_ref().expect("checked above");
                    match engine.background().save(&paths::background_file()) {
                        Ok(()) => log!("background captured and saved"),
                        Err(error) => log!("background captured, but could not be saved: {error}"),
                    }
                }
                let spent = began.elapsed().as_secs_f32() * 1000.0;
                self.frame_ms = if self.frame_ms == 0.0 {
                    spent
                } else {
                    self.frame_ms + 0.1 * (spent - self.frame_ms)
                };
            }
            Ok(None) => {
                if self.last_picture_at.elapsed() > QUIET_FOR {
                    // A webcam that has gone quiet is treated as gone, so the
                    // picture does not stay frozen with no word of why.
                    self.source_failed(String::from(
                        "the webcam has sent no picture for three seconds",
                    ));
                    self.show_fallback(watched);
                } else if self.have_frame && watched {
                    // The webcam is slow. Keep the last picture fresh meanwhile.
                    self.link.write(&self.frame, clock::now());
                }
            }
            Err(error) => {
                self.source_failed(format!("{error:#}"));
                self.show_fallback(watched);
            }
        }
    }

    /// Hands the frame to the tracker, and acts on a gesture it has seen.
    fn follow_gesture(&mut self, now_ms: i64, capturing: bool, recording: bool) {
        self.tracked_frame = None;
        let (Some(tracker), Some(engine)) = (&self.tracker, &mut self.engine) else {
            return;
        };
        if !self.settings.gestures_on && !recording {
            // Nothing is being tracked. Say so, and leave no hand from
            // earlier standing on the overlay.
            self.tracking = Tracking {
                note: "gestures are switched off",
                ..Tracking::default()
            };
            return;
        }
        tracker.submit(&self.live_rgb, now_ms, engine.visibility().in_transition());
        self.tracked_frame = Some(now_ms);
        self.tracking = tracker.tracking();
        let made = tracker.take_toggles();
        // While the photo of the room is being taken, a gesture means nothing.
        if made == 0 || capturing || !self.settings.gestures_on {
            return;
        }
        match engine.trigger(Trigger::Toggle) {
            Ok(()) => {
                log!(
                    "gesture {}: {}",
                    self.settings.gesture,
                    engine.visibility().name()
                );
                self.gesture_refused = None;
            }
            Err(refused) => {
                log!(
                    "gesture {} seen, but not acted on: {}",
                    self.settings.gesture,
                    refused.explain()
                );
                let why = match refused {
                    Refused::NoBackground => "seen, but not enough of the room is known yet",
                    _ => "seen, but a transition was playing",
                };
                self.gesture_refused = Some((why, Instant::now()));
            }
        }
    }

    /// Brings `self.tracking` up to the frame about to be drawn on.
    ///
    /// The tracker works beside the picture and takes about as long as the
    /// picture does. Drawn without waiting, the overlay shows where the hand
    /// was a frame or two ago, and trails behind it. So with the overlay on,
    /// the frame waits a moment for its own tracking. The overlay is a tool
    /// for tuning a gesture; a few milliseconds are a fair price for it
    /// being right.
    fn tracking_for_overlay(&mut self, now_ms: i64, began: Instant) {
        let (Some(tracker), Some(frame)) = (&self.tracker, self.tracked_frame) else {
            self.overlay_behind_ms = 0.0;
            return;
        };
        // Wait for this frame's tracking, but not before the tracker has
        // looked at its first frame, since its models take a second to
        // load, and not when it is too slow to make it. Without waiting this
        // still takes the newest there is, which is newer than what was
        // known when the frame came in.
        let started = self.tracking.time_ms > 0;
        let patience = if frame == now_ms && started && self.tracking.frame_ms <= OVERLAY_TOO_SLOW {
            OVERLAY_PATIENCE.saturating_sub(began.elapsed())
        } else {
            Duration::ZERO
        };
        self.tracking = tracker.tracking_of(now_ms, patience);
        let behind = (now_ms - self.tracking.time_ms).clamp(0, 1000) as f32;
        self.overlay_behind_ms += 0.05 * (behind - self.overlay_behind_ms);
    }

    fn keep_link_open(&mut self) {
        // The camera part creates the memory the first time an app opens the
        // camera, so keep looking for it. Looking is cheap, and a short wait
        // here is a short wait before the app sees our picture.
        if self.link.is_open()
            || self
                .last_open_attempt
                .is_some_and(|at| at.elapsed() <= Duration::from_millis(50))
        {
            return;
        }
        self.last_open_attempt = Some(Instant::now());
        match self.link.open() {
            Ok(()) => log!("shared memory opened"),
            Err(reason) => {
                // "Not found" is normal until an app opens the camera.
                // Anything else is worth a line, once.
                if !reason.is_empty() && self.last_open_error.as_deref() != Some(reason.as_str()) {
                    log!("shared memory could not be opened: {reason}");
                    self.last_open_error = Some(reason);
                }
            }
        }
    }

    /// Hands `self.frame` to the camera and counts it.
    fn send(&mut self, watched: bool) {
        if !watched {
            return;
        }
        self.link.write(&self.frame, clock::now());
        self.sent += 1;
        self.counted += 1;
        let window = self.counted_from.elapsed();
        if window >= Duration::from_secs(1) {
            self.fps = self.counted as f32 / window.as_secs_f32();
            self.counted = 0;
            self.counted_from = Instant::now();
        }
    }

    /// Waits until the next frame is due, at 30 a second.
    fn pace(&mut self) {
        self.next_frame += Duration::from_secs(1) / FPS;
        let wait = self.next_frame.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            // Fell behind: don't try to catch up.
            self.next_frame = Instant::now();
        } else {
            std::thread::sleep(wait);
        }
    }

    /// Shows a card with `message` on it.
    fn show_card(&mut self, message: &str, watched: bool) {
        let previewed = self.preview.wanted();
        if watched || previewed {
            if self.card.0 != message {
                card::render(&mut self.out_rgb, message);
                rgb_to_nv12(&self.out_rgb, W, H, &mut self.card.1);
                self.card.0 = message.to_string();
                self.card_rgb.copy_from_slice(&self.out_rgb);
            }
            if watched {
                self.link.write(&self.card.1, clock::now());
            }
            if previewed {
                self.preview.publish(&self.card_rgb);
            }
        }
        self.have_frame = false;
        self.fps = 0.0;
        std::thread::sleep(Duration::from_millis(100));
    }

    /// What to show when there is no picture from the webcam.
    ///
    /// While the person is hidden that must never be anything that could show
    /// them, and a card would give the trick away, so it is the empty room.
    fn show_fallback(&mut self, watched: bool) {
        let hidden_room = self
            .engine
            .as_ref()
            .filter(|engine| engine.visibility() != Visibility::Visible)
            .and_then(|engine| engine.background().plate());
        if let Some(plate) = hidden_room {
            if watched {
                rgb_to_nv12(plate, W, H, &mut self.card.1);
                self.card.0.clear();
                self.link.write(&self.card.1, clock::now());
            }
            if self.preview.wanted() {
                self.preview.publish(plate);
            }
            self.have_frame = false;
            std::thread::sleep(Duration::from_millis(100));
            return;
        }
        let message = self
            .source_problem
            .clone()
            .unwrap_or_else(|| String::from("Starting the webcam."));
        self.show_card(&message, watched);
    }

    // --------------------------------------------------------------- status

    fn publish(&mut self) {
        let test_card = self.test_card_until.is_some();
        let picture = if test_card {
            String::from("test card")
        } else if let Some(source) = &self.source {
            source.name()
        } else {
            match &self.wanted {
                Wanted::Webcam if self.settings.webcam.is_empty() => {
                    String::from("the first webcam found, when an app uses the camera")
                }
                Wanted::Webcam => format!(
                    "webcam \"{}\", when an app uses the camera",
                    self.settings.webcam
                ),
                Wanted::File(path) => format!("picture file {}", path.display()),
            }
        };
        let (visibility, health, capture) = match &self.engine {
            Some(engine) => (
                engine.visibility(),
                engine.background().health(),
                engine.capture_progress().clone(),
            ),
            None => (Visibility::Visible, Health::None, CaptureProgress::Idle),
        };
        let (capture_name, capture_seconds, capture_problem) = match capture {
            CaptureProgress::Idle => ("idle", 0.0, None),
            CaptureProgress::CountingDown { seconds_left } => ("counting down", seconds_left, None),
            CaptureProgress::WaitingForEmptyRoom => ("waiting for an empty room", 0.0, None),
            CaptureProgress::Collecting => ("collecting", 0.0, None),
            CaptureProgress::Done => ("done", 0.0, None),
            CaptureProgress::Failed(reason) => ("failed", 0.0, Some(reason)),
        };
        let problem = self
            .engine_problem
            .clone()
            .or_else(|| self.source_problem.clone());
        let tracker_problem = self.tracker.as_ref().and_then(Tracker::problem);
        let (recording, recording_note) = match self.tracker.as_ref().map(Tracker::recording) {
            Some(Recording::Running { seconds_left }) => ("running", format!("{seconds_left:.1}")),
            Some(Recording::Done { frames, path }) => {
                ("done", format!("{frames} frames in {}", path.display()))
            }
            Some(Recording::Failed(reason)) => ("failed", reason),
            Some(Recording::Idle) | None => ("idle", String::new()),
        };
        let refused = self
            .gesture_refused
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(6))
            .map(|(why, _)| why);
        let gesture_note = match (&tracker_problem, refused) {
            (Some(problem), _) => problem.clone(),
            (None, Some(refused)) => refused.to_string(),
            (None, None) => self.tracking.note.to_string(),
        };

        let mut live = self.live.lock().unwrap_or_else(|p| p.into_inner());
        live.picture = picture;
        live.test_card = test_card;
        live.watched = self.was_watched;
        live.frames_sent = self.sent;
        live.frames_shown = self.link.frames_shown();
        live.visibility = visibility.name().to_string();
        live.person = if self.source.is_some() {
            self.person
        } else {
            0.0
        };
        live.background = health.name().to_string();
        live.room_seen = self
            .engine
            .as_ref()
            .map_or(0.0, |engine| engine.background().seen());
        live.learn_room = self.settings.learn_room;
        live.capture = capture_name.to_string();
        live.capture_seconds = capture_seconds;
        live.capture_problem = capture_problem;
        live.fps = self.fps;
        live.frame_ms = self.frame_ms;
        live.delay_work_ms = if self.fps > 0.0 {
            self.delay_work_ms
        } else {
            0.0
        };
        live.delay_wait_ms = if self.fps > 0.0 {
            self.link.wait_ms()
        } else {
            0.0
        };
        live.problem = problem;
        live.gesture = self.settings.gesture.clone();
        live.gestures_on =
            self.settings.gestures_on && self.tracker.is_some() && tracker_problem.is_none();
        live.gesture_note = gesture_note;
        live.gesture_progress = self.tracking.progress;
        live.hands = self.tracking.hands.len() as u32;
        live.tracking_rate = self.tracking.rate;
        live.tracking_ms = self.tracking.frame_ms;
        live.overlay = self.settings.overlay;
        live.overlay_behind_ms = if self.settings.overlay {
            self.overlay_behind_ms
        } else {
            0.0
        };
        live.recording = recording.to_string();
        live.recording_note = recording_note;
    }
}
