//! Where VanishCam keeps its files.

use std::path::PathBuf;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The folder this executable is in.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The user's own VanishCam folder: `%LOCALAPPDATA%\VanishCam` on Windows.
pub fn user_dir() -> PathBuf {
    env_dir("LOCALAPPDATA")
        .or_else(|| env_dir("XDG_STATE_HOME"))
        .or_else(|| env_dir("HOME").map(|home| home.join(".local").join("state")))
        .unwrap_or_else(std::env::temp_dir)
        .join("VanishCam")
}

/// The background program's log.
pub fn app_log() -> PathBuf {
    user_dir().join("logs").join("vanishcam.log")
}

/// The machine-wide VanishCam folder: `%ProgramData%\VanishCam` on Windows.
/// The camera part runs as a Windows service and writes its log here.
pub fn machine_dir() -> PathBuf {
    env_dir("ProgramData")
        .unwrap_or_else(std::env::temp_dir)
        .join("VanishCam")
}

/// The camera part's log.
pub fn camera_log() -> PathBuf {
    machine_dir().join("logs").join("camera.log")
}

/// The camera part as shipped, next to this executable.
#[cfg(windows)]
pub fn bundled_camera_dll() -> PathBuf {
    exe_dir().join(vanishcam_camera_link::CAMERA_DLL)
}

/// Where `camera install` puts the camera part: `%ProgramFiles%\VanishCam`.
/// The camera service can read this folder; it cannot read a user's folder.
#[cfg(windows)]
pub fn installed_camera_dir() -> PathBuf {
    env_dir("ProgramFiles")
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join("VanishCam")
}

/// Where the vision library and models are: next to this executable in a
/// release, or wherever `VANISHCAM_VENDOR` points when developing.
pub fn vision_folder() -> PathBuf {
    env_dir("VANISHCAM_VENDOR").unwrap_or_else(exe_dir)
}

/// The saved background, kept so it survives a restart.
pub fn background_file() -> PathBuf {
    user_dir().join("background.bin")
}
