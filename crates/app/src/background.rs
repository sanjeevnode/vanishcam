//! The background program: owns the camera and answers commands.
//!
//! The picture itself is the pipeline's job; see `pipeline.rs`.

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use interprocess::local_socket::traits::ListenerExt;
use vanishcam_engine::Trigger;

use crate::dashboard::Dashboard;
use crate::ipc::{self, Request, Response, Status};
use crate::logfile::log;
use crate::pipeline::{self, Command};
use crate::platform::{Camera, Desk, DeskWanted};
use crate::settings::Settings;
use crate::shortcut::Shortcut;

/// How the icon by the clock and the keyboard shortcut stand.
#[derive(Debug, Clone, Default)]
pub struct DeskState {
    pub tray_shown: bool,
    pub shortcut: Option<String>,
    pub problem: Option<String>,
}

/// What the whole background program shares: the camera's state, the way to
/// the pipeline, and the dashboard if it is on.
pub struct Core {
    pub pipeline: pipeline::Handle,
    started: Instant,
    camera_listed: AtomicBool,
    camera_error: Mutex<Option<String>>,
    /// The port the dashboard answers on, and why it is not on if it should be.
    dashboard_port: Mutex<Option<u16>>,
    dashboard_problem: Mutex<Option<String>>,
    desk: Mutex<DeskState>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Core {
    // Only Windows has a desktop thread to report anything.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn set_desk(&self, state: DeskState) {
        *lock(&self.desk) = state;
    }

    /// Everything `vanishcam status` and the dashboard show.
    pub fn status(&self) -> Status {
        let live = self.pipeline.live();
        let desk = lock(&self.desk).clone();
        Status {
            version: vanishcam_camera_link::VERSION.to_string(),
            pid: std::process::id(),
            uptime_seconds: self.started.elapsed().as_secs(),
            camera_listed: self.camera_listed.load(Ordering::SeqCst),
            camera_error: lock(&self.camera_error).clone(),
            picture: live.picture,
            test_card: live.test_card,
            watched: live.watched,
            frames_sent: live.frames_sent,
            frames_shown: live.frames_shown,
            visibility: live.visibility,
            person: live.person,
            background: live.background,
            room_seen: live.room_seen,
            learn_room: live.learn_room,
            capture: live.capture,
            capture_seconds: live.capture_seconds,
            capture_problem: live.capture_problem,
            fps: live.fps,
            frame_ms: live.frame_ms,
            delay_work_ms: live.delay_work_ms,
            delay_wait_ms: live.delay_wait_ms,
            problem: live.problem,
            gesture: live.gesture,
            gestures_on: live.gestures_on,
            gesture_note: live.gesture_note,
            gesture_progress: live.gesture_progress,
            hands: live.hands,
            tracking_rate: live.tracking_rate,
            tracking_ms: live.tracking_ms,
            overlay: live.overlay,
            overlay_behind_ms: live.overlay_behind_ms,
            recording: live.recording,
            recording_note: live.recording_note,
            dashboard_port: *lock(&self.dashboard_port),
            dashboard_problem: lock(&self.dashboard_problem).clone(),
            tray: desk.tray_shown,
            shortcut: desk.shortcut,
            desk_problem: desk.problem,
        }
    }
}

/// Starts, stops or moves the dashboard so that it matches the settings.
fn match_dashboard(running: &mut Option<Dashboard>, core: &Arc<Core>) {
    let settings = Settings::load().unwrap_or_default();
    let wanted = settings.dashboard.then_some(settings.dashboard_port);
    if running.as_ref().map(Dashboard::port) == wanted {
        return;
    }
    // Stop the old one first: its port may be the one that is wanted.
    *running = None;
    *lock(&core.dashboard_port) = None;
    *lock(&core.dashboard_problem) = None;
    if let Some(port) = wanted {
        match Dashboard::start(port, Arc::clone(core)) {
            Ok(dashboard) => {
                *lock(&core.dashboard_port) = Some(port);
                *running = Some(dashboard);
            }
            Err(problem) => {
                log!("dashboard not started: {problem}");
                *lock(&core.dashboard_problem) = Some(problem);
            }
        }
    }
}

/// What the settings ask of the desktop: the icon and the shortcut.
fn desk_wanted() -> DeskWanted {
    let settings = Settings::load().unwrap_or_default();
    DeskWanted {
        tray: settings.tray,
        shortcut: Shortcut::parse(&settings.shortcut).ok(),
    }
}

