//! The background program: owns the camera and feeds it frames.
//!
//! For now the frames are a test card. The webcam, the outline, the gestures
//! and the effect replace it in later milestones; nothing else here changes.

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use interprocess::local_socket::traits::ListenerExt;
use vanishcam_camera_link::{clock, FPS, FRAME_BYTES, HEIGHT, WIDTH};
use vanishcam_engine::testcard;

use crate::ipc::{self, Request, Response, Status};
use crate::logfile::log;
use crate::platform::{Camera, FrameLink};

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    camera_listed: AtomicBool,
    camera_error: Mutex<Option<String>>,
    watched: AtomicBool,
    frames_sent: AtomicU64,
    frames_shown: AtomicU64,
}

pub fn run() -> anyhow::Result<ExitCode> {
    let listener = ipc::listen()
        .context("could not start listening for commands (is VanishCam already running?)")?;
    log!(
        "background program {} started",
        vanishcam_camera_link::VERSION
    );
    let started = Instant::now();
    let shared = Arc::new(Shared::default());

    // The camera is created on its own thread so commands are answered at once.
    let camera_thread = {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || hold_camera(&shared))
    };
    let frame_thread = {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || send_frames(&shared))
    };

    for connection in listener.incoming() {
        let connection = match connection {
            Ok(connection) => connection,
            Err(error) => {
                log!("a command could not connect: {error}");
                continue;
            }
        };
        let result = ipc::answer(connection, |request| match request {
            Request::Status => Response::Status(Status {
                version: vanishcam_camera_link::VERSION.to_string(),
                pid: std::process::id(),
                uptime_seconds: started.elapsed().as_secs(),
                camera_listed: shared.camera_listed.load(Ordering::SeqCst),
                camera_error: shared
                    .camera_error
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
                picture: String::from("test card"),
                watched: shared.watched.load(Ordering::SeqCst),
                frames_sent: shared.frames_sent.load(Ordering::SeqCst),
                frames_shown: shared.frames_shown.load(Ordering::SeqCst),
            }),
            Request::Stop => {
                shared.stop.store(true, Ordering::SeqCst);
                Response::Stopping
            }
        });
        if let Err(error) = result {
            log!("a command could not be answered: {error}");
        }
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
    }

    // Stop listening first, so `vanishcam stop` sees the program as gone only
    // once the camera really is.
    let _ = frame_thread.join();
    let _ = camera_thread.join();
    drop(listener);
    log!("background program stopped");
    Ok(ExitCode::SUCCESS)
}

/// Creates the camera, keeps it for as long as the program runs, and removes it.
fn hold_camera(shared: &Shared) {
    match Camera::start() {
        Ok(camera) => {
            log!("camera \"{}\" created", vanishcam_camera_link::CAMERA_NAME);
            shared.camera_listed.store(true, Ordering::SeqCst);
            {
                // The camera leaves Windows' list when this value goes.
                let _held = camera;
                while !shared.stop.load(Ordering::SeqCst) {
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

/// Writes frames into the shared memory, but only while an app is watching.
fn send_frames(shared: &Shared) {
    let (width, height) = (WIDTH as usize, HEIGHT as usize);
    let interval = Duration::from_secs(1) / FPS;
    let mut link = FrameLink::new();
    let mut frame = vec![0u8; FRAME_BYTES];
    let mut sent = 0u64;
    let mut last_open_attempt: Option<Instant> = None;
    let mut last_open_error: Option<String> = None;
    let mut next_frame = Instant::now();
    let mut was_watched = false;

    while !shared.stop.load(Ordering::SeqCst) {
        // The camera part creates the memory the first time an app opens the
        // camera, so keep looking for it. Looking is cheap, and a short wait
        // here is a short wait before the app sees our picture.
        if !link.is_open()
            && last_open_attempt.is_none_or(|at| at.elapsed() > Duration::from_millis(50))
        {
            last_open_attempt = Some(Instant::now());
            match link.open() {
                Ok(()) => log!("shared memory opened"),
                Err(reason) => {
                    // "Not found" is normal until an app opens the camera.
                    // Anything else is worth a line, once.
                    if !reason.is_empty() && last_open_error.as_deref() != Some(reason.as_str()) {
                        log!("shared memory could not be opened: {reason}");
                        last_open_error = Some(reason);
                    }
                }
            }
        }

        let now = clock::now();
        let watched = link.is_watched(now);
        if watched != was_watched {
            log!(
                "{}",
                if watched {
                    "an app started using the camera"
                } else {
                    "no app is using the camera any more"
                }
            );
            was_watched = watched;
            next_frame = Instant::now();
        }
        shared.watched.store(watched, Ordering::SeqCst);
        shared
            .frames_shown
            .store(link.frames_shown(), Ordering::SeqCst);

        if !watched {
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }

        testcard::render_nv12(&mut frame, width, height, sent);
        link.write(&frame, now);
        sent += 1;
        shared.frames_sent.store(sent, Ordering::SeqCst);

        next_frame += interval;
        let wait = next_frame.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            // Fell behind: don't try to catch up.
            next_frame = Instant::now();
        } else {
            std::thread::sleep(wait);
        }
    }
}
