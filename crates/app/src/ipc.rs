//! How commands talk to the background program.
//!
//! A local socket: a named pipe on Windows, open to the signed-in user and
//! not reachable over the network. Each command opens a connection, sends one
//! line of JSON, reads one line back and closes.

use std::io::{self, BufRead, BufReader, Write};

use interprocess::local_socket::{
    prelude::*, GenericNamespaced, Listener, ListenerOptions, Name, Stream,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Status,
    Stop,
    /// "disappear", "reappear" or "toggle".
    Trigger(String),
    /// Capture the background after this many seconds. `anyway` takes the
    /// photo even if something shaped like a person is in it.
    CaptureBackground {
        delay: f32,
        #[serde(default)]
        anyway: bool,
    },
    /// Throw the saved background away.
    ClearBackground,
    /// The settings file changed; read it again.
    SettingsChanged,
    /// Read pictures from this file instead of the webcam, or "webcam" to go
    /// back. For tests.
    UseSource(String),
    /// Show the test card for this many seconds; 0 ends it.
    TestCard {
        seconds: u32,
    },
    /// Write what the tracker sees to this file for this many seconds.
    Record {
        path: String,
        seconds: f32,
    },
    /// The dashboard's link, if the dashboard is on.
    DashboardLink,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Status(Box<Status>),
    Stopping,
    /// The request was carried out; the text says what happened.
    Done(String),
    Error(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub version: String,
    pub pid: u32,
    pub uptime_seconds: u64,
    /// True once Windows lists the camera.
    pub camera_listed: bool,
    /// Why the camera could not be created, if it could not.
    pub camera_error: Option<String>,
    /// Where the picture comes from: a webcam, a picture file or the test card.
    pub picture: String,
    /// True when the camera shows the test card instead of a webcam.
    pub test_card: bool,
    /// True while an app is pulling frames from the camera.
    pub watched: bool,
    pub frames_sent: u64,
    pub frames_shown: u64,
    /// "visible", "disappearing", "invisible" or "reappearing".
    pub visibility: String,
    /// How much of the picture the person covers, 0 to 1.
    pub person: f32,
    /// "none", "good", "drifting" or "needs recapture".
    pub background: String,
    /// The share of the room that has been seen without you in front of it,
    /// 0 to 1. The rest is filled with a guess.
    pub room_seen: f32,
    /// True when the room is learned as the camera runs.
    pub learn_room: bool,
    /// "idle", "counting down", "waiting for an empty room", "collecting",
    /// "done" or "failed".
    pub capture: String,
    /// Seconds left of a countdown.
    pub capture_seconds: f32,
    /// Why the last capture failed.
    pub capture_problem: Option<String>,
    /// Frames per second being sent, while an app is watching.
    pub fps: f32,
    /// Milliseconds spent on one frame.
    pub frame_ms: f32,
    /// The delay VanishCam adds between the webcam and the app, in
    /// milliseconds: from a frame arriving to it being ready, and from then
    /// until it is handed to the app.
    pub delay_work_ms: f32,
    pub delay_wait_ms: f32,
    /// What is stopping the picture, if anything: no webcam, missing files.
    pub problem: Option<String>,
    /// The active gesture's command name.
    pub gesture: String,
    pub gestures_on: bool,
    /// Why the gesture has not counted, or what is wanted next.
    pub gesture_note: String,
    /// How far along the gesture is, 0 to 1.
    pub gesture_progress: f32,
    /// Hands in the picture right now.
    pub hands: u32,
    /// Frames of tracking a second.
    pub tracking_rate: f32,
    /// Milliseconds the tracker takes over one frame.
    pub tracking_ms: f32,
    pub overlay: bool,
    /// How far behind the picture the overlay is drawn, in milliseconds.
    /// Near nothing when the tracker keeps up with the picture.
    pub overlay_behind_ms: f32,
    /// "idle", "running", "done" or "failed".
    pub recording: String,
    /// Seconds left while running; the file when done; the reason when failed.
    pub recording_note: String,
    /// The port the dashboard answers on, when it is on.
    pub dashboard_port: Option<u16>,
    /// Why the dashboard is not on although it was asked for.
    pub dashboard_problem: Option<String>,
    /// True while the icon by the clock is showing.
    pub tray: bool,
    /// The keyboard shortcut in force, if there is one.
    pub shortcut: Option<String>,
    /// Why the icon or the shortcut is not as asked.
    pub desk_problem: Option<String>,
}

/// One socket per user, so two people signed in at one PC don't collide.
fn socket_name() -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let user: String = user
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    match std::env::var("VANISHCAM_SOCKET") {
        // Tests run several background programs side by side.
        Ok(name) if !name.is_empty() => name,
        _ => format!("vanishcam-{user}.sock"),
    }
}