pub fn run() -> anyhow::Result<ExitCode> {
    // The background program has nowhere to print. If any part of it fails
    // outright, leave the reason in the log before it stops.
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |failure| {
        log!("FAILED and must stop: {failure}");
        print(failure);
    }));
    let listener = ipc::listen()
        .context("could not start listening for commands (is VanishCam already running?)")?;
    log!(
        "background program {} started",
        vanishcam_camera_link::VERSION
    );
    let stop = Arc::new(AtomicBool::new(false));
    let (pipeline, pipeline_thread) =
        pipeline::spawn(Arc::clone(&stop)).context("could not start the picture pipeline")?;
    let core = Arc::new(Core {
        pipeline,
        started: Instant::now(),
        camera_listed: AtomicBool::new(false),
        camera_error: Mutex::new(None),
        dashboard_port: Mutex::new(None),
        dashboard_problem: Mutex::new(None),
        desk: Mutex::new(DeskState::default()),
    });

    // The camera is created on its own thread so commands are answered at once.
    let camera_thread = {
        let (core, stop) = (Arc::clone(&core), Arc::clone(&stop));
        std::thread::spawn(move || hold_camera(&core, &stop))
    };
    let mut dashboard = None;
    match_dashboard(&mut dashboard, &core);
    let desk = Desk::start(Arc::clone(&core), Arc::clone(&stop), desk_wanted());

    for connection in listener.incoming() {
        let connection = match connection {
            Ok(connection) => connection,
            Err(error) => {
                log!("a command could not connect: {error}");
                continue;
            }
        };
        let done = |answer: Result<String, String>| match answer {
            Ok(text) => Response::Done(text),
            Err(text) => Response::Error(text),
        };
        let pipeline = &core.pipeline;
        let result = ipc::answer(connection, |request| match request {
            Request::Status => Response::Status(Box::new(core.status())),
            Request::Stop => {
                stop.store(true, Ordering::SeqCst);
                Response::Stopping
            }
            Request::Trigger(name) => match name.as_str() {
                "disappear" => done(pipeline.ask(Command::Trigger(Trigger::Disappear))),
                "reappear" => done(pipeline.ask(Command::Trigger(Trigger::Reappear))),
                "toggle" => done(pipeline.ask(Command::Trigger(Trigger::Toggle))),
                other => Response::Error(format!("unknown trigger `{other}`")),
            },
            Request::CaptureBackground { delay, anyway } => {
                done(pipeline.ask(Command::Capture { delay, anyway }))
            }
            Request::ClearBackground => done(pipeline.ask(Command::ClearBackground)),
            Request::SettingsChanged => {
                let answer = pipeline.ask(Command::SettingsChanged);
                if answer.is_ok() {
                    match_dashboard(&mut dashboard, &core);
                    desk.apply(desk_wanted());
                }
                done(answer)
            }
            Request::UseSource(source) => done(pipeline.ask(Command::UseSource(source))),
            Request::TestCard { seconds } => done(pipeline.ask(Command::TestCard { seconds })),
            Request::Record { path, seconds } => {
                done(pipeline.ask(Command::Record { path, seconds }))
            }
            Request::DashboardLink => match (&dashboard, lock(&core.dashboard_problem).clone()) {
                (Some(dashboard), _) => Response::Done(dashboard.link()),
                (None, Some(problem)) => {
                    Response::Error(format!("the dashboard is not on: {problem}"))
                }
                (None, None) => Response::Error(String::from(
                    "the dashboard is off. `vanishcam dashboard on` switches it on.",
                )),
            },
        });
        if let Err(error) = result {
            log!("a command could not be answered: {error}");
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
    }

    // Stop listening last, so `vanishcam stop` sees the program as gone only
    // once the camera really is.
    drop(dashboard);
    desk.join();
    let _ = pipeline_thread.join();
    let _ = camera_thread.join();
    drop(listener);
    log!("background program stopped");
    Ok(ExitCode::SUCCESS)
}

/// Creates the camera, keeps it for as long as the program runs, and removes it.
fn hold_camera(core: &Core, stop: &AtomicBool) {
    match Camera::start() {
        Ok(camera) => {
            log!("camera \"{}\" created", vanishcam_camera_link::CAMERA_NAME);
            core.camera_listed.store(true, Ordering::SeqCst);
            {
                // The camera leaves Windows' list when this value goes.
                let _held = camera;
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            core.camera_listed.store(false, Ordering::SeqCst);
            log!("camera removed");
        }
        Err(error) => {
            log!("camera could not be created: {error:#}");
            *lock(&core.camera_error) = Some(format!("{error:#}"));
        }
    }
}
