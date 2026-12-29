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
            .env("VANISHCAM_NO_BROWSER", "1")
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
    assert!(
        shown.contains("Room          nothing of the room is known yet"),
        "{shown}"
    );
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
        "dashboard",
        "tray",
        "autostart",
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

/// Keeps the picture running, a few seconds at a time, until what
/// `background status` says satisfies `wanted`. A recording stands in for an
/// app using the camera. How long learning takes depends on how fast this
/// machine gets through frames, so this waits for the result and not for a
/// length of time.
fn run_picture_until(sandbox: &Sandbox, wanted: impl Fn(&str) -> bool) -> String {
    let track = sandbox
        .folder
        .join("track.jsonl")
        .to_string_lossy()
        .into_owned();
    let mut status = String::new();
    for _ in 0..30 {
        sandbox.ok(&["record", &track, "--seconds", "2"]);
        status = sandbox.ok(&["background", "status"]);
        if wanted(&status) {
            return status;
        }
    }
    panic!("the picture ran for a minute and the room is still: {status}");
}

#[test]
fn vanishing_needs_no_photo_of_the_room() {
    let sandbox = Sandbox::new("nophoto");
    let (person, empty_room) = pictures(&sandbox.folder);
    let start = sandbox.ok(&["start"]);
    assert!(start.contains("No photo is needed"), "{start}");

    // Before the picture has run, nothing of the room is known.
    assert!(sandbox
        .ok(&["background", "status"])
        .contains("nothing of the room is known yet"));
    assert!(sandbox
        .fails(&["disappear"])
        .contains("has not seen enough of your room yet"));

    // The person sits in front of the camera for a few seconds.
    sandbox.ok(&["__source", &person]);
    let status = run_picture_until(&sandbox, |status| status.contains("% of the room is known"));
    assert!(
        status.contains("guessed") && status.contains("kept in memory only"),
        "{status}"
    );
    assert!(
        !sandbox.folder.join("VanishCam/background.bin").exists(),
        "nothing was photographed, so nothing is written"
    );

    // And vanishes, with nothing photographed.
    assert!(sandbox.ok(&["disappear"]).contains("now invisible"));
    assert!(sandbox.ok(&["reappear"]).contains("now visible"));

    // They step out for a moment: the whole room is then known.
    sandbox.ok(&["__source", &empty_room]);
    run_picture_until(&sandbox, |status| {
        status.contains("Room: good, all of the room is known")
    });

    // Forgetting the room starts the learning over.
    assert!(sandbox
        .ok(&["background", "clear"])
        .contains("learns it again"));
    assert!(sandbox
        .fails(&["disappear"])
        .contains("has not seen enough of your room yet"));

    // With learning switched off, only a photo will do, and the message says so.
    sandbox.ok(&["set", "learn_room", "off"]);
    let track = sandbox
        .folder
        .join("track.jsonl")
        .to_string_lossy()
        .into_owned();
    sandbox.ok(&["record", &track, "--seconds", "3"]);
    assert!(sandbox.ok(&["background", "status"]).contains("none yet"));
    let refused = sandbox.fails(&["disappear"]);
    assert!(
        refused.contains("there is no photo of the room") && refused.contains("learn_room on"),
        "{refused}"
    );
    sandbox.ok(&["set", "learn_room", "on"]);
    run_picture_until(&sandbox, |status| {
        status.contains("all of the room is known")
    });
    assert!(sandbox.ok(&["disappear"]).contains("now invisible"));
}

#[test]
fn a_photo_of_the_room_can_still_be_taken() {
    let sandbox = Sandbox::new("vanish");
    let (person, empty_room) = pictures(&sandbox.folder);
    sandbox.ok(&["start"]);

    sandbox.ok(&["__source", &empty_room]);
    let captured = sandbox.ok(&["background", "capture", "--delay", "0"]);
    assert!(
        captured.contains("Step out of the picture")
            && captured.contains("The background is saved"),
        "{captured}"
    );
    let status = sandbox.ok(&["background", "status"]);
    assert!(
        status.contains("Room: good, all of the room is known")
            && status.contains("The photo you took is kept in"),
        "{status}"
    );
    assert!(
        sandbox.folder.join("VanishCam/background.bin").exists(),
        "the photo should be saved to disk"
    );

    sandbox.ok(&["__source", &person]);
    assert!(sandbox.ok(&["disappear"]).contains("now invisible"));
    assert!(sandbox.ok(&["status"]).contains("You           invisible"));
    assert!(sandbox.ok(&["disappear"]).contains("already invisible"));
    assert!(sandbox.ok(&["toggle"]).contains("now visible"));
    assert!(sandbox.ok(&["reappear"]).contains("already visible"));
    assert!(sandbox.ok(&["toggle"]).contains("now invisible"));

    // The photo survives a restart, and the person comes back visible:
    // nobody should start a call unseen by accident.
    sandbox.ok(&["stop"]);
    sandbox.ok(&["start"]);
    let shown = sandbox.ok(&["status"]);
    assert!(
        shown.contains("You           visible") && shown.contains("Room          good"),
        "{shown}"
    );
    assert!(sandbox.ok(&["disappear"]).contains("now invisible"));

    // Forgetting the room brings the person back at once.
    sandbox.ok(&["background", "clear"]);
    let shown = sandbox.ok(&["status"]);
    assert!(
        shown.contains("You           visible")
            && shown.contains("Room          nothing of the room is known yet"),
        "{shown}"
    );
    assert!(!sandbox.folder.join("VanishCam/background.bin").exists());
    assert!(sandbox
        .fails(&["disappear"])
        .contains("has not seen enough of your room yet"));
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

    // With the overlay on, each frame waits for the tracker to look at it,
    // so what is drawn is of that very frame and does not trail behind the
    // hand. A slow machine may need a moment to settle.
    sandbox.ok(&["overlay", "on"]);
    let mut status = String::new();
    for _ in 0..10 {
        sandbox.ok(&["record", &file_name, "--seconds", "2"]);
        status = sandbox.ok(&["status"]);
        if status.contains("drawn on the same frame it was measured from") {
            break;
        }
    }
    assert!(
        status.contains("Overlay       on, drawn on the same frame it was measured from"),
        "{status}"
    );
    assert!(sandbox
        .fails(&["record", &file_name, "--seconds", "999"])
        .contains("between 1 and 120"));
}

