//! The background program has no window and no console, so it writes what it
//! does to a file. `vanishcam logs` shows the end of it.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::Mutex;

const MAX_BYTES: u64 = 1024 * 1024;

pub fn write(message: std::fmt::Arguments<'_>) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock();
    let path = crate::paths::app_log();
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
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
    let _ = writeln!(file, "{clock}Z pid={} | {message}", std::process::id());
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::logfile::write(format_args!($($arg)*)) };
}
pub(crate) use log;