fn name() -> io::Result<Name<'static>> {
    socket_name().to_ns_name::<GenericNamespaced>()
}

/// Starts listening. Fails if a background program already is.
pub fn listen() -> io::Result<Listener> {
    ListenerOptions::new().name(name()?).create_sync()
}

/// Sends one request. `Ok(None)` means nothing is listening.
pub fn send(request: &Request) -> io::Result<Option<Response>> {
    let stream = match Stream::connect(name()?) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None)
        }
        Err(error) => return Err(error),
    };
    match exchange(stream, request) {
        Ok(answer) => Ok(answer),
        // The background program went away between connecting and answering,
        // which is what happens while it is stopping.
        Err(error) if is_hang_up(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The background program's status, if it is running.
pub fn status() -> io::Result<Option<Status>> {
    Ok(match send(&Request::Status)? {
        Some(Response::Status(status)) => Some(*status),
        _ => None,
    })
}

fn is_hang_up(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
    )
}

fn exchange(stream: Stream, request: &Request) -> io::Result<Option<Response>> {
    let mut stream = BufReader::new(stream);
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    stream.get_mut().write_all(line.as_bytes())?;
    stream.get_mut().flush()?;

    let mut answer = String::new();
    if stream.read_line(&mut answer)? == 0 {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&answer)?))
}

/// Reads one request from a connection and writes the handler's answer.
pub fn answer(stream: Stream, handler: impl FnOnce(Request) -> Response) -> io::Result<()> {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line)?;
    let response = match serde_json::from_str::<Request>(&line) {
        Ok(request) => handler(request),
        Err(error) => Response::Error(format!("could not understand the request: {error}")),
    };
    let mut text = serde_json::to_string(&response)?;
    text.push('\n');
    stream.get_mut().write_all(text.as_bytes())?;
    stream.get_mut().flush()
}

impl Status {
    /// Whether the overlay's drawing is on the frame it was measured from,
    /// in words.
    pub fn overlay_words(&self) -> String {
        if self.overlay_behind_ms < 10.0 {
            String::from("drawn on the same frame it was measured from")
        } else {
            format!(
                "drawn about {:.0} ms behind the picture: tracking takes {:.0} ms a frame on this PC, too long to wait for",
                self.overlay_behind_ms, self.tracking_ms
            )
        }
    }

    /// The delay VanishCam adds between the webcam and the app, in words.
    pub fn delay_words(&self) -> String {
        let work = self.delay_work_ms;
        if self.delay_wait_ms > 0.0 {
            format!(
                "VanishCam adds about {:.0} ms: {:.0} ms working on a frame, {:.0} ms until the app takes it",
                work + self.delay_wait_ms,
                work,
                self.delay_wait_ms
            )
        } else {
            format!("about {work:.0} ms working on a frame; the rest is measured once an app shows the camera")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delay_is_told_in_two_parts_once_an_app_is_watching() {
        let mut status = Status {
            delay_work_ms: 14.4,
            ..Status::default()
        };
        // Nothing has taken a frame yet, so only the work is known.
        let words = status.delay_words();
        assert!(
            words.starts_with("about 14 ms working on a frame"),
            "{words}"
        );
        assert!(words.contains("once an app shows the camera"), "{words}");

        status.delay_wait_ms = 1.3;
        let words = status.delay_words();
        assert!(words.starts_with("VanishCam adds about 16 ms"), "{words}");
        assert!(words.contains("14 ms working on a frame"), "{words}");
        assert!(words.contains("1 ms until the app takes it"), "{words}");
    }

    #[test]
    fn a_status_from_an_older_background_program_still_reads() {
        // No delay figures in it: they come out as zero, not as an error.
        let status: Status = serde_json::from_str(r#"{"version":"0.2.2","fps":30.0}"#).unwrap();
        assert_eq!(status.delay_work_ms, 0.0);
        assert_eq!(status.delay_wait_ms, 0.0);
    }
}