/// Sends one request to the dashboard and returns the status code and the
/// first part of what came back.
fn http(port: u16, request: &str) -> (u16, Vec<u8>) {
    use std::io::{Read, Write};
    let mut stream =
        std::net::TcpStream::connect(("127.0.0.1", port)).expect("the dashboard should answer");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = Vec::new();
    let mut chunk = [0u8; 8192];
    // The preview never ends, so stop after a fair amount.
    while answer.len() < 200_000 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => answer.extend_from_slice(&chunk[..read]),
        }
    }
    let code = std::str::from_utf8(&answer[..answer.len().min(12)])
        .ok()
        .and_then(|head| head.get(9..12)?.parse().ok())
        .unwrap_or(0);
    (code, answer)
}

fn get(port: u16, path: &str) -> (u16, Vec<u8>) {
    http(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
    )
}

/// A port nothing is using right now.
fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn the_dashboard_serves_its_page_and_guards_the_rest() {
    let sandbox = Sandbox::new("dashboard");
    let (person, _) = pictures(&sandbox.folder);
    let port = free_port();
    sandbox.ok(&["set", "dashboard_port", &port.to_string()]);

    // Off by default, and it says so.
    sandbox.ok(&["start"]);
    assert!(sandbox
        .fails(&["dashboard", "open"])
        .contains("the dashboard is off"));
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
        "nothing should be listening yet"
    );

    let on = sandbox.ok(&["dashboard", "on"]);
    let link = on
        .lines()
        .find_map(|line| line.trim().strip_prefix("http://"))
        .expect("a link")
        .to_string();
    let token = link
        .split("?t=")
        .nth(1)
        .expect("a token in the link")
        .to_string();
    assert_eq!(link, format!("127.0.0.1:{port}/?t={token}"));
    assert_eq!(token.len(), 32);
    assert!(sandbox.ok(&["dashboard", "open"]).contains(&token));

    // The page itself needs no token and carries none.
    let (code, page) = get(port, "/");
    let page = String::from_utf8_lossy(&page).into_owned();
    assert_eq!(code, 200);
    assert!(page.contains("<title>VanishCam</title>") && page.contains("Content-Security-Policy"));
    assert!(!page.contains(&token));

    // Everything else does.
    assert_eq!(get(port, "/api/status").0, 403);
    assert_eq!(
        get(port, "/api/status?t=00000000000000000000000000000000").0,
        403
    );
    assert_eq!(get(port, "/preview.mjpg").0, 403);
    let (code, status) = get(port, &format!("/api/status?t={token}"));
    assert_eq!(code, 200);
    let body = String::from_utf8_lossy(&status).into_owned();
    let json: serde_json::Value =
        serde_json::from_str(body.split("\r\n\r\n").nth(1).expect("a body")).expect("JSON");
    assert_eq!(json["status"]["visibility"], "visible");
    assert_eq!(json["status"]["gesture"], "forehead");
    assert_eq!(json["status"]["dashboard_port"], port);
    assert_eq!(json["gestures"].as_array().map(Vec::len), Some(5));
    assert!(json["settings"]
        .as_array()
        .is_some_and(|settings| settings.len() >= 10));

    // A request that names another host is refused, token or not.
    let (code, _) = http(
        port,
        &format!("GET /api/status?t={token} HTTP/1.1\r\nHost: evil.example\r\n\r\n"),
    );
    assert_eq!(code, 403);

    // The one control: the gesture. Only with the token in a header, and only from the page itself.
    let post = |extra: &str, body: &str| {
        http(port, &format!("POST /api/gesture HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}\r\n{body}", body.len())).0
    };
    let wipe = r#"{"gesture":"wipe"}"#;
    assert_eq!(post("", wipe), 403);
    assert_eq!(
        post(
            &format!("X-VanishCam-Token: {token}\r\nOrigin: https://evil.example\r\n"),
            wipe
        ),
        403
    );
    assert!(
        sandbox.ok(&["gestures"]).contains("* forehead"),
        "nothing should have changed yet"
    );
    assert_eq!(
        post(
            &format!("X-VanishCam-Token: {token}\r\nOrigin: http://127.0.0.1:{port}\r\n"),
            wipe
        ),
        200
    );
    assert!(sandbox.ok(&["gestures"]).contains("* wipe"));
    assert!(sandbox.ok(&["status"]).contains("Gesture       wipe"));
    assert_eq!(
        post(
            &format!("X-VanishCam-Token: {token}\r\n"),
            r#"{"gesture":"salute"}"#
        ),
        400
    );

    // The preview is a stream of JPEG pictures, and asking for it switches the picture on.
    sandbox.ok(&["__source", &person]);
    let (code, stream) = get(port, &format!("/preview.mjpg?t={token}"));
    assert_eq!(code, 200);
    let pictures = stream
        .windows(3)
        .filter(|window| window == b"\xff\xd8\xff")
        .count();
    assert!(
        pictures >= 2,
        "{pictures} pictures in {} bytes",
        stream.len()
    );
    assert!(String::from_utf8_lossy(&stream[..300]).contains("multipart/x-mixed-replace"));

    // Off means nothing is listening, and a new start gives a new token.
    sandbox.ok(&["dashboard", "off"]);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    assert!(sandbox
        .fails(&["dashboard", "open"])
        .contains("the dashboard is off"));
    let again = sandbox.ok(&["dashboard", "on"]);
    assert!(
        again.contains(&format!("127.0.0.1:{port}")) && !again.contains(&token),
        "{again}"
    );
    assert_eq!(
        get(port, &format!("/api/status?t={token}")).0,
        403,
        "the old link must stop working"
    );

    // It stays on over a restart, because it was asked for.
    sandbox.ok(&["stop"]);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    sandbox.ok(&["start"]);
    assert_eq!(get(port, "/").0, 200);
}

