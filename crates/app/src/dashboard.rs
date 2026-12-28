//! The dashboard: an optional page in the browser that shows what VanishCam
//! is doing, with one control, the gesture.
//!
//! It is off unless switched on. When on, a small web server inside the
//! background program answers on this PC's own address only. The page itself
//! holds nothing private and is given to anyone on this PC who asks; the
//! status, the preview and the gesture control need the token from the link
//! that `vanishcam dashboard open` gives.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vanishcam_engine::gestures::GestureKind;

use crate::background::Core;
use crate::logfile::log;
use crate::pipeline::{Command, PREVIEW_H, PREVIEW_W};
use crate::settings::{self, Settings};

const PAGE: &str = include_str!("dashboard.html");
/// The header a request carries the token in.
const TOKEN_HEADER: &str = "x-vanishcam-token";
/// No more than this many requests are answered at once.
const MOST_CONNECTIONS: usize = 16;
/// The preview is sent at up to this many pictures a second.
const PREVIEW_RATE: u32 = 15;

/// One request, as far as the dashboard cares.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    /// Names are in small letters.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn query(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What to do about a request.
#[derive(Debug, PartialEq)]
pub enum Reply {
    Page,
    Status,
    Preview,
    SetGesture(String),
    Refuse(u16, &'static str),
}

/// Compares two strings in the same time whether they differ early or late,
/// so the time taken says nothing about the token.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |sum, (x, y)| sum | (x ^ y))
            == 0
}

/// Decides what a request gets. Everything that guards the dashboard is here.
pub fn route(request: &HttpRequest, token: &str, port: u16) -> Reply {
    // A page on another site can be pointed at this PC by a trick with
    // names. Such a request names that site as its host, so it stops here.
    let ours = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !request
        .header("host")
        .is_some_and(|host| ours.iter().any(|name| name == host))
    {
        return Reply::Refuse(403, "this address is not the dashboard's");
    }
    if request.method != "GET" && request.method != "POST" {
        return Reply::Refuse(405, "only GET and POST are answered");
    }
    // The page holds nothing private: what it shows, it has to ask for.
    if request.method == "GET" && request.path == "/" {
        return Reply::Page;
    }
    let known = ["/api/status", "/preview.mjpg", "/api/gesture"].contains(&request.path.as_str());
    if !known {
        return Reply::Refuse(404, "there is nothing here");
    }

    let in_header = request
        .header(TOKEN_HEADER)
        .is_some_and(|given| same(given, token));
    let in_link = request.query("t").is_some_and(|given| same(given, token));
    let refused = Reply::Refuse(403, "the token is missing or wrong");
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/api/status") => {
            if in_header || in_link {
                Reply::Status
            } else {
                refused
            }
        }
        // A picture element cannot send a header, so the preview takes the
        // token in its address.
        ("GET", "/preview.mjpg") => {
            if in_header || in_link {
                Reply::Preview
            } else {
                refused
            }
        }
        ("POST", "/api/gesture") => {
            // Changing something takes the header. A page on another site
            // cannot send that header without asking first, and nothing
            // here ever says yes.
            if !in_header {
                return refused;
            }
            let origins = [
                format!("http://127.0.0.1:{port}"),
                format!("http://localhost:{port}"),
            ];
            if request
                .header("origin")
                .is_some_and(|origin| !origins.iter().any(|ours| ours == origin))
            {
                return Reply::Refuse(403, "the request came from another page");
            }
            let wanted = serde_json::from_slice::<serde_json::Value>(&request.body)
                .ok()
                .and_then(|body| body.get("gesture")?.as_str().map(str::to_string));
            match wanted {
                Some(name) if GestureKind::parse(&name).is_some() => Reply::SetGesture(name),
                Some(_) => Reply::Refuse(400, "there is no such gesture"),
                None => Reply::Refuse(400, "the request does not name a gesture"),
            }
        }
        _ => Reply::Refuse(405, "that cannot be done here"),
    }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                match u8::from_str_radix(&text[index + 1..index + 3], 16) {
                    Ok(byte) => {
                        out.push(byte);
                        index += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads the head of a request from its text.
pub fn parse_head(head: &str) -> Option<HttpRequest> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target, version) = (first.next()?, first.next()?, first.next()?);
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return None;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .map(|(key, value)| (decode(key), decode(value)))
        .collect();
    let headers = lines
        .filter(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    Some(HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        query,
        headers,
        body: Vec::new(),
    })
}

/// Reads one request from a connection. Anything too long, too slow or not
/// HTTP gives `None`.
fn read_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    const MOST_HEAD: usize = 16 * 1024;
    const MOST_BODY: usize = 4 * 1024;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut data = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let end = loop {
        if let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        if data.len() > MOST_HEAD {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(read) => data.extend_from_slice(&chunk[..read]),
        }
    };
    let mut request = parse_head(std::str::from_utf8(&data[..end]).ok()?)?;
    let length: usize = request
        .header("content-length")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if length > MOST_BODY {
        return None;
    }
    let mut body = data[end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(read) => body.extend_from_slice(&chunk[..read]),
        }
    }
    body.truncate(length);
    request.body = body;
    Some(request)
}

