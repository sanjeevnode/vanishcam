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

/// A time from [`now`] as a time of day, for log lines: `14:03:27.518`.
/// It is in UTC, the same on both sides, so the two logs line up.
pub fn time_of_day(time: i64) -> String {
    let milliseconds = time.div_euclid(10_000);
    let seconds = milliseconds.div_euclid(1000);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        seconds.div_euclid(3600).rem_euclid(24),
        seconds.div_euclid(60).rem_euclid(60),
        seconds.rem_euclid(60),
        milliseconds.rem_euclid(1000)
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_of_day_read_like_a_clock() {
        // Both clocks count from a midnight, so only the time within the day matters.
        let at = |h: i64, m: i64, s: i64, ms: i64| (((h * 60 + m) * 60 + s) * 1000 + ms) * 10_000;
        assert_eq!(super::time_of_day(at(0, 0, 0, 0)), "00:00:00.000");
        assert_eq!(super::time_of_day(at(14, 3, 27, 518)), "14:03:27.518");
        assert_eq!(
            super::time_of_day(at(24 * 365 + 23, 59, 59, 999)),
            "23:59:59.999"
        );
    }

    #[test]
    fn the_clock_moves_forward_in_the_right_unit() {
        let a = super::now();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let elapsed = super::now() - a;
        // 20 ms is 200,000 units; allow generous slack for a busy machine.
        assert!((150_000..5_000_000).contains(&elapsed), "elapsed {elapsed}");
    }
}
