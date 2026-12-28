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
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Status(Status),
    Stopping,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub pid: u32,
    pub uptime_seconds: u64,
    /// True once Windows lists the camera.
    pub camera_listed: bool,
    /// Why the camera could not be created, if it could not.
    pub camera_error: Option<String>,
    /// What the camera is showing.
    pub picture: String,
    /// True while an app is pulling frames from the camera.
    pub watched: bool,
    pub frames_sent: u64,
    pub frames_shown: u64,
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
