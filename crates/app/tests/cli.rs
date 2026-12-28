//! Drives the real `vanishcam` executable.
//!
//! On Windows this would create a real camera, which needs the camera part
//! installed with administrator rights, so these tests run on other systems
//! only. There the background program runs without a camera, and a picture
//! file stands in for the webcam: enough to prove the commands, the channel
//! between them, and the whole path from a command to the engine and back.
#![cfg(not(windows))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// One background program with its own socket and its own folder for
/// settings, logs and the saved background.
struct Sandbox {
    socket: String,
    folder: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let folder =
            std::env::temp_dir().join(format!("vanishcam-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        Sandbox {
            socket: format!("vanishcam-test-{}-{name}.sock", std::process::id()),
            folder,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_vanishcam"))
            .args(args)
            .env("VANISHCAM_SOCKET", &self.socket)
            .env("VANISHCAM_VENDOR", vendor())
            .env("XDG_STATE_HOME", &self.folder)
            .env_remove("LOCALAPPDATA")
            .env_remove("VANISHCAM_SOURCE")
            .output()
            .expect("vanishcam should run")
    }

    /// Runs a command that must succeed, and returns what it printed.
    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "`vanishcam {}` failed:\n{}",
            args.join(" "),
            text(&output)
        );
        text(&output)
    }

    /// Runs a command that must fail, and returns what it printed.
    fn fails(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "`vanishcam {}` should fail:\n{}",
            args.join(" "),
            text(&output)
        );
        text(&output)
    }
}

/// Stops the background program even if an assertion fails first.
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.run(&["stop"]);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn vendor() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor")
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The test photo of a person, and a picture of the same wall with nobody in
/// front of it, written into `folder`.
fn pictures(folder: &Path) -> (String, String) {
    let person = vendor().join("test/woman_hands.jpg");
    let photo = image::open(&person)
        .unwrap_or_else(|e| panic!("{}: {e}. Run `cargo xtask fetch` first.", person.display()))
        .to_rgb8();
    let wall = *photo.get_pixel(10, 10);
    let empty = folder.join("empty-room.png");
    image::RgbImage::from_pixel(photo.width(), photo.height(), wall)
        .save(&empty)
        .expect("the empty room should be written");
    (
        person.to_string_lossy().into_owned(),
        empty.to_string_lossy().into_owned(),
    )
}

#[test]
fn start_status_stop() {
    let sandbox = Sandbox::new("lifecycle");

    let before = sandbox.run(&["status"]);
    assert_eq!(before.status.code(), Some(3), "{}", text(&before));
    assert!(text(&before).contains("not running"));

    assert!(sandbox.ok(&["start"]).contains("VanishCam is running"));

    let shown = sandbox.ok(&["status"]);
    assert!(
        shown.contains("is running")
            && shown.contains("no app is using the camera")
            && shown.contains("You           visible"),
        "{shown}"
    );
    assert!(shown.contains("Background    none yet"), "{shown}");
    assert!(!shown.contains("Problem"), "{shown}");

    assert!(sandbox.ok(&["start"]).contains("already running"));
    assert!(sandbox.ok(&["stop"]).contains("has stopped"));

    let after = sandbox.run(&["status"]);
    assert_eq!(after.status.code(), Some(3), "{}", text(&after));
}

#[test]
fn stop_when_nothing_runs_is_fine() {
    let sandbox = Sandbox::new("idle");
    assert!(sandbox.ok(&["stop"]).contains("was not running"));
}

#[test]
fn commands_say_so_when_vanishcam_is_not_running() {
    let sandbox = Sandbox::new("absent");
    for command in [
        &["disappear"][..],
        &["reappear"],
        &["toggle"],
        &["selftest"],
        &["background", "status"],
        &["background", "capture"],
        &["background", "clear"],
    ] {
        let output = sandbox.run(command);
        assert_eq!(
            output.status.code(),
            Some(3),
            "`{}`: {}",
            command.join(" "),
            text(&output)
        );
        assert!(text(&output).contains("not running"));
    }
}

#[test]
fn help_lists_the_commands() {
    let sandbox = Sandbox::new("help");
    let help = sandbox.ok(&["--help"]);
    for command in [
        "start",
        "stop",
        "status",
        "disappear",
        "reappear",
        "toggle",
        "background",
        "gestures",
        "gesture",
        "overlay",
        "record",
        "webcams",
        "webcam",
        "get",
        "set",
        "camera",
        "selftest",
        "doctor",
        "logs",
    ] {
        assert!(
            help.lines()
                .any(|line| line.trim_start().starts_with(command)),
            "`{command}` is missing from:\n{help}"
        );
    }
    assert!(
        !help.contains("__"),
        "internal commands should stay out of the help:\n{help}"
    );
    let version = sandbox.ok(&["--version"]);
    assert!(version.starts_with("vanishcam "), "{version}");
}

