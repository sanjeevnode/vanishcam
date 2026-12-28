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

use crate::ipc::{self, Request, Response, Status};
use crate::logfile::log;
use crate::pipeline::{self, Command};
use crate::platform::Camera;

#[derive(Default)]
struct Shared {
    camera_listed: AtomicBool,
    camera_error: Mutex<Option<String>>,
}

pub fn run() -> anyhow::Result<ExitCode> {
    let listener = ipc::listen()
        .context("could not start listening for commands (is VanishCam already running?)")?;
    log!(
        "background program {} started",
        vanishcam_camera_link::VERSION
    );
    let started = Instant::now();
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared::default());

    // The camera is created on its own thread so commands are answered at once.
    let camera_thread = {
        let (shared, stop) = (Arc::clone(&shared), Arc::clone(&stop));
        std::thread::spawn(move || hold_camera(&shared, &stop))
    };
    let (pipeline, pipeline_thread) =
        pipeline::spawn(Arc::clone(&stop)).context("could not start the picture pipeline")?;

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
        let result = ipc::answer(connection, |request| match request {
            Request::Status => {
                let live = pipeline.live();
                Response::Status(Box::new(Status {
                    version: vanishcam_camera_link::VERSION.to_string(),
                    pid: std::process::id(),
                    uptime_seconds: started.elapsed().as_secs(),
                    camera_listed: shared.camera_listed.load(Ordering::SeqCst),
                    camera_error: shared
                        .camera_error
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone(),
                    picture: live.picture,
                    test_card: live.test_card,
                    watched: live.watched,
                    frames_sent: live.frames_sent,
                    frames_shown: live.frames_shown,
                    visibility: live.visibility,
                    person: live.person,
                    background: live.background,
                    capture: live.capture,
                    capture_seconds: live.capture_seconds,
                    capture_problem: live.capture_problem,
                    fps: live.fps,
                    frame_ms: live.frame_ms,
                    problem: live.problem,
                    gesture: live.gesture,
                    gestures_on: live.gestures_on,
                    gesture_note: live.gesture_note,
                    hands: live.hands,
                    tracking_rate: live.tracking_rate,
                    overlay: live.overlay,
                    recording: live.recording,
                    recording_note: live.recording_note,
                }))
            }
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
            Request::CaptureBackground { delay } => done(pipeline.ask(Command::Capture { delay })),
            Request::ClearBackground => done(pipeline.ask(Command::ClearBackground)),
            Request::SettingsChanged => done(pipeline.ask(Command::SettingsChanged)),
            Request::UseSource(source) => done(pipeline.ask(Command::UseSource(source))),
            Request::TestCard { seconds } => done(pipeline.ask(Command::TestCard { seconds })),
            Request::Record { path, seconds } => {
                done(pipeline.ask(Command::Record { path, seconds }))
            }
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
    let _ = pipeline_thread.join();
    let _ = camera_thread.join();
    drop(listener);
    log!("background program stopped");
    Ok(ExitCode::SUCCESS)
}

/// Creates the camera, keeps it for as long as the program runs, and removes it.
fn hold_camera(shared: &Shared, stop: &AtomicBool) {
    match Camera::start() {
        Ok(camera) => {
            log!("camera \"{}\" created", vanishcam_camera_link::CAMERA_NAME);
            shared.camera_listed.store(true, Ordering::SeqCst);
            {
                // The camera leaves Windows' list when this value goes.
                let _held = camera;
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            shared.camera_listed.store(false, Ordering::SeqCst);
            log!("camera removed");
        }
        Err(error) => {
            log!("camera could not be created: {error:#}");
            *shared
                .camera_error
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = Some(format!("{error:#}"));
        }
    }
}
