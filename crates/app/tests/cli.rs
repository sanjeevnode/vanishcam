//! Drives the real `vanishcam` executable: start, status, stop.
//!
//! On Windows this would create a real camera, which needs the camera part
//! installed with administrator rights, so these tests run on other systems
//! only. There the background program runs without a camera, which is enough
//! to prove the commands and the channel between them.
#![cfg(not(windows))]

use std::process::{Command, Output};

fn vanishcam(socket: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vanishcam"))
        .args(args)
        .env("VANISHCAM_SOCKET", socket)
        .output()
        .expect("vanishcam should run")
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Stops the background program even if an assertion fails first.
struct StopOnDrop<'a>(&'a str);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        let _ = vanishcam(self.0, &["stop"]);
    }
}

#[test]
fn start_status_stop() {
    let socket = format!("vanishcam-test-{}-lifecycle.sock", std::process::id());
    let _cleanup = StopOnDrop(&socket);

    let before = vanishcam(&socket, &["status"]);
    assert_eq!(before.status.code(), Some(3), "{}", text(&before));
    assert!(text(&before).contains("not running"));

    let start = vanishcam(&socket, &["start"]);
    assert!(start.status.success(), "{}", text(&start));
    assert!(text(&start).contains("VanishCam is running"));

    let status = vanishcam(&socket, &["status"]);
    assert!(status.status.success(), "{}", text(&status));
    let shown = text(&status);
    assert!(
        shown.contains("is running")
            && shown.contains("test card")
            && shown.contains("no app is using the camera"),
        "{shown}"
    );

    let again = vanishcam(&socket, &["start"]);
    assert!(
        again.status.success() && text(&again).contains("already running"),
        "{}",
        text(&again)
    );

    let stop = vanishcam(&socket, &["stop"]);
    assert!(stop.status.success(), "{}", text(&stop));
    assert!(text(&stop).contains("has stopped"));

    let after = vanishcam(&socket, &["status"]);
    assert_eq!(after.status.code(), Some(3), "{}", text(&after));
}

#[test]
fn stop_when_nothing_runs_is_fine() {
    let socket = format!("vanishcam-test-{}-idle.sock", std::process::id());
    let stop = vanishcam(&socket, &["stop"]);
    assert!(stop.status.success(), "{}", text(&stop));
    assert!(text(&stop).contains("was not running"));
}

#[test]
fn commands_that_need_it_say_when_it_is_not_running() {
    let socket = format!("vanishcam-test-{}-selftest.sock", std::process::id());
    let selftest = vanishcam(&socket, &["selftest"]);
    assert_eq!(selftest.status.code(), Some(3), "{}", text(&selftest));
    assert!(text(&selftest).contains("vanishcam start"));
}

#[test]
fn help_lists_the_commands() {
    let help = vanishcam("unused", &["--help"]);
    let shown = text(&help);
    for command in [
        "start", "stop", "status", "camera", "selftest", "doctor", "logs",
    ] {
        assert!(
            shown.contains(command),
            "help should mention `{command}`:\n{shown}"
        );
    }
    assert!(
        !shown.contains("__background"),
        "internal commands stay hidden:\n{shown}"
    );
}
