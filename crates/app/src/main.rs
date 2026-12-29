//! `vanishcam`: the command, and the background program it controls.
//!
//! One executable plays both roles. `vanishcam start` launches a second copy
//! of itself with no window; every other command connects to that copy, sends
//! one request, prints the answer and exits.

mod background;
mod dashboard;
mod ipc;
mod logfile;
mod paths;
mod pipeline;
mod platform;
mod settings;
mod shortcut;
mod source;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};

use ipc::{Request, Response, Status};
use settings::Settings;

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
    Start {
        /// How Windows starts VanishCam at sign-in: no window, no questions
        #[arg(long, hide = true)]
        hidden: bool,
    },
    /// Stop the background program. "VanishCam" goes from camera lists
    Stop,
    /// Show what VanishCam is doing right now
    Status,
    /// Vanish from the picture
    Disappear,
    /// Come back into the picture
    Reappear,
    /// Vanish if you are showing, come back if you are not
    Toggle,
    /// What VanishCam knows of your room, which takes your place when you
    /// vanish. It learns the room by itself; a photo of it empty is optional
    Background {
        #[command(subcommand)]
        action: BackgroundAction,
    },
    /// List the five gestures and show which one is active
    Gestures,
    /// Choose the gesture, or switch gestures on and off
    Gesture {
        #[command(subcommand)]
        action: GestureAction,
    },
    /// Draw what the tracker sees onto the picture, for learning and tuning
    /// a gesture. Others see it too, so keep it off in a real call
    Overlay {
        #[command(subcommand)]
        switch: Switch,
    },
    /// Write the tracked points of your hands and face to a file, as
    /// numbers only, for working out why a gesture misbehaves
    Record {
        file: PathBuf,
        /// How long to record for
        #[arg(long, default_value_t = 10.0)]
        seconds: f32,
    },
    /// The overview page in your browser: the preview, the status and the
    /// gesture picker. Off unless you switch it on
    Dashboard {
        #[command(subcommand)]
        action: DashboardAction,
    },
    /// The icon by the clock, with a small menu. Off unless you switch it on
    Tray {
        #[command(subcommand)]
        switch: Switch,
    },
    /// Start VanishCam when you sign in to Windows. Off unless you switch it on
    Autostart {
        #[command(subcommand)]
        switch: Switch,
    },
    /// List the webcams VanishCam can use
    Webcams,
    /// Choose the webcam, by its number in `vanishcam webcams` or by name.
    /// `auto` goes back to the first one found
    Webcam { which: String },
    /// Show one setting, or all of them
    Get { name: Option<String> },
    /// Change a setting. `vanishcam get` lists them
    Set { name: String, value: String },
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
    RunBackground,
    /// The administrator half of `camera install` and `camera uninstall`
    #[command(name = "__elevated", hide = true)]
    Elevated { action: String, report: PathBuf },
    /// Read pictures from a file instead of the webcam; `webcam` goes back
    #[command(name = "__source", hide = true)]
    Source { source: String },
    /// Show the test card for some seconds; 0 ends it
    #[command(name = "__testcard", hide = true)]
    TestCard { seconds: u32 },
    /// Capture a background, vanish and come back, with a photo of a person
    /// in front of a plain wall in place of the webcam, watching the camera
    /// the way an app would
    #[command(name = "__e2e", hide = true)]
    EndToEnd { person: PathBuf },
    /// Read the VanishCam camera with the code that reads webcams
    #[command(name = "__webcamtest", hide = true)]
    WebcamTest,
    /// Press a keyboard shortcut, to check that it is acted on
    #[command(name = "__presskeys", hide = true)]
    PressKeys { shortcut: String },
}

#[derive(Subcommand)]
enum BackgroundAction {
    /// Take a photo of the empty room, which makes the whole room known at
    /// once. Optional. Step out of the picture before the countdown ends
    Capture {
        /// Seconds to wait before taking it
        #[arg(long, default_value_t = 5.0)]
        delay: f32,
        /// Take the photo even if VanishCam thinks someone is in it. For a
        /// room where it sees a person in a coat on a chair
        #[arg(long)]
        anyway: bool,
    },
    /// Show how much of the room is known and how well that still fits
    Status,
    /// Forget the room and throw the photo away
    Clear,
}