/// The lines every answer carries: nothing may be kept, guessed at, framed
/// or read by another site.
const GUARDS: &str = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nX-Frame-Options: DENY\r\nConnection: close\r\n";
/// What the page may do: show its own pictures, talk to its own server, and
/// nothing else.
const PAGE_POLICY: &str = "Content-Security-Policy: default-src 'none'; img-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n";

fn send(
    stream: &mut TcpStream,
    code: u16,
    kind: &str,
    extra: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!("HTTP/1.1 {code} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{GUARDS}{extra}\r\n", body.len());
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// Everything the page shows, as JSON.
fn status_json(core: &Core) -> String {
    let settings = Settings::load().unwrap_or_default();
    let gestures: Vec<serde_json::Value> = GestureKind::ALL.iter().map(|kind| serde_json::json!({ "name": kind.name(), "title": kind.title(), "how": kind.how() })).collect();
    // In the order `vanishcam get` lists them.
    let shown: Vec<(&str, String)> = settings::ENTRIES
        .iter()
        .map(|entry| (entry.name, settings.get(entry.name).unwrap_or_default()))
        .collect();
    serde_json::json!({ "status": core.status(), "gestures": gestures, "settings": shown })
        .to_string()
        .to_string()
}

/// Sends the preview: one JPEG picture after another, for as long as the
/// browser keeps the connection.
fn send_preview(stream: &mut TcpStream, core: &Core, stop: &AtomicBool) -> std::io::Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=picture\r\n{GUARDS}\r\n");
    stream.write_all(head.as_bytes())?;
    let preview = core.pipeline.preview();
    let mut seen = 0u64;
    let mut jpeg = Vec::with_capacity(64 * 1024);
    let gap = Duration::from_secs(1) / PREVIEW_RATE;
    while !stop.load(Ordering::SeqCst) {
        let began = Instant::now();
        // Asking is what keeps the webcam on while the page is open.
        preview.want();
        let Some((number, rgb)) = preview.newer_than(seen, Duration::from_millis(500)) else {
            // Nothing new: send a line of nothing, to find out whether the
            // browser is still there.
            stream.write_all(b"\r\n")?;
            continue;
        };
        seen = number;
        jpeg.clear();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 78);
        if image::ImageEncoder::write_image(
            encoder,
            &rgb,
            PREVIEW_W as u32,
            PREVIEW_H as u32,
            image::ExtendedColorType::Rgb8,
        )
        .is_err()
        {
            continue;
        }
        write!(
            stream,
            "--picture\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
            jpeg.len()
        )?;
        stream.write_all(&jpeg)?;
        stream.write_all(b"\r\n")?;
        stream.flush()?;
        std::thread::sleep(gap.saturating_sub(began.elapsed()));
    }
    Ok(())
}

fn answer(mut stream: TcpStream, core: &Core, token: &str, port: u16, stop: &AtomicBool) {
    let Some(request) = read_request(&mut stream) else {
        let _ = send(
            &mut stream,
            400,
            "text/plain; charset=utf-8",
            "",
            b"that was not a request the dashboard understands",
        );
        return;
    };
    let _ = match route(&request, token, port) {
        Reply::Page => send(
            &mut stream,
            200,
            "text/html; charset=utf-8",
            PAGE_POLICY,
            PAGE.as_bytes(),
        ),
        Reply::Status => send(
            &mut stream,
            200,
            "application/json",
            "",
            status_json(core).as_bytes(),
        ),
        Reply::Preview => send_preview(&mut stream, core, stop),
        Reply::SetGesture(name) => {
            let changed = Settings::load().and_then(|mut settings| {
                settings.set("gesture", &name)?;
                settings.save()
            });
            match changed
                .map_err(|error| format!("{error:#}"))
                .and_then(|()| core.pipeline.ask(Command::SettingsChanged))
            {
                Ok(_) => {
                    log!("gesture changed to {name} from the dashboard");
                    send(&mut stream, 200, "text/plain; charset=utf-8", "", b"ok")
                }
                Err(problem) => send(
                    &mut stream,
                    400,
                    "text/plain; charset=utf-8",
                    "",
                    problem.as_bytes(),
                ),
            }
        }
        Reply::Refuse(code, why) => send(
            &mut stream,
            code,
            "text/plain; charset=utf-8",
            "",
            why.as_bytes(),
        ),
    };
    let _ = stream.shutdown(Shutdown::Both);
}

