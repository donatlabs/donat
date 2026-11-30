//! A recording webhook stub for cron-trigger conformance.
//!
//! Unlike the action stub (which only answers), this one *records* every
//! request the engine's cron delivery loop sends, so a test can assert the
//! exact envelope and headers. Behavior by path:
//!
//! - `/ok` (and anything else)  → always 200, body `{}`.
//! - `/fail-then-ok`            → 500 on the first hit, 200 afterwards (to
//!   exercise retries).
//! - `/list`, `/get-list`       → 200 with a two-item list, so that a stub
//!   playing an action handler has an output an `invoke` trigger's `then`
//!   can walk.
//! - `/fail-then-list`          → 500 once, then the same list.
//! - `/echo-fail`               → 400 whose message repeats `input.token`,
//!   the way an API that rejects a credential often does.
//!
//! [`spawn_dropping`] starts one that records each request and then closes
//! the connection without answering: a receiver that is broken, for a case
//! about what the engine does when its pushes fail. [`spawn_silent`] records
//! each request and never answers, holding the connection open until the
//! sender gives up: a receiver that hangs.
//!
//! A test waits for a delivery with [`CronWebhook::wait_until`], which wakes
//! on each one rather than on a clock.
//!
//! Raw HTTP/1.1, one request per connection (`Connection: close`), matching
//! the dependency-free style of the rest of the harness.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value as Json;

type ParsedRequest = (String, String, Json, Vec<(String, String)>);

/// One recorded delivery: the request path, parsed JSON body, and headers
/// (lower-cased names).
#[derive(Clone)]
pub struct Received {
    pub method: String,
    pub path: String,
    pub body: Json,
    pub headers: Vec<(String, String)>,
}

/// A handle to the running stub. Cheap to clone (shared recording buffer).
#[derive(Clone)]
pub struct CronWebhook {
    base: String,
    received: Arc<Mutex<Vec<Received>>>,
    /// Notified after every delivery is recorded.
    arrived: Arc<Condvar>,
}

impl CronWebhook {
    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// All deliveries recorded so far, in arrival order.
    pub fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    /// Wait until `check` finds what it looks for among the deliveries so
    /// far, looking again as each new one arrives. Panics naming `what` once
    /// `within` has passed: the deadline only bounds a delivery that never
    /// comes.
    #[track_caller]
    pub fn wait_until<T>(
        &self,
        what: &str,
        within: Duration,
        mut check: impl FnMut(&[Received]) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + within;
        let mut received = self.received.lock().unwrap();
        loop {
            if let Some(found) = check(&received) {
                return found;
            }
            let left = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| panic!("timed out after {within:?} waiting for {what}"));
            received = self.arrived.wait_timeout(received, left).unwrap().0;
        }
    }

    /// Number of deliveries recorded for a given request path.
    pub fn count_for(&self, path: &str) -> usize {
        self.received
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.path == path)
            .count()
    }
}

/// What the stub does once a request is recorded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// Answer by path, as the module describes.
    ByPath,
    /// Close the connection unanswered.
    Drop,
    /// Never answer; keep the connection until the sender closes it.
    Never,
}

/// Start the stub on an ephemeral localhost port.
pub fn spawn() -> CronWebhook {
    spawn_answering(Answer::ByPath)
}

/// Start a stub that records each request and closes the connection without
/// answering it.
pub fn spawn_dropping() -> CronWebhook {
    spawn_answering(Answer::Drop)
}

/// Start a stub that records each request and never answers it.
pub fn spawn_silent() -> CronWebhook {
    spawn_answering(Answer::Never)
}

fn spawn_answering(answer: Answer) -> CronWebhook {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind cron webhook stub");
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let received = Arc::new(Mutex::new(Vec::<Received>::new()));
    let arrived = Arc::new(Condvar::new());
    let received_thread = received.clone();
    let arrived_thread = arrived.clone();

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let received = received_thread.clone();
            let arrived = arrived_thread.clone();
            std::thread::spawn(move || {
                if let Some((method, path, body, headers)) = read_request(&mut stream) {
                    // Decide the status from the count BEFORE this request, so
                    // `/fail-then-ok` fails exactly once.
                    let prior = received
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|r| r.path == path)
                        .count();
                    let echoed_token = body
                        .pointer("/input/token")
                        .and_then(Json::as_str)
                        .unwrap_or("")
                        .to_string();
                    received.lock().unwrap().push(Received {
                        method,
                        path: path.clone(),
                        body,
                        headers,
                    });
                    arrived.notify_all();
                    match answer {
                        Answer::ByPath => {}
                        Answer::Drop => {
                            // Closed unanswered: the sender sees a broken
                            // exchange, never a status.
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            return;
                        }
                        Answer::Never => {
                            // Read until the sender closes: a read returns
                            // 0 (or fails) only then.
                            let mut sink = [0u8; 1024];
                            while matches!(stream.read(&mut sink), Ok(n) if n > 0) {}
                            return;
                        }
                    }
                    let list = || {
                        serde_json::json!([
                            { "identifier": "A-1", "title": "one" },
                            { "identifier": "A-2", "title": "two" }
                        ])
                    };
                    let (status, body) = if path.starts_with("/echo-fail") {
                        (
                            400,
                            serde_json::json!({
                                "message": format!("invalid token {echoed_token}"),
                                "code": "unauthorized"
                            }),
                        )
                    } else if path.starts_with("/fail-then-list") {
                        if prior == 0 {
                            (500, Json::Object(Default::default()))
                        } else {
                            (200, list())
                        }
                    } else if path.starts_with("/fail-then-ok") {
                        // 500 on the first hit, 200 afterwards (retry → success).
                        (
                            if prior == 0 { 500 } else { 200 },
                            Json::Object(Default::default()),
                        )
                    } else if path.starts_with("/fail") {
                        // Always fails — exercises retry exhaustion.
                        (500, Json::Object(Default::default()))
                    } else if path.starts_with("/list") || path.starts_with("/get-list") {
                        (200, list())
                    } else {
                        (200, Json::Object(Default::default()))
                    };
                    write_response(&mut stream, status, &body);
                }
            });
        }
    });

    CronWebhook {
        base,
        received,
        arrived,
    }
}

/// Parse one HTTP request: returns (path, parsed-json-body, headers).
fn read_request(stream: &mut TcpStream) -> Option<ParsedRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos;
        }
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut headers = Vec::new();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim().to_string();
            if k == "content-length" {
                content_len = v.parse().unwrap_or(0);
            }
            headers.push((k, v));
        }
    }

    let mut body_bytes = buf[header_end + 4..].to_vec();
    while body_bytes.len() < content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body_bytes.extend_from_slice(&tmp[..n]);
    }
    let body: Json = serde_json::from_slice(&body_bytes).unwrap_or(Json::Null);
    Some((method, path, body, headers))
}

fn write_response(stream: &mut TcpStream, status: u16, body: &Json) {
    let body = serde_json::to_vec(body).unwrap_or_default();
    let reason = if status == 200 { "OK" } else { "Error" };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