#[derive(Subcommand)]
enum GestureAction {
    /// Make this the gesture: forehead, wipe, poof, circle or snap
    Use { name: String },
    /// Look for the gesture
    On,
    /// Stop looking for it. The commands still work
    Off,
}

#[derive(Subcommand)]
enum DashboardAction {
    /// Switch the dashboard on and print its link
    On,
    /// Switch it off
    Off,
    /// Open it in your browser
    Open,
}

#[derive(Subcommand, Clone, Copy)]
enum Switch {
    On,
    Off,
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
        Command::Start { hidden } => start(hidden),
        Command::Stop => stop(),
        Command::Status => status(),
        Command::Disappear => ask(Request::Trigger(String::from("disappear"))),
        Command::Reappear => ask(Request::Trigger(String::from("reappear"))),
        Command::Toggle => ask(Request::Trigger(String::from("toggle"))),
        Command::Background {
            action: BackgroundAction::Capture { delay, anyway },
        } => background_capture(delay, anyway),
        Command::Background {
            action: BackgroundAction::Status,
        } => background_status(),
        Command::Background {
            action: BackgroundAction::Clear,
        } => ask(Request::ClearBackground),
        Command::Gestures => gestures(),
        Command::Gesture {
            action: GestureAction::Use { name },
        } => set("gesture", &name),
        Command::Gesture {
            action: GestureAction::On,
        } => set("gestures_on", "on"),
        Command::Gesture {
            action: GestureAction::Off,
        } => set("gestures_on", "off"),
        Command::Overlay { switch: Switch::On } => set("overlay", "on"),
        Command::Overlay {
            switch: Switch::Off,
        } => set("overlay", "off"),
        Command::Record { file, seconds } => record(&file, seconds),
        Command::Dashboard {
            action: DashboardAction::On,
        } => dashboard_on(),
        Command::Dashboard {
            action: DashboardAction::Off,
        } => set("dashboard", "off"),
        Command::Dashboard {
            action: DashboardAction::Open,
        } => dashboard_open(),
        Command::Tray { switch: Switch::On } => set("tray", "on"),
        Command::Tray {
            switch: Switch::Off,
        } => set("tray", "off"),
        Command::Autostart { switch } => autostart(matches!(switch, Switch::On)),
        Command::PressKeys { shortcut } => press_keys(&shortcut),
        Command::Webcams => webcams(),
        Command::Webcam { which } => choose_webcam(&which),
        Command::Get { name } => get(name.as_deref()),
        Command::Set { name, value } => set(&name, &value),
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
        Command::RunBackground => background::run(),
        Command::Elevated { action, report } => platform::elevated(&action, &report),
        Command::Source { source } => ask(Request::UseSource(source)),
        Command::TestCard { seconds } => ask(Request::TestCard { seconds }),
        Command::EndToEnd { person } => platform::end_to_end(&person),
        Command::WebcamTest => platform::webcam_test(),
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
/// The exit code for "VanishCam is not running".
const EXIT_NOT_RUNNING: u8 = 3;

/// Sends a request that is answered with one line, and prints the line.
fn ask(request: Request) -> anyhow::Result<ExitCode> {
    match ipc::send(&request)? {
        Some(Response::Done(text)) => {
            println!("{text}");
            Ok(ExitCode::SUCCESS)
        }
        Some(Response::Error(text)) => {
            eprintln!("vanishcam: {text}");
            Ok(ExitCode::FAILURE)
        }
        Some(other) => anyhow::bail!("unexpected answer from the background program: {other:?}"),
        None => {
            println!("{NOT_RUNNING}");
            Ok(ExitCode::from(EXIT_NOT_RUNNING))
        }
    }
}

fn start(hidden: bool) -> anyhow::Result<ExitCode> {
    if hidden {
        // Started by Windows at sign-in. There is no terminal to talk to:
        // get the window out of the way, start, and leave the rest to the log.
        platform::hide_console();
        if ipc::status()?.is_none() {
            match platform::ready_to_start(true) {
                Ok(()) => platform::spawn_background()?,
                Err(error) => logfile::write(format_args!("not started at sign-in: {error:#}")),
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if ipc::status()?.is_some() {
        println!("VanishCam is already running.");
        return Ok(ExitCode::SUCCESS);
    }
    platform::ready_to_start(false)?;
    platform::spawn_background()?;

    // Wait for the background program to answer, then see how the camera went.
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = ipc::status()? {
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
            "Windows lists it as \"{} (Windows Virtual Camera)\". It shows your webcam.",
            vanishcam_camera_link::CAMERA_NAME
        );
    } else {
        println!("There is no camera on this system: the camera only exists on Windows 11.");
    }
    if let Some(problem) = &status.problem {
        println!("Problem: {problem}");
    }
    if status.learn_room {
        println!("Vanish with the gesture or `vanishcam disappear`, come back with `vanishcam reappear`.");
        println!(
            "VanishCam learns your room by itself while the picture runs. No photo is needed."
        );
    } else if status.background == "none" {
        println!("To vanish, VanishCam needs a photo of your empty room: `vanishcam background capture`.");
    } else {
        println!("Vanish with `vanishcam disappear`, come back with `vanishcam reappear`.");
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
    while ipc::status()?.is_some() {
        if Instant::now() > deadline {
            anyhow::bail!("the background program did not stop within 10 seconds.");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("VanishCam has stopped. The camera is gone from camera lists.");
    Ok(ExitCode::SUCCESS)
}

fn describe_background(status: &Status) -> String {
    let seen = (status.room_seen * 100.0).floor();
    match status.background.as_str() {
        "none" if status.learn_room => String::from("nothing of the room is known yet. VanishCam learns it while the picture runs: it takes a second or two"),
        "none" => String::from("none yet. Take one with `vanishcam background capture`"),
        // Part of the room has never been seen without you in front of it.
        _ if status.room_seen < 0.995 => format!("{seen:.0}% of the room is known; the rest is guessed until you lean or step out of the picture for a moment"),
        "good" => String::from("good, all of the room is known"),
        "drifting" => String::from("drifting: the room has changed a little"),
        "needs recapture" => String::from("needs recapture: the room no longer looks like the photo. Run `vanishcam background capture`"),
        other => other.to_string(),
    }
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
    if status.person > 0.0 {
        println!(
            "  You           {}, filling {:.0}% of the picture",
            status.visibility,
            status.person * 100.0
        );
    } else {
        println!("  You           {}", status.visibility);
    }
    println!("  Room          {}", describe_background(status));
    if status.capture != "idle" && status.capture != "done" {
        match &status.capture_problem {
            Some(problem) => println!("  Capture       failed: {problem}"),
            None => println!("  Capture       {}", status.capture),
        }
    }
    if !status.gestures_on {
        println!(
            "  Gesture       {}, switched off{}",
            status.gesture,
            if status.gesture_note.is_empty() || status.gesture_note == "gestures are switched off"
            {
                String::new()
            } else {
                format!(": {}", status.gesture_note)
            }
        );
    } else if status.tracking_rate > 0.0 {
        println!(
            "  Gesture       {}: {} ({} hand(s) in the picture, tracked {:.0} times a second, {:.0} ms each)",
            status.gesture,
            if status.gesture_note.is_empty() {
                "ready"
            } else {
                &status.gesture_note
            },
            status.hands,
            status.tracking_rate,
            status.tracking_ms
        );
    } else {
        println!(
            "  Gesture       {}, looked for while an app uses the camera",
            status.gesture
        );
    }
    if status.overlay {
        println!(
            "  Overlay       on, {}. Others see it too; `vanishcam overlay off` removes it",
            status.overlay_words()
        );
    }
    if status.recording == "running" {
        println!("  Recording     {} s left", status.recording_note);
    }
    match (&status.dashboard_port, &status.dashboard_problem) {
        (Some(port), _) => {
            println!("  Dashboard     on, at port {port}. `vanishcam dashboard open` shows it")
        }
        (None, Some(problem)) => println!("  Dashboard     not on: {problem}"),
        (None, None) => {}
    }
    if status.tray {
        println!("  Tray icon     showing");
    }
    if let Some(shortcut) = &status.shortcut {
        println!("  Shortcut      {shortcut} hides you and brings you back");
    }
    if let Some(problem) = &status.desk_problem {
        println!("  Desktop       {problem}");
    }
    if status.fps > 0.0 {
        println!(
            "  Speed         {:.1} frames per second, {:.0} ms a frame",
            status.fps, status.frame_ms
        );
        println!("  Delay         {}", status.delay_words());
    }
    println!(
        "  Frames        {} sent, {} shown",
        status.frames_sent, status.frames_shown
    );
    if let Some(problem) = &status.problem {
        println!("  Problem       {problem}");
    }
}

fn status() -> anyhow::Result<ExitCode> {
    match ipc::status()? {
        Some(status) => {
            print_status(&status);
            Ok(ExitCode::SUCCESS)
        }
        None => {
            println!("{NOT_RUNNING}");
            Ok(ExitCode::from(EXIT_NOT_RUNNING))
        }
    }
}

fn background_status() -> anyhow::Result<ExitCode> {
    match ipc::status()? {
        Some(status) => {
            println!("Room: {}", describe_background(&status));
            if paths::background_file().exists() {
                println!(
                    "The photo you took is kept in {}",
                    paths::background_file().display()
                );
            } else if status.learn_room {
                println!("What it has learned is kept in memory only, and is learned again after a restart.");
            }
            Ok(ExitCode::SUCCESS)
        }
        None => {
            println!("{NOT_RUNNING}");
            Ok(ExitCode::from(EXIT_NOT_RUNNING))
        }
    }
}

fn background_capture(delay: f32, anyway: bool) -> anyhow::Result<ExitCode> {
    if !(0.0..=120.0).contains(&delay) {
        anyhow::bail!("the delay must be between 0 and 120 seconds");
    }
    match ipc::send(&Request::CaptureBackground { delay, anyway })? {
        Some(Response::Done(_)) => {}
        Some(Response::Error(text)) => {
            eprintln!("vanishcam: {text}");
            return Ok(ExitCode::FAILURE);
        }
        Some(other) => anyhow::bail!("unexpected answer from the background program: {other:?}"),
        None => {
            println!("{NOT_RUNNING}");
            return Ok(ExitCode::from(EXIT_NOT_RUNNING));
        }
    }
    println!("Step out of the picture now. Taking the photo in {delay:.0} seconds.");

    let deadline = Instant::now() + Duration::from_secs_f32(delay + 60.0);
    let mut last_said = String::new();
    loop {
        let Some(status) = ipc::status()? else {
            println!("VanishCam stopped before the photo was taken.");
            return Ok(ExitCode::from(EXIT_NOT_RUNNING));
        };
        let say = match status.capture.as_str() {
            "counting down" => format!("  {:.0}...", status.capture_seconds.ceil()),
            "waiting for an empty room" => {
                String::from("  Someone is still in the picture. Waiting for them to leave.")
            }
            "collecting" => String::from("  Taking the photo."),
            "done" => {
                println!("Done. The background is saved. Vanish with `vanishcam disappear`.");
                return Ok(ExitCode::SUCCESS);
            }
            "failed" => {
                let reason = status
                    .capture_problem
                    .unwrap_or_else(|| String::from("no reason was given"));
                println!("The photo was not taken: {reason}.");
                if reason.contains("shaped like a person") {
                    println!("If the picture really was empty, `vanishcam background capture --anyway` takes the photo regardless.");
                }
                return Ok(ExitCode::FAILURE);
            }
            _ => String::new(),
        };
        if !say.is_empty() && say != last_said {
            println!("{say}");
            last_said = say;
        }
        if Instant::now() > deadline {
            anyhow::bail!("the photo was not taken in time. `vanishcam status` shows what VanishCam is doing.");
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn gestures() -> anyhow::Result<ExitCode> {
    use vanishcam_engine::gestures::GestureKind;
    let settings = Settings::load()?;
    let active = settings.gesture_kind();
    for kind in GestureKind::ALL {
        let mark = if kind == active { "*" } else { " " };
        println!("{mark} {:<9} {}", kind.name(), kind.title());
        println!("            {}", kind.how());
    }
    println!();
    println!(
        "* is the one in use. Gestures are {}. The same gesture hides you and brings you back.",
        if settings.gestures_on { "on" } else { "off" }
    );
    println!("Choose with `vanishcam gesture use <name>`. To practise, `vanishcam overlay on` shows what VanishCam sees.");
    Ok(ExitCode::SUCCESS)
}

fn record(file: &std::path::Path, seconds: f32) -> anyhow::Result<ExitCode> {
    if !(1.0..=120.0).contains(&seconds) {
        anyhow::bail!("the length must be between 1 and 120 seconds");
    }
    // The background program writes the file, and its folder is not this one.
    let file = std::path::absolute(file)?;
    let request = Request::Record {
        path: file.to_string_lossy().into_owned(),
        seconds,
    };
    match ipc::send(&request)? {
        Some(Response::Done(_)) => {}
        Some(Response::Error(text)) => {
            eprintln!("vanishcam: {text}");
            return Ok(ExitCode::FAILURE);
        }
        Some(other) => anyhow::bail!("unexpected answer from the background program: {other:?}"),
        None => {
            println!("{NOT_RUNNING}");
            return Ok(ExitCode::from(EXIT_NOT_RUNNING));
        }
    }
    println!(
        "Recording the points of your hands and face for {seconds:.0} seconds. No picture is kept."
    );
    let deadline = Instant::now() + Duration::from_secs_f32(seconds + 30.0);
    loop {
        let Some(status) = ipc::status()? else {
            println!("VanishCam stopped before the recording was finished.");
            return Ok(ExitCode::from(EXIT_NOT_RUNNING));
        };
        match status.recording.as_str() {
            "done" => {
                println!("Done: {}.", status.recording_note);
                return Ok(ExitCode::SUCCESS);
            }
            "failed" => {
                println!("The recording was not made: {}.", status.recording_note);
                return Ok(ExitCode::FAILURE);
            }
            _ => {}
        }
        if let Some(problem) = &status.problem {
            println!("The recording was not made: {problem}.");
            return Ok(ExitCode::FAILURE);
        }
        if Instant::now() > deadline {
            anyhow::bail!("the recording did not finish in time. `vanishcam status` shows what VanishCam is doing.");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The dashboard's link, from the running background program.
fn dashboard_link() -> anyhow::Result<Result<String, String>> {
    Ok(match ipc::send(&Request::DashboardLink)? {
        Some(Response::Done(link)) => Ok(link),
        Some(Response::Error(problem)) => Err(problem),
        Some(other) => anyhow::bail!("unexpected answer from the background program: {other:?}"),
        None => Err(String::from(NOT_RUNNING)),
    })
}

fn dashboard_on() -> anyhow::Result<ExitCode> {
    let mut settings = Settings::load()?;
    settings.set("dashboard", "on")?;
    settings.save()?;
    if ipc::status()?.is_none() {
        println!("The dashboard will be on when VanishCam starts. `vanishcam dashboard open` then shows it.");
        return Ok(ExitCode::SUCCESS);
    }
    settings_changed()?;
    match dashboard_link()? {
        Ok(link) => {
            println!("The dashboard is on. Only this PC can open it, and only with this link:");
            println!("  {link}");
            println!("`vanishcam dashboard open` opens it in your browser. While its preview shows, the webcam is on.");
            Ok(ExitCode::SUCCESS)
        }
        Err(problem) => {
            eprintln!("vanishcam: {problem}");
            Ok(ExitCode::FAILURE)
        }
    }
}

fn dashboard_open() -> anyhow::Result<ExitCode> {
    match dashboard_link()? {
        Ok(link) => {
            println!("{link}");
            if let Err(error) = platform::open_in_browser(&link) {
                println!(
                    "The browser could not be opened ({error:#}). Open the link above yourself."
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(problem) if problem == NOT_RUNNING => {
            println!("{NOT_RUNNING}");
            Ok(ExitCode::from(EXIT_NOT_RUNNING))
        }
        Err(problem) => {
            eprintln!("vanishcam: {problem}");
            Ok(ExitCode::FAILURE)
        }
    }
}

fn press_keys(shortcut: &str) -> anyhow::Result<ExitCode> {
    let shortcut =
        shortcut::Shortcut::parse(shortcut).map_err(|problem| anyhow::anyhow!(problem))?;
    platform::press_shortcut(&shortcut)?;
    Ok(ExitCode::SUCCESS)
}

fn autostart(on: bool) -> anyhow::Result<ExitCode> {
    platform::autostart(on)?;
    if on {
        println!("VanishCam will start when you sign in to Windows.");
        println!(
            "It starts this copy: {}",
            std::env::current_exe()?.display()
        );
        println!("If you move this folder, run `vanishcam autostart on` again from the new place.");
    } else {
        println!("VanishCam will not start when you sign in.");
    }
    Ok(ExitCode::SUCCESS)
}

fn webcams() -> anyhow::Result<ExitCode> {
    let found = platform::webcams()?;
    if found.is_empty() {
        println!("No webcam was found.");
        return Ok(ExitCode::FAILURE);
    }
    let chosen = Settings::load()?.webcam;
    for (index, name) in found.iter().enumerate() {
        let in_use = if chosen.is_empty() {
            index == 0
        } else {
            name.eq_ignore_ascii_case(&chosen)
        };
        println!(
            "  {}. {name}{}",
            index + 1,
            if in_use { "   (in use)" } else { "" }
        );
    }
    println!("Choose one with `vanishcam webcam <number>`.");
    Ok(ExitCode::SUCCESS)
}

/// Tells the background program, if it is running, to read its settings again.
fn settings_changed() -> anyhow::Result<()> {
    if let Some(Response::Error(text)) = ipc::send(&Request::SettingsChanged)? {
        anyhow::bail!("saved, but the running VanishCam could not apply it: {text}");
    }
    Ok(())
}

fn choose_webcam(which: &str) -> anyhow::Result<ExitCode> {
    let which = which.trim();
    let found = platform::webcams()?;
    let name = if which.eq_ignore_ascii_case("auto") || which.is_empty() {
        String::new()
    } else if let Ok(number) = which.parse::<usize>() {
        match number.checked_sub(1).and_then(|index| found.get(index)) {
            Some(name) => name.clone(),
            None => {
                anyhow::bail!("there is no webcam number {number}. `vanishcam webcams` lists them.")
            }
        }
    } else {
        let wanted = which.to_lowercase();
        match found
            .iter()
            .find(|name| name.to_lowercase() == wanted)
            .or_else(|| {
                found
                    .iter()
                    .find(|name| name.to_lowercase().contains(&wanted))
            }) {
            Some(name) => name.clone(),
            None => {
                anyhow::bail!("no webcam is called \"{which}\". `vanishcam webcams` lists them.")
            }
        }
    };
    let mut settings = Settings::load()?;
    settings.set("webcam", &name)?;
    settings.save()?;
    settings_changed()?;
    if name.is_empty() {
        println!("VanishCam will use the first webcam it finds.");
    } else {
        println!("VanishCam will use the webcam \"{name}\".");
    }
    Ok(ExitCode::SUCCESS)
}

fn get(name: Option<&str>) -> anyhow::Result<ExitCode> {
    let current = Settings::load()?;
    match name {
        Some(name) => match current.get(name) {
            Some(value) => println!("{value}"),
            None => {
                anyhow::bail!("there is no setting called `{name}`. `vanishcam get` lists them.")
            }
        },
        None => {
            for entry in settings::ENTRIES {
                let value = current.get(entry.name).unwrap_or_default();
                println!(
                    "  {:<10} {:<12} {}",
                    entry.name,
                    if value.is_empty() { "\"\"" } else { &value },
                    entry.help
                );
            }
            println!("They are kept in {}", Settings::path().display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn set(name: &str, value: &str) -> anyhow::Result<ExitCode> {
    let mut current = Settings::load()?;
    current.set(name, value)?;
    current.save()?;
    settings_changed()?;
    match current.get(name).unwrap_or_default().as_str() {
        "" => println!("{name} is now not set."),
        value => println!("{name} is now {value}."),
    }
    Ok(ExitCode::SUCCESS)
}

fn selftest() -> anyhow::Result<ExitCode> {
    let Some(mut status) = ipc::status()? else {
        println!("{NOT_RUNNING}");
        return Ok(ExitCode::from(EXIT_NOT_RUNNING));
    };
    // A camera that was closed a moment ago still counts as in use for about
    // a second. Give it that long before believing it.
    let patience = Instant::now() + Duration::from_secs(3);
    while status.watched && Instant::now() < patience {
        std::thread::sleep(Duration::from_millis(200));
        match ipc::status()? {
            Some(fresh) => status = fresh,
            None => break,
        }
    }
    if status.watched {
        // The test puts a test card on the camera. Never do that to a call.
        println!(
            "NOT TESTED: an app is using the {} camera right now, such as a call in your browser.",
            vanishcam_camera_link::CAMERA_NAME
        );
        println!("Windows lets one app at a time read a camera, and the test would put a test card into that app's picture.");
        println!("If that app shows VanishCam's picture, the camera is working. To run this test, switch the camera off in that app first.");
        return Ok(ExitCode::from(4));
    }
    // The test recognises the test card, so ask for it while the test runs.
    let _ = ipc::send(&Request::TestCard { seconds: 120 })?;
    let result = platform::selftest();
    let _ = ipc::send(&Request::TestCard { seconds: 0 });
    result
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