#[test]
fn a_taken_port_is_reported_not_worked_around() {
    let sandbox = Sandbox::new("port");
    let taken = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = taken.local_addr().unwrap().port();
    sandbox.ok(&["set", "dashboard_port", &port.to_string()]);
    sandbox.ok(&["start"]);
    let output = sandbox.fails(&["dashboard", "on"]);
    assert!(
        output.contains(&format!("port {port} is in use")) && output.contains("dashboard_port"),
        "{output}"
    );
    // Freed, it works at the next change of settings.
    drop(taken);
    let other = free_port();
    assert!(sandbox
        .ok(&["set", "dashboard_port", &other.to_string()])
        .contains("dashboard_port is now"));
    assert!(sandbox
        .ok(&["dashboard", "open"])
        .contains(&format!("127.0.0.1:{other}")));
}

#[test]
fn the_desktop_extras_are_off_until_asked_for() {
    let sandbox = Sandbox::new("extras");
    let all = sandbox.ok(&["get"]);
    for off in ["dashboard", "tray"] {
        assert!(
            all.lines()
                .any(|line| line.trim_start().starts_with(off) && line.contains(" off ")),
            "{off} should be off:\n{all}"
        );
    }
    assert_eq!(sandbox.ok(&["get", "shortcut"]).trim(), "");

    assert!(sandbox.ok(&["tray", "on"]).contains("tray is now on"));
    assert!(sandbox
        .ok(&["set", "shortcut", "Alt+Ctrl+V"])
        .contains("shortcut is now ctrl+alt+v"));
    assert!(sandbox
        .fails(&["set", "shortcut", "v"])
        .contains("Ctrl, Alt or the Windows key"));
    assert!(sandbox
        .ok(&["set", "shortcut", "off"])
        .contains("shortcut is now not set."));
    assert!(sandbox.ok(&["tray", "off"]).contains("tray is now off"));

    // Starting at sign-in is a Windows matter, and the command says so here.
    assert!(sandbox
        .fails(&["autostart", "on"])
        .contains("Windows 11 only"));

    // A hidden start, as Windows does at sign-in, says nothing and starts it.
    let quiet = sandbox.run(&["start", "--hidden"]);
    assert!(
        quiet.status.success() && text(&quiet).is_empty(),
        "{}",
        text(&quiet)
    );
    let mut running = false;
    for _ in 0..50 {
        if sandbox.run(&["status"]).status.success() {
            running = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(running, "a hidden start should start VanishCam");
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
        "learn_room",
        "overlay",
        "dashboard",
        "dashboard_port",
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
