//! One clock for both sides, in units of 100 nanoseconds.
//!
//! The background program stamps each frame and the camera part decides from
//! that stamp whether the frame is still fresh, so both must read the same
//! clock. This is wall-clock time; only differences are ever used.

/// The current time in 100 ns units.
#[cfg(windows)]
pub fn now() -> i64 {
    use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    let time = unsafe { GetSystemTimePreciseAsFileTime() };
    ((time.dwHighDateTime as i64) << 32) | time.dwLowDateTime as i64
}

/// The current time in 100 ns units.
#[cfg(not(windows))]
pub fn now() -> i64 {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (since_epoch.as_nanos() / 100) as i64
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_clock_moves_forward_in_the_right_unit() {
        let a = super::now();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let elapsed = super::now() - a;
        // 20 ms is 200,000 units; allow generous slack for a busy machine.
        assert!((150_000..5_000_000).contains(&elapsed), "elapsed {elapsed}");
    }
}
