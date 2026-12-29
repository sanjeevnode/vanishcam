//! Stand-ins for systems other than Windows.

use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

const WINDOWS_ONLY: &str = "the VanishCam camera only exists on Windows 11";

/// There is no camera here; the background program still runs without one.
pub struct Camera;

impl Camera {
    pub fn start() -> anyhow::Result<Camera> {
        Ok(Camera)
    }
}

/// There is no shared memory here, so nothing is ever watching.
pub struct FrameLink;

impl FrameLink {
    pub fn new() -> FrameLink {
        FrameLink
    }
    pub fn is_open(&self) -> bool {
        false
    }
    /// The error is empty when the memory simply is not there yet.
    pub fn open(&mut self) -> Result<(), String> {
        Err(String::new())
    }
    pub fn is_watched(&self, _now: i64) -> bool {
        false
    }
    pub fn frames_shown(&self) -> u64 {
        0
    }
    pub fn wait_ms(&self) -> f32 {
        0.0
    }
    pub fn write(&self, _frame: &[u8], _now: i64) {}
}

pub fn ready_to_start(_hidden: bool) -> anyhow::Result<()> {
    Ok(())
}

/// What the settings ask of the desktop. There is none here.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeskWanted {
    pub tray: bool,
    pub shortcut: Option<crate::shortcut::Shortcut>,
}

/// The icon by the clock and the keyboard shortcut exist on Windows only.
pub struct Desk;

impl Desk {
    pub fn start(
        _core: std::sync::Arc<crate::background::Core>,
        _stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        _wanted: DeskWanted,
    ) -> Desk {
        Desk
    }
    pub fn apply(&self, _wanted: DeskWanted) {}
    pub fn join(self) {}
}

pub fn autostart(_on: bool) -> anyhow::Result<()> {
    anyhow::bail!("starting at sign-in is set up on Windows 11 only")
}

pub fn press_shortcut(_shortcut: &crate::shortcut::Shortcut) -> anyhow::Result<()> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn hide_console() {}

pub fn open_webcam(_name: &str) -> anyhow::Result<Box<dyn crate::source::FrameSource>> {
    anyhow::bail!("there are no webcams here: VanishCam reads webcams on Windows 11 only")
}

pub fn webcams() -> anyhow::Result<Vec<String>> {
    Ok(Vec::new())
}

/// Opens a link in the browser, unless `VANISHCAM_NO_BROWSER` is set, as it
/// is in tests.
pub fn open_in_browser(link: &str) -> anyhow::Result<()> {
    if std::env::var_os("VANISHCAM_NO_BROWSER").is_some() {
        return Ok(());
    }
    Command::new("xdg-open")
        .arg(link)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

pub fn end_to_end(_person: &Path) -> anyhow::Result<ExitCode> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn webcam_test() -> anyhow::Result<ExitCode> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn spawn_background() -> anyhow::Result<()> {
    Command::new(std::env::current_exe()?)
        .arg("__background")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

pub fn camera_install() -> anyhow::Result<ExitCode> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn camera_uninstall() -> anyhow::Result<ExitCode> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn camera_status() -> anyhow::Result<ExitCode> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn elevated(_action: &str, _report: &Path) -> anyhow::Result<ExitCode> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn selftest() -> anyhow::Result<ExitCode> {
    anyhow::bail!(WINDOWS_ONLY)
}

pub fn doctor() -> anyhow::Result<ExitCode> {
    println!("VanishCam needs Windows 11. On this system only the commands and the background program work.");
    Ok(ExitCode::from(1))
}
