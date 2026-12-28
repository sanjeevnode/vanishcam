//! `vanishcam`: the command, and the background program it controls.
//!
//! One executable plays both roles. `vanishcam start` launches a second copy
//! of itself with no window; every other command connects to that copy, sends
//! one request, prints the answer and exits.

mod background;
mod ipc;
mod logfile;
mod paths;
mod platform;

use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};

use ipc::{Request, Response, Status};

#[derive(Parser)]
#[command(name = "vanishcam", version = vanishcam_camera_link::VERSION, about = "Disappear from your camera with a gesture.", long_about = None, disable_help_subcommand = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start VanishCam. The first time, it also adds the camera to Windows,
    /// which asks for administrator permission once
    Start,
    /// Stop the background program. "VanishCam" goes from camera lists
    Stop,
    /// Show what VanishCam is doing right now
    Status,
    /// Add, update or remove the VanishCam camera in Windows by hand
    Camera {
        #[command(subcommand)]
        action: CameraAction,
    },
    /// Open the VanishCam camera the way an app would, and check the picture
    Selftest,
    /// Check that everything VanishCam needs is in place
    Doctor,
    /// Show the end of the logs
    Logs,
    /// The background program itself. Started by `vanishcam start`
    #[command(name = "__background", hide = true)]
    Background,
    /// The administrator half of `camera install` and `camera uninstall`
    #[command(name = "__elevated", hide = true)]
    Elevated {
        action: String,
        report: std::path::PathBuf,
    },
}

#[derive(Subcommand)]
enum CameraAction {
    /// Add or update the camera. `vanishcam start` does this by itself when needed
    Install,
    /// Remove the camera. Asks for administrator permission
    Uninstall,
    /// Show whether the camera is registered
    Status,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Start => start(),
        Command::Stop => stop(),
        Command::Status => status(),
        Command::Camera {
            action: CameraAction::Install,
        } => platform::camera_install(),
        Command::Camera {
            action: CameraAction::Uninstall,
        } => platform::camera_uninstall(),
        Command::Camera {
            action: CameraAction::Status,
        } => platform::camera_status(),
        Command::Selftest => selftest(),
        Command::Doctor => platform::doctor(),
        Command::Logs => logs(),
        Command::Background => background::run(),
        Command::Elevated { action, report } => platform::elevated(&action, &report),
    };
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("vanishcam: {error:#}");
            ExitCode::FAILURE
        }
    }
}

const NOT_RUNNING: &str = "VanishCam is not running. Start it with `vanishcam start`.";

fn start() -> anyhow::Result<ExitCode> {
    if ipc::send(&Request::Status)?.is_some() {
        println!("VanishCam is already running.");
        return Ok(ExitCode::SUCCESS);
    }
    platform::ready_to_start()?;
    platform::spawn_background()?;

    // Wait for the background program to answer, then see how the camera went.
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(Response::Status(status)) = ipc::send(&Request::Status)? {
            if status.camera_listed || status.camera_error.is_some() {
                break status;
            }
        }
        if Instant::now() > deadline {
            anyhow::bail!("the background program did not start within 15 seconds. `vanishcam logs` shows why.");
        }
        std::thread::sleep(Duration::from_millis(100));
    };

    if let Some(error) = status.camera_error {
        let _ = ipc::send(&Request::Stop);
        anyhow::bail!("the camera could not be created: {error}\nRun `vanishcam doctor` to see what is missing.");
    }
    println!("VanishCam is running.");
    if cfg!(windows) {
        println!(
            "In your app, choose the camera whose name starts with \"{}\".",
            vanishcam_camera_link::CAMERA_NAME
        );
        println!(
            "Windows lists it as \"{} (Windows Virtual Camera)\". For now it shows a test card.",
            vanishcam_camera_link::CAMERA_NAME
        );
    } else {
        println!("There is no camera on this system: the camera only exists on Windows 11.");
    }
    println!("Stop it with `vanishcam stop`.");
    Ok(ExitCode::SUCCESS)
}

fn stop() -> anyhow::Result<ExitCode> {
    if ipc::send(&Request::Stop)?.is_none() {
        println!("VanishCam was not running.");
        return Ok(ExitCode::SUCCESS);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while ipc::send(&Request::Status)?.is_some() {
        if Instant::now() > deadline {
            anyhow::bail!("the background program did not stop within 10 seconds.");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("VanishCam has stopped. The camera is gone from camera lists.");
    Ok(ExitCode::SUCCESS)
}

fn print_status(status: &Status) {
    println!(
        "VanishCam {} is running (process {}, up {} s)",
        status.version, status.pid, status.uptime_seconds
    );
    match (&status.camera_error, status.camera_listed) {
        (Some(error), _) => println!("  Camera        not created: {error}"),
        (None, true) if !cfg!(windows) => {
            println!("  Camera        none on this system: the camera only exists on Windows 11")
        }
        (None, true) => println!(
            "  Camera        \"{}\" is in camera lists",
            vanishcam_camera_link::CAMERA_NAME
        ),
        (None, false) => println!("  Camera        starting"),
    }
    println!("  Picture       {}", status.picture);
    println!(
        "  Watched       {}",
        if status.watched {
            "yes, an app is using the camera"
        } else {
            "no app is using the camera"
        }
    );
    println!(
        "  Frames        {} sent, {} shown",
        status.frames_sent, status.frames_shown
    );
}

fn status() -> anyhow::Result<ExitCode> {
    match ipc::send(&Request::Status)? {
        Some(Response::Status(status)) => {
            print_status(&status);
            Ok(ExitCode::SUCCESS)
        }
        Some(other) => anyhow::bail!("unexpected answer from the background program: {other:?}"),
        None => {
            println!("{NOT_RUNNING}");
            Ok(ExitCode::from(3))
        }
    }
}

fn selftest() -> anyhow::Result<ExitCode> {
    if ipc::send(&Request::Status)?.is_none() {
        println!("{NOT_RUNNING}");
        return Ok(ExitCode::from(3));
    }
    platform::selftest()
}

fn logs() -> anyhow::Result<ExitCode> {
    for (title, path) in [
        ("Background program", paths::app_log()),
        ("Camera part", paths::camera_log()),
    ] {
        println!("== {title}: {}", path.display());
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let lines: Vec<&str> = text.lines().collect();
                for line in &lines[lines.len().saturating_sub(40)..] {
                    println!("{line}");
                }
            }
            Err(error) => println!("(nothing to show: {error})"),
        }
        println!();
    }
    Ok(ExitCode::SUCCESS)
}