/// A token nobody could guess: 128 bits from the system, as 32 letters.
fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("the system gave no random numbers: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub struct Dashboard {
    port: u16,
    token: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Dashboard {
    /// Starts answering on this PC's own address, at `port`.
    pub fn start(port: u16, core: Arc<Core>) -> Result<Dashboard, String> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let listener = TcpListener::bind(address).map_err(|error| match error.kind() {
            std::io::ErrorKind::AddrInUse => format!("port {port} is in use by another program. Choose another with `vanishcam set dashboard_port <number>`."),
            _ => format!("port {port} could not be opened: {error}"),
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let token = new_token()?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (stop, token) = (Arc::clone(&stop), token.clone());
            let busy = Arc::new(AtomicUsize::new(0));
            std::thread::Builder::new()
                .name("vanishcam-dashboard".into())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let mut stream = match listener.accept() {
                            Ok((stream, _)) => stream,
                            Err(_) => {
                                std::thread::sleep(Duration::from_millis(40));
                                continue;
                            }
                        };
                        let _ = stream.set_nonblocking(false);
                        if busy.load(Ordering::SeqCst) >= MOST_CONNECTIONS {
                            let _ = send(
                                &mut stream,
                                503,
                                "text/plain; charset=utf-8",
                                "",
                                b"too many requests at once",
                            );
                            continue;
                        }
                        busy.fetch_add(1, Ordering::SeqCst);
                        let (core, token, stop, busy) = (
                            Arc::clone(&core),
                            token.clone(),
                            Arc::clone(&stop),
                            Arc::clone(&busy),
                        );
                        let spawned = std::thread::Builder::new()
                            .name("vanishcam-dashboard-request".into())
                            .spawn(move || {
                                answer(stream, &core, &token, port, &stop);
                                busy.fetch_sub(1, Ordering::SeqCst);
                            });
                        if spawned.is_err() {
                            // The closure, and the count it would have given back, are gone.
                        }
                    }
                })
                .map_err(|error| error.to_string())?
        };
        log!("dashboard on, at port {port}");
        Ok(Dashboard {
            port,
            token,
            stop,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The link that opens the page with its token.
    pub fn link(&self) -> String {
        format!("http://127.0.0.1:{}/?t={}", self.port, self.token)
    }
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        log!("dashboard off");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    const PORT: u16 = 48226;

    fn request(method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> HttpRequest {
        let mut head = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n");
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("host") {
                head = format!("{method} {target} HTTP/1.1\r\nHost: {value}\r\n");
            } else {
                head.push_str(&format!("{name}: {value}\r\n"));
            }
        }
        let mut parsed = parse_head(head.trim_end_matches("\r\n")).expect("a request");
        parsed.body = body.as_bytes().to_vec();
        parsed
    }

    fn refused(reply: Reply, code: u16) -> bool {
        matches!(reply, Reply::Refuse(got, _) if got == code)
    }

    #[test]
    fn the_page_is_given_without_a_token_and_holds_nothing_private() {
        assert_eq!(
            route(&request("GET", "/", &[], ""), TOKEN, PORT),
            Reply::Page
        );
        assert_eq!(
            route(
                &request("GET", &format!("/?t={TOKEN}"), &[], ""),
                TOKEN,
                PORT
            ),
            Reply::Page
        );
        assert!(!PAGE.contains(TOKEN));
        // The page loads nothing from anywhere else.
        assert!(!PAGE.contains("http://") && !PAGE.contains("https://") && !PAGE.contains("//cdn"));
    }

    #[test]
    fn status_and_preview_need_the_token() {
        for path in ["/api/status", "/preview.mjpg"] {
            assert!(
                refused(route(&request("GET", path, &[], ""), TOKEN, PORT), 403),
                "{path} without a token"
            );
            assert!(refused(
                route(
                    &request("GET", &format!("{path}?t=wrong"), &[], ""),
                    TOKEN,
                    PORT
                ),
                403
            ));
            assert!(refused(
                route(&request("GET", &format!("{path}?t="), &[], ""), TOKEN, PORT),
                403
            ));
            assert!(refused(
                route(
                    &request("GET", path, &[("X-VanishCam-Token", &TOKEN[..31])], ""),
                    TOKEN,
                    PORT
                ),
                403
            ));
        }
        assert_eq!(
            route(
                &request("GET", &format!("/api/status?t={TOKEN}"), &[], ""),
                TOKEN,
                PORT
            ),
            Reply::Status
        );
        assert_eq!(
            route(
                &request("GET", "/api/status", &[("X-VanishCam-Token", TOKEN)], ""),
                TOKEN,
                PORT
            ),
            Reply::Status
        );
        assert_eq!(
            route(
                &request("GET", &format!("/preview.mjpg?t={TOKEN}&n=5"), &[], ""),
                TOKEN,
                PORT
            ),
            Reply::Preview
        );
    }

    #[test]
    fn a_request_meant_for_another_host_is_refused() {
        // A page elsewhere that has been pointed at this PC still names itself.
        for host in [
            "evil.example",
            "evil.example:48226",
            "127.0.0.1",
            "127.0.0.1:1",
            "localhost:1",
        ] {
            let reply = route(
                &request(
                    "GET",
                    &format!("/api/status?t={TOKEN}"),
                    &[("Host", host)],
                    "",
                ),
                TOKEN,
                PORT,
            );
            assert!(refused(reply, 403), "host {host}");
            assert!(
                refused(
                    route(&request("GET", "/", &[("Host", host)], ""), TOKEN, PORT),
                    403
                ),
                "the page, host {host}"
            );
        }
        assert_eq!(
            route(
                &request(
                    "GET",
                    &format!("/api/status?t={TOKEN}"),
                    &[("Host", "localhost:48226")],
                    ""
                ),
                TOKEN,
                PORT
            ),
            Reply::Status
        );
        let mut no_host = request("GET", "/", &[], "");
        no_host.headers.clear();
        assert!(refused(route(&no_host, TOKEN, PORT), 403));
    }

    #[test]
    fn the_gesture_changes_only_for_the_page_itself() {
        let body = r#"{"gesture":"wipe"}"#;
        let ours = [
            ("X-VanishCam-Token", TOKEN),
            ("Origin", "http://127.0.0.1:48226"),
        ];
        assert_eq!(
            route(&request("POST", "/api/gesture", &ours, body), TOKEN, PORT),
            Reply::SetGesture(String::from("wipe"))
        );
        // Without the header, even with the token in the address: no.
        assert!(refused(
            route(
                &request("POST", &format!("/api/gesture?t={TOKEN}"), &[], body),
                TOKEN,
                PORT
            ),
            403
        ));
        // With the header but from another page: no.
        let theirs = [
            ("X-VanishCam-Token", TOKEN),
            ("Origin", "https://evil.example"),
        ];
        assert!(refused(
            route(&request("POST", "/api/gesture", &theirs, body), TOKEN, PORT),
            403
        ));
        // A gesture that does not exist, or none at all.
        assert!(refused(
            route(
                &request("POST", "/api/gesture", &ours, r#"{"gesture":"salute"}"#),
                TOKEN,
                PORT
            ),
            400
        ));
        assert!(refused(
            route(&request("POST", "/api/gesture", &ours, "wipe"), TOKEN, PORT),
            400
        ));
        // Nothing else can be changed, and nothing can be changed with GET.
        assert!(refused(
            route(&request("POST", "/api/status", &ours, ""), TOKEN, PORT),
            405
        ));
        assert!(refused(
            route(&request("GET", "/api/gesture", &ours, ""), TOKEN, PORT),
            405
        ));
        assert!(refused(
            route(&request("POST", "/api/settings", &ours, ""), TOKEN, PORT),
            404
        ));
    }

    #[test]
    fn other_methods_and_places_are_refused() {
        assert!(refused(
            route(&request("DELETE", "/", &[], ""), TOKEN, PORT),
            405
        ));
        // A browser asking whether another site may send the token header
        // gets no permission.
        assert!(refused(
            route(&request("OPTIONS", "/api/gesture", &[], ""), TOKEN, PORT),
            405
        ));
        assert!(refused(
            route(
                &request("GET", "/settings.toml", &[("X-VanishCam-Token", TOKEN)], ""),
                TOKEN,
                PORT
            ),
            404
        ));
        assert!(refused(
            route(
                &request(
                    "GET",
                    "/../background.bin",
                    &[("X-VanishCam-Token", TOKEN)],
                    ""
                ),
                TOKEN,
                PORT
            ),
            404
        ));
    }

    #[test]
    fn requests_are_read_as_written() {
        let parsed = parse_head("GET /preview.mjpg?t=abc%20d&n=1+2&flag HTTP/1.1\r\nHost: localhost:1\r\nX-Thing:  spaced  \r\nbroken line").unwrap();
        assert_eq!(
            (parsed.method.as_str(), parsed.path.as_str()),
            ("GET", "/preview.mjpg")
        );
        assert_eq!(parsed.query("t"), Some("abc d"));
        assert_eq!(parsed.query("n"), Some("1 2"));
        assert_eq!(parsed.query("flag"), Some(""));
        assert_eq!(parsed.header("x-thing"), Some("spaced"));
        assert_eq!(parse_head("hello"), None);
        assert_eq!(parse_head("GET http://elsewhere/ HTTP/1.1"), None);
        assert_eq!(parse_head("GET / SPDY/3"), None);
    }

    #[test]
    fn tokens_are_long_and_differ() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(a, b);
        assert!(same(&a, &a) && !same(&a, &b) && !same(&a, &a[..31]));
    }
}