#[test]
fn capture_vanish_and_come_back() {
    let sandbox = Sandbox::new("vanish");
    let (person, empty_room) = pictures(&sandbox.folder);
    sandbox.ok(&["start"]);

    // Vanishing needs a photo of the empty room first.
    assert!(sandbox
        .fails(&["disappear"])
        .contains("no saved background"));
    assert!(sandbox.ok(&["background", "status"]).contains("none yet"));

    sandbox.ok(&["__source", &empty_room]);
    let captured = sandbox.ok(&["background", "capture", "--delay", "0"]);
    assert!(
        captured.contains("Step out of the picture")
            && captured.contains("The background is saved"),
        "{captured}"
    );
    assert!(sandbox
        .ok(&["background", "status"])
        .contains("Background: good"));
    assert!(
        sandbox.folder.join("VanishCam/background.bin").exists(),
        "the background should be saved to disk"
    );

    sandbox.ok(&["__source", &person]);
    assert!(sandbox.ok(&["disappear"]).contains("now invisible"));
    assert!(sandbox.ok(&["status"]).contains("You           invisible"));
    assert!(sandbox.ok(&["disappear"]).contains("already invisible"));
    assert!(sandbox.ok(&["toggle"]).contains("now visible"));
    assert!(sandbox.ok(&["reappear"]).contains("already visible"));
    assert!(sandbox.ok(&["toggle"]).contains("now invisible"));

    // The saved background survives a restart, and the person comes back
    // visible: nobody should start a call unseen by accident.
    sandbox.ok(&["stop"]);
    sandbox.ok(&["start"]);
    let shown = sandbox.ok(&["status"]);
    assert!(
        shown.contains("You           visible") && shown.contains("Background    good"),
        "{shown}"
    );
    assert!(sandbox.ok(&["disappear"]).contains("now invisible"));

    // Throwing the background away brings the person back at once.
    sandbox.ok(&["background", "clear"]);
    let shown = sandbox.ok(&["status"]);
    assert!(
        shown.contains("You           visible") && shown.contains("Background    none yet"),
        "{shown}"
    );
    assert!(!sandbox.folder.join("VanishCam/background.bin").exists());
    assert!(sandbox
        .fails(&["disappear"])
        .contains("no saved background"));
}

#[test]
fn gestures_are_listed_chosen_and_switched() {
    let sandbox = Sandbox::new("gestures");
    let listed = sandbox.ok(&["gestures"]);
    for name in ["forehead", "wipe", "poof", "circle", "snap"] {
        assert!(listed.contains(name), "{name} missing from:\n{listed}");
    }
    assert!(
        listed.contains("* forehead"),
        "forehead is the default:\n{listed}"
    );
    assert!(listed.contains("Gestures are on"));

    // Chosen while VanishCam is not running, kept for when it is.
    assert!(sandbox
        .ok(&["gesture", "use", "circle"])
        .contains("gesture is now circle"));
    assert!(sandbox
        .fails(&["gesture", "use", "salute"])
        .contains("forehead, wipe, poof, circle or snap"));
    assert!(sandbox.ok(&["gestures"]).contains("* circle"));

    sandbox.ok(&["start"]);
    assert!(sandbox.ok(&["status"]).contains("Gesture       circle"));
    sandbox.ok(&["gesture", "off"]);
    assert!(sandbox.ok(&["status"]).contains("circle, switched off"));
    assert!(sandbox.ok(&["gestures"]).contains("Gestures are off"));
    sandbox.ok(&["gesture", "on"]);
    sandbox.ok(&["gesture", "use", "poof"]);
    let shown = sandbox.ok(&["status"]);
    assert!(
        shown.contains("Gesture       poof") && !shown.contains("switched off"),
        "{shown}"
    );

    sandbox.ok(&["overlay", "on"]);
    assert!(sandbox.ok(&["status"]).contains("Overlay       on"));
    sandbox.ok(&["overlay", "off"]);
    assert!(!sandbox.ok(&["status"]).contains("Overlay"));
}

