//! A small file log for the camera part.
//!
//! This code runs inside a Windows service with no console, and several
//! processes load it. Without a log there is no way to see why a camera does
//! not appear. Lines go to `%ProgramData%\VanishCam\logs\camera.log`, which
//! `vanishcam camera install` creates and makes writable for the service.
//! Logging never fails loudly: if the file can't be written, the line is lost.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const MAX_BYTES: u64 = 1024 * 1024;

fn path() -> Option<PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let base = std::env::var_os("ProgramData")?;
        Some(
            PathBuf::from(base)
                .join("VanishCam")
                .join("logs")
                .join("camera.log"),
        )
    })
    .clone()
}

fn process_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| String::from("?"))
    })
}

pub fn write(message: std::fmt::Arguments<'_>) {
    static LOCK: Mutex<()> = Mutex::new(());
    let Some(path) = path() else { return };
    let _guard = LOCK.lock();
    if fs::metadata(&path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false)
    {
        let _ = fs::rename(&path, path.with_extension("old.log"));
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let clock = vanishcam_camera_link::clock::time_of_day(vanishcam_camera_link::clock::now());
    let _ = writeln!(
        file,
        "{clock}Z pid={} {} | {message}",
        std::process::id(),
        process_name()
    );
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(format_args!($($arg)*)) };
}
pub(crate) use log;
