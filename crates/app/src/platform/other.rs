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
    pub fn write(&self, _frame: &[u8], _now: i64) {}
}

pub fn ready_to_start() -> anyhow::Result<()> {
    Ok(())
}

pub fn open_webcam(_name: &str) -> anyhow::Result<Box<dyn crate::source::FrameSource>> {
    anyhow::bail!("there are no webcams here: VanishCam reads webcams on Windows 11 only")
}

pub fn webcams() -> anyhow::Result<Vec<String>> {
    Ok(Vec::new())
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