#[test]
fn a_recording_holds_tracked_points_and_no_picture() {
    let sandbox = Sandbox::new("record");
    let (person, _) = pictures(&sandbox.folder);
    let file = sandbox.folder.join("my-gesture.jsonl");
    let file_name = file.to_string_lossy().into_owned();

    let absent = sandbox.run(&["record", &file_name]);
    assert_eq!(absent.status.code(), Some(3), "{}", text(&absent));

    sandbox.ok(&["start"]);
    // With no webcam there is nothing to record, and the command says so.
    let output = sandbox.fails(&["record", &file_name, "--seconds", "1"]);
    assert!(
        output.contains("The recording was not made") && output.contains("no webcams here"),
        "{output}"
    );

    sandbox.ok(&["__source", &person]);
    sandbox.ok(&["gesture", "use", "wipe"]);
    let output = sandbox.ok(&["record", &file_name, "--seconds", "2"]);
    assert!(
        output.contains("No picture is kept") && output.contains("Done:"),
        "{output}"
    );

    let recorded = std::fs::read(&file).expect("the recording");
    let (gesture, frames) =
        vanishcam_engine::gestures::track::read(recorded.as_slice()).expect("a readable recording");
    assert_eq!(gesture, vanishcam_engine::gestures::GestureKind::Wipe);
    assert!(frames.len() >= 5, "{} frames", frames.len());
    assert!(
        frames.iter().all(|frame| frame.hands.len() == 2),
        "the photo shows two hands"
    );
    assert!(
        frames.iter().any(|frame| frame.face.is_some()),
        "and a face"
    );
    assert!(
        recorded.is_ascii() && recorded.len() < 600_000,
        "numbers only: {} bytes",
        recorded.len()
    );
    assert!(sandbox
        .fails(&["record", &file_name, "--seconds", "999"])
        .contains("between 1 and 120"));
}

#[test]
fn a_capture_without_pictures_says_why() {
    let sandbox = Sandbox::new("nopicture");
    sandbox.ok(&["start"]);
    // No webcam exists on this system, so the capture cannot get a picture.
    let output = sandbox.fails(&["background", "capture", "--delay", "0"]);
    assert!(
        output.contains("The photo was not taken") && output.contains("no webcams here"),
        "{output}"
    );
    // And a picture file that is not there is named.
    sandbox.ok(&["__source", "/nowhere/room.png"]);
    let output = sandbox.fails(&["background", "capture", "--delay", "0"]);
    assert!(output.contains("/nowhere/room.png"), "{output}");
}

#[test]
fn settings_are_kept_and_checked() {
    let sandbox = Sandbox::new("settings");
    // Settings work whether or not VanishCam is running.
    assert!(sandbox.ok(&["get", "duration"]).trim() == "1.2");
    assert!(sandbox
        .ok(&["set", "duration", "2.5"])
        .contains("duration is now 2.5"));
    assert!(sandbox
        .ok(&["set", "direction", "LEFT"])
        .contains("direction is now left"));
    assert!(sandbox
        .fails(&["set", "duration", "99"])
        .contains("between 0.2 and 5"));
    assert!(sandbox
        .fails(&["set", "colour", "blue"])
        .contains("no setting called"));
    assert_eq!(sandbox.ok(&["get", "duration"]).trim(), "2.5");

    let all = sandbox.ok(&["get"]);
    for name in [
        "webcam",
        "duration",
        "particles",
        "direction",
        "grow",
        "soften",
        "gesture",
        "gestures_on",
        "hold",
        "overlay",
    ] {
        assert!(all.contains(name), "{name} missing from:\n{all}");
    }
    let file = std::fs::read_to_string(sandbox.folder.join("VanishCam/settings.toml"))
        .expect("the settings file");
    assert!(
        file.contains("duration = 2.5") && file.contains("direction = \"left\""),
        "{file}"
    );

    // A running VanishCam takes a change at once, and refuses a broken file.
    sandbox.ok(&["start"]);
    assert!(sandbox
        .ok(&["set", "particles", "12000"])
        .contains("particles is now 12000"));
    std::fs::write(
        sandbox.folder.join("VanishCam/settings.toml"),
        "duraton = 3",
    )
    .expect("write");
    assert!(sandbox.fails(&["get"]).contains("has a mistake in it"));

    // Choosing a webcam that is not there is refused.
    std::fs::remove_file(sandbox.folder.join("VanishCam/settings.toml")).expect("remove");
    assert!(sandbox
        .fails(&["webcam", "3"])
        .contains("no webcam number 3"));
    assert!(sandbox
        .fails(&["webcam", "nonesuch"])
        .contains("no webcam is called"));
    assert!(sandbox.ok(&["webcam", "auto"]).contains("first webcam"));
}
