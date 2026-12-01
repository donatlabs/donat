//! Spans: one per HTTP request, and a child for each SQL statement and each
//! outbound call the request makes (ADR operations/013).
//!
//! A request's span is opened by [`trace_request`], the axum middleware, and
//! carried to the code below it in a task-local, so a statement or an
//! upstream call finds its parent without being handed one. Code that runs
//! outside a request — a cron delivery, a Process worker — has no parent and
//! records nothing. Neither do health probes, paths no route matched, and
//! requests whose caller's `traceparent` says it is not sampling.
//!
//! **What a span carries is bounded the way the metrics are**: the method,
//! the route *template*, the status, the role and the surface on the request;
//! the database system, the source and the kind of statement on a query; the
//! method, the host and the status on an outbound call. Never the query text,
//! its variables, a token, a claim other than the role, a raw path, or a tool's
//! arguments.
//!
//! An outbound call's client span is also what the callee is told of: the
//! call carries `traceparent: 00-<trace>-<client span>-01`, so a trace goes on
//! into the MCP upstream, the action handler or the remote schema
//! ([`ChildSpan::propagate`]). Only that header, only from a recorded span,
//! only when the deployment has not said `DONAT_OTLP_PROPAGATE=false`, and
//! never over a `traceparent` the declaration itself sets.
//!
//! Finished spans wait in a bounded queue for the exporter. A full queue drops
//! the span and counts it (`donat_otlp_spans_dropped_total{reason="queue_full"}`):
//! a request never waits on telemetry.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crate::telemetry::{count_dropped_spans, unix_nano_now};

/// How many finished spans wait for the exporter before new ones are dropped.
pub const QUEUE_CAPACITY: usize = 4096;

/// Whether spans are recorded at all: set once at boot when the deployment
/// names a collector. Off, the middleware and every child span cost one load.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Record spans from now on.
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Whether an outbound call carries its client span's `traceparent`: set
/// once at boot, with the push, unless the deployment said
/// `DONAT_OTLP_PROPAGATE=false`.
static PROPAGATE: AtomicBool = AtomicBool::new(false);

/// Send `traceparent` on outbound calls from now on.
pub fn enable_propagation() {
    PROPAGATE.store(true, Ordering::Relaxed);
}

fn propagating() -> bool {
    PROPAGATE.load(Ordering::Relaxed)
}

/// Set the switch either way, for a test holding the tests' switch lock.
#[cfg(test)]
fn set_propagation(on: bool) {
    PROPAGATE.store(on, Ordering::Relaxed);
}

/// The W3C `traceparent` an outbound call sends: version 00, the trace, the
/// client span that records the call as the callee's parent, and the
/// `sampled` flag, because only a recorded call sends one at all.
pub fn format_traceparent(trace_id: &[u8; 16], span_id: &[u8; 8]) -> String {
    format!("00-{}-{}-01", hex(trace_id), hex(span_id))
}

/// OTLP's `SpanKind`, as the integer the JSON encoding carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Internal = 1,
    Server = 2,
    Client = 3,
}

/// One attribute value. Only strings and integers: nothing a span says needs
/// more.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
}

/// A finished span, as the exporter encodes it.
#[derive(Debug, Clone, PartialEq)]
pub struct SpanRecord {
    pub trace_id: [u8; 16],
    pub span_id: [u8; 8],
    pub parent_span_id: Option<[u8; 8]>,
    pub name: String,
    pub kind: SpanKind,
    pub start_unix_nano: u64,
    pub end_unix_nano: u64,
    pub attributes: Vec<(&'static str, Value)>,
    /// OTLP `STATUS_CODE_ERROR`; otherwise the status is left unset.
    pub error: bool,
}

/// A queue that refuses rather than grows: what a full one is offered is
/// handed back to be counted.
#[derive(Debug)]
pub(crate) struct BoundedQueue<T> {
    items: VecDeque<T>,
    capacity: usize,
}

impl<T> BoundedQueue<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            items: VecDeque::new(),
            capacity,
        }
    }

    /// Queue `item`, or hand it back when the queue is full.
    pub(crate) fn push(&mut self, item: T) -> Result<(), T> {
        if self.items.len() >= self.capacity {
            return Err(item);
        }
        self.items.push_back(item);
        Ok(())
    }

    /// Up to `max` items, oldest first.
    pub(crate) fn take(&mut self, max: usize) -> Vec<T> {
        let n = self.items.len().min(max);
        self.items.drain(..n).collect()
    }
}

fn queue() -> &'static Mutex<BoundedQueue<SpanRecord>> {
    static QUEUE: OnceLock<Mutex<BoundedQueue<SpanRecord>>> = OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(BoundedQueue::new(QUEUE_CAPACITY)))
}

/// Woken when a full push's worth of spans is waiting, so the exporter does
/// not let the queue fill between its timed flushes.
static BATCH_READY: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Queue a finished span, or drop and count it when the queue is full.
pub(crate) fn push(span: SpanRecord) {
    let (refused, queued) = match queue().lock() {
        Ok(mut queue) => (queue.push(span).is_err(), queue.items.len()),
        Err(poisoned) => {
            let mut queue = poisoned.into_inner();
            (queue.push(span).is_err(), queue.items.len())
        }
    };
    if refused {
        count_dropped_spans("queue_full", 1);
    } else if queued == super::SPANS_PER_PUSH {
        BATCH_READY.notify_one();
    }
}

/// Wait until a full push's worth of spans is queued.
pub(crate) async fn batch_ready() {
    BATCH_READY.notified().await;
}

/// How many finished spans wait for the exporter.
pub(crate) fn queued() -> usize {
    match queue().lock() {
        Ok(queue) => queue.items.len(),
        Err(poisoned) => poisoned.into_inner().items.len(),
    }
}

/// Take up to `max` finished spans, oldest first.
pub(crate) fn take(max: usize) -> Vec<SpanRecord> {
    match queue().lock() {
        Ok(mut queue) => queue.take(max),
        Err(poisoned) => poisoned.into_inner().take(max),
    }
}

/// Random bytes for an id, never all zero (W3C and OTLP both call an
/// all-zero id invalid).
fn random_id<const N: usize>() -> [u8; N] {
    use ring::rand::SecureRandom;
    static RANDOM: OnceLock<ring::rand::SystemRandom> = OnceLock::new();
    let random = RANDOM.get_or_init(ring::rand::SystemRandom::new);
    loop {
        let mut id = [0u8; N];
        if random.fill(&mut id).is_err() {
            // The system's generator failed: fall back to the clock and a
            // counter, which is unique enough for an id that is not a secret.
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let seed = unix_nano_now() ^ COUNTER.fetch_add(1, Ordering::Relaxed).rotate_left(32);
            for (index, byte) in id.iter_mut().enumerate() {
                *byte = (seed >> ((index % 8) * 8)) as u8 ^ index as u8;
            }
        }
        if id.iter().any(|byte| *byte != 0) {
            return id;
        }
    }
}

/// Lower-case hex, as OTLP/JSON spells `traceId` and `spanId`.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 {
        return None;
    }
    let digit = |ch: u8| match ch {
        b'0'..=b'9' => Some(ch - b'0'),
        b'a'..=b'f' => Some(ch - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; N];
    for (index, pair) in text.as_bytes().chunks(2).enumerate() {
        out[index] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}

/// A caller's W3C trace context: the trace this request continues, the span
/// that made it, and whether the caller is recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Traceparent {
    pub trace_id: [u8; 16],
    pub parent_span_id: [u8; 8],
    pub sampled: bool,
}

/// Parse a `traceparent` header (W3C Trace Context, level 1). Anything that
/// is not one is ignored and the request starts a trace of its own, as the
/// recommendation says a receiver does.
pub fn parse_traceparent(value: &str) -> Option<Traceparent> {
    let value = value.trim();
    let mut parts = value.split('-');
    let version = parts.next()?;
    let trace_id = parts.next()?;
    let parent = parts.next()?;
    let flags = parts.next()?;
    let version: [u8; 1] = unhex(version)?;
    // Version 255 is invalid; version 0 has exactly four fields, and a later
    // version may add fields after them.
    if version[0] == 0xff || (version[0] == 0 && parts.next().is_some()) {
        return None;
    }
    let trace_id: [u8; 16] = unhex(trace_id)?;
    let parent_span_id: [u8; 8] = unhex(parent)?;
    let flags: [u8; 1] = unhex(flags)?;
    if trace_id.iter().all(|byte| *byte == 0) || parent_span_id.iter().all(|byte| *byte == 0) {
        return None;
    }
    Some(Traceparent {
        trace_id,
        parent_span_id,
        sampled: flags[0] & 1 == 1,
    })
}

/// What the request's own code tells its span: the surface that answered
/// and the role it answered as.
#[derive(Debug, Default)]
struct Call {
    surface: Option<&'static str>,
    role: Option<String>,
}

/// The request a task is serving, for the spans opened beneath it.
#[derive(Clone)]
struct Current {
    trace_id: [u8; 16],
    span_id: [u8; 8],
    call: Arc<Mutex<Call>>,
}

tokio::task_local! {
    static CURRENT: Current;
}

/// Tell the current request's span which surface answered it and as which
/// role. A no-op outside a traced request.
pub fn note_call(surface: &'static str, role: &str) {
    let _ = CURRENT.try_with(|current| {
        if let Ok(mut call) = current.call.lock() {
            call.surface = Some(surface);
            call.role = Some(role.to_string());
        }
    });
}

/// A span below the current request: a statement or an outbound call. It is
/// queued when dropped; outside a traced request it is nothing at all.
pub struct ChildSpan(Option<Box<OpenChild>>);

struct OpenChild {
    trace_id: [u8; 16],
    parent: [u8; 8],
    span_id: [u8; 8],
    name: &'static str,
    kind: SpanKind,
    start_unix_nano: u64,
    clock: Instant,
    attributes: Vec<(&'static str, Value)>,
    error: bool,
}

impl ChildSpan {
    /// Open a span named `name` under the current request, if there is one.
    pub fn start(name: &'static str, kind: SpanKind) -> Self {
        if !enabled() {
            return Self(None);
        }
        let open = CURRENT
            .try_with(|current| {
                Box::new(OpenChild {
                    trace_id: current.trace_id,
                    parent: current.span_id,
                    span_id: random_id(),
                    name,
                    kind,
                    start_unix_nano: unix_nano_now(),
                    clock: Instant::now(),
                    attributes: Vec::new(),
                    error: false,
                })
            })
            .ok();
        Self(open)
    }

    /// Whether anything will be recorded: lets a caller skip work that only
    /// feeds attributes.
    pub fn is_recording(&self) -> bool {
        self.0.is_some()
    }

    pub fn set_str(&mut self, key: &'static str, value: impl Into<String>) {
        if let Some(open) = &mut self.0 {
            open.attributes.push((key, Value::Str(value.into())));
        }
    }

    pub fn set_int(&mut self, key: &'static str, value: i64) {
        if let Some(open) = &mut self.0 {
            open.attributes.push((key, Value::Int(value)));
        }
    }

    /// Mark the span failed (OTLP `STATUS_CODE_ERROR`).
    pub fn set_error(&mut self) {
        if let Some(open) = &mut self.0 {
            open.error = true;
        }
    }

    /// A client span for one outbound HTTP call: named by its method, as
    /// the HTTP conventions name a client span, with the host it went to and
    /// what kind of call it was (`mcp_upstream`, `action`, `remote_schema`).
    /// Never the path or the query, which can carry an id or a key.
    pub fn outbound(kind: &'static str, method: &str, url: &str) -> Self {
        if !enabled() {
            return Self(None);
        }
        let method = known_method(method);
        let name = if method == OTHER_METHOD {
            "HTTP"
        } else {
            method
        };
        let mut span = Self::start(name, SpanKind::Client);
        if span.is_recording() {
            span.set_str("http.request.method", method);
            if let Some(host) = host_of(url) {
                span.set_str("server.address", host);
            }
            span.set_str("donat.outbound", kind);
        }
        span
    }

    /// The `traceparent` this call sends: `None` unless the push is on,
    /// propagation is, and the span is recording (a request whose caller is
    /// not sampling records nothing and sends nothing).
    pub fn traceparent(&self) -> Option<String> {
        let open = self.0.as_ref().filter(|_| propagating())?;
        Some(format_traceparent(&open.trace_id, &open.span_id))
    }

    /// Add this span's `traceparent` to `request`, unless it already carries
    /// one: a `traceparent` a declaration sets (an action's `headers`, a
    /// transform's) is the deployment's, and wins. Nothing else of the trace
    /// context is added: no `tracestate`, no `baggage`.
    pub fn propagate(&self, request: &mut reqwest::Request) {
        if let Some(value) = self.traceparent() {
            insert_traceparent(request.headers_mut(), &value);
        }
    }

    /// Send `request`, carrying this span's `traceparent` as
    /// [`ChildSpan::propagate`] adds it. With nothing to add the request is
    /// sent exactly as it was built.
    pub async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let Some(value) = self.traceparent() else {
            return request.send().await;
        };
        let (client, built) = request.build_split();
        let mut built = built?;
        insert_traceparent(built.headers_mut(), &value);
        client.execute(built).await
    }

    /// What the other end answered: a 5xx is a failed call.
    pub fn set_response_status(&mut self, status: u16) {
        self.set_int("http.response.status_code", i64::from(status));
        if status >= 500 {
            self.set_error();
        }
    }
}

impl Drop for ChildSpan {
    fn drop(&mut self) {
        let Some(open) = self.0.take() else {
            return;
        };
        let elapsed = u64::try_from(open.clock.elapsed().as_nanos()).unwrap_or(u64::MAX);
        push(SpanRecord {
            trace_id: open.trace_id,
            span_id: open.span_id,
            parent_span_id: Some(open.parent),
            name: open.name.to_string(),
            kind: open.kind,
            start_unix_nano: open.start_unix_nano,
            end_unix_nano: open.start_unix_nano.saturating_add(elapsed),
            attributes: open.attributes,
            error: open.error,
        });
    }
}

/// Put `value` in `headers` as `traceparent`, unless one is there already.
fn insert_traceparent(headers: &mut reqwest::header::HeaderMap, value: &str) {
    if headers.contains_key(TRACEPARENT) {
        return;
    }
    if let Ok(value) = reqwest::header::HeaderValue::from_str(value) {
        headers.insert(TRACEPARENT, value);
    }
}

const TRACEPARENT: &str = "traceparent";

/// What the HTTP conventions record for a method outside the standard set.
const OTHER_METHOD: &str = "_OTHER";

/// A standard HTTP method, or `_OTHER`: a method is the caller's text, and a
/// span attribute stays bounded.
fn known_method(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        "CONNECT" => "CONNECT",
        "TRACE" => "TRACE",
        _ => OTHER_METHOD,
    }
}

/// The host of an outbound URL, for a client span: never its path or query,
/// which can carry an id or a key.
pub fn host_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_string();
    Some(host)
}

/// What the caller's `traceparent` decides: whether this request is
/// recorded at all (a caller that is not sampling is not recorded here
/// either), and the trace it continues. An MCP request never continues the
/// caller's trace — its caller is an assistant's client, and the context in
/// front of it is whatever a proxy or mesh on the way set, which `/mcp`
/// ignores rather than refuses — but a mesh's choice not to sample it is
/// honoured like anyone's (ADR operations/013).
fn continued_trace(
    route: &str,
    headers: &axum::http::HeaderMap,
) -> (bool, Option<Traceparent>) {
    let caller = headers
        .get("traceparent")
        .and_then(|value| value.to_str().ok())
        .and_then(parse_traceparent);
    let recorded = !caller.is_some_and(|parent| !parent.sampled);
    let continued = if route == "/mcp" { None } else { caller };
    (recorded, continued)
}

/// The axum middleware that gives every request its span.
///
/// Mounted with `Router::layer`, so it runs after routing and the span is
/// named after the route template (`POST /api/rest/{*path}`), never the path
/// a caller typed. A request carrying a valid `traceparent` continues the
/// caller's trace, under the caller's span; one whose caller is not recording
/// (`sampled` flag clear) is not recorded here either.
pub async fn trace_request(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if !enabled() {
        return next.run(request).await;
    }
    let method = known_method(request.method().as_str());
    let Some(route) = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|path| path.as_str().to_string())
    else {
        // A path no route matched is answered 404 by the router or served
        // by the panel's fallback. Anybody can send them by the thousand
        // without signing in; traced, they would push the requests somebody
        // made out of a bounded queue.
        return next.run(request).await;
    };
    let (recorded, incoming) = continued_trace(&route, request.headers());
    if !recorded {
        return next.run(request).await;
    }
    // An orchestrator's probes arrive every few seconds on every replica: a
    // trace of each would bury the requests somebody made.
    if matches!(route.as_str(), "/healthz" | "/readyz") {
        return next.run(request).await;
    }
    let current = Current {
        trace_id: incoming
            .map(|parent| parent.trace_id)
            .unwrap_or_else(random_id),
        span_id: random_id(),
        call: Arc::new(Mutex::new(Call::default())),
    };
    let mut span = ServerSpan {
        current: current.clone(),
        parent_span_id: incoming.map(|parent| parent.parent_span_id),
        method,
        route,
        start_unix_nano: unix_nano_now(),
        clock: Instant::now(),
        status: None,
    };
    let response = CURRENT.scope(current, next.run(request)).await;
    span.status = Some(response.status().as_u16());
    response
}

/// A request's own span, recorded when it is dropped: after the answer, or
/// when the request's future is dropped before one (the caller went away, a
/// deadline cut it off). Its children are queued as they finish, so the
/// parent is recorded either way rather than leaving them orphaned.
struct ServerSpan {
    current: Current,
    parent_span_id: Option<[u8; 8]>,
    method: &'static str,
    route: String,
    start_unix_nano: u64,
    clock: Instant,
    /// The status answered; `None` when the request never was.
    status: Option<u16>,
}

impl Drop for ServerSpan {
    fn drop(&mut self) {
        let elapsed = u64::try_from(self.clock.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let mut attributes = vec![
            ("http.request.method", Value::Str(self.method.to_string())),
            ("http.route", Value::Str(self.route.clone())),
        ];
        if let Some(status) = self.status {
            attributes.push(("http.response.status_code", Value::Int(i64::from(status))));
        }
        if let Ok(call) = self.current.call.lock() {
            if let Some(surface) = call.surface {
                attributes.push(("donat.surface", Value::Str(surface.to_string())));
            }
            if let Some(role) = &call.role {
                attributes.push(("donat.role", Value::Str(role.clone())));
            }
        }
        push(SpanRecord {
            trace_id: self.current.trace_id,
            span_id: self.current.span_id,
            parent_span_id: self.parent_span_id,
            // The HTTP semantic conventions' server span name: the method and
            // the route template.
            name: if self.method == OTHER_METHOD {
                "HTTP".to_string()
            } else {
                format!("{} {}", self.method, self.route)
            },
            kind: SpanKind::Server,
            start_unix_nano: self.start_unix_nano,
            end_unix_nano: self.start_unix_nano.saturating_add(elapsed),
            attributes,
            // A server span is an error when the server failed or never
            // answered; a refused request was answered correctly.
            error: self.status.is_none_or(|status| status >= 500),
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_mcp_request_starts_its_own_trace_whatever_a_proxy_set() {
        let header = |value: &str| {
            let mut headers = axum::http::HeaderMap::new();
            headers.insert("traceparent", value.parse().unwrap());
            headers
        };
        let sampled = header("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01");
        assert_eq!(continued_trace("/mcp", &sampled), (true, None));
        let (recorded, continued) = continued_trace("/v1/graphql", &sampled);
        assert!(recorded);
        assert_eq!(
            continued.unwrap().parent_span_id,
            [0x00, 0xf0, 0x67, 0xaa, 0x0b, 0xa9, 0x02, 0xb7]
        );
        // A mesh that is not sampling the request is honoured on /mcp too.
        let unsampled = header("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00");
        assert_eq!(continued_trace("/mcp", &unsampled), (false, None));
        assert!(!continued_trace("/v1/graphql", &unsampled).0);
    }

    use super::*;

    /// Held by every test that reads the process-wide queue, so one does not
    /// take another's spans.
    static QUEUE_READERS: Mutex<()> = Mutex::new(());

    /// Held by every test that sets the propagation switch, taken before
    /// [`QUEUE_READERS`] when both are.
    static PROPAGATION: Mutex<()> = Mutex::new(());

    #[test]
    fn a_valid_traceparent_is_continued() {
        let parent =
            parse_traceparent("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").unwrap();
        assert_eq!(hex(&parent.trace_id), "4bf92f3577b34da6a3ce929d0e0e4736");
        assert_eq!(hex(&parent.parent_span_id), "00f067aa0ba902b7");
        assert!(parent.sampled);
        let unsampled =
            parse_traceparent("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00").unwrap();
        assert!(!unsampled.sampled);
    }

    #[test]
    fn a_malformed_traceparent_is_ignored() {
        for value in [
            "",
            "garbage",
            // Upper case is not the format.
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            // All-zero ids are invalid.
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            // Version 255 is invalid; version 0 has four fields only.
            "ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-extra",
            // Wrong lengths.
            "00-4bf92f3577b34da6a3ce929d0e0e473-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b-01",
        ] {
            assert_eq!(parse_traceparent(value), None, "{value:?}");
        }
        // A later version may carry more fields after the four it shares.
        assert!(
            parse_traceparent("01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-later")
                .is_some()
        );
    }

    #[test]
    fn a_full_queue_refuses_instead_of_growing() {
        let mut queue = BoundedQueue::new(2);
        assert!(queue.push(1).is_ok());
        assert!(queue.push(2).is_ok());
        assert_eq!(queue.push(3), Err(3));
        assert_eq!(queue.take(1), vec![1]);
        assert!(queue.push(4).is_ok());
        assert_eq!(queue.take(10), vec![2, 4]);
        assert!(queue.take(10).is_empty());
    }

    #[test]
    fn ids_are_random_and_never_zero() {
        let a: [u8; 16] = random_id();
        let b: [u8; 16] = random_id();
        assert_ne!(a, b);
        assert!(a.iter().any(|byte| *byte != 0));
        assert_eq!(hex(&[0x00, 0xab, 0x0f]), "00ab0f");
    }

    #[test]
    fn a_child_span_outside_a_request_records_nothing() {
        enable();
        let span = ChildSpan::start("db.query", SpanKind::Client);
        assert!(!span.is_recording());
    }

    #[test]
    fn a_child_span_inside_a_request_is_parented_on_it() {
        let _turn = QUEUE_READERS.lock().unwrap_or_else(|p| p.into_inner());
        enable();
        let current = Current {
            trace_id: [7; 16],
            span_id: [9; 8],
            call: Arc::new(Mutex::new(Call::default())),
        };
        CURRENT.sync_scope(current, || {
            let mut span = ChildSpan::start("unit.child", SpanKind::Client);
            assert!(span.is_recording());
            span.set_str("db.system.name", "postgresql");
            span.set_error();
            note_call("graphql", "user");
        });
        let spans = take(QUEUE_CAPACITY);
        let span = spans
            .iter()
            .find(|span| span.name == "unit.child")
            .expect("the child span was queued");
        assert_eq!(span.trace_id, [7; 16]);
        assert_eq!(span.parent_span_id, Some([9; 8]));
        assert!(span.error);
        assert!(span.end_unix_nano >= span.start_unix_nano);
    }

    #[test]
    fn a_request_dropped_before_its_answer_is_recorded_as_failed() {
        let _turn = QUEUE_READERS.lock().unwrap_or_else(|p| p.into_inner());
        let span = ServerSpan {
            current: Current {
                trace_id: [3; 16],
                span_id: [4; 8],
                call: Arc::new(Mutex::new(Call::default())),
            },
            parent_span_id: None,
            method: "POST",
            route: "/unit/dropped".to_string(),
            start_unix_nano: unix_nano_now(),
            clock: Instant::now(),
            status: None,
        };
        drop(span);
        let spans = take(QUEUE_CAPACITY);
        let span = spans
            .iter()
            .find(|span| span.name == "POST /unit/dropped")
            .expect("the dropped request's span was queued");
        assert!(span.error);
        assert!(
            !span
                .attributes
                .iter()
                .any(|(key, _)| *key == "http.response.status_code")
        );
    }

    #[test]
    fn an_outbound_traceparent_names_the_trace_and_the_client_span() {
        let value = format_traceparent(
            &[0x4b; 16],
            &[0x00, 0xf0, 0x67, 0xaa, 0x0b, 0xa9, 0x02, 0xb7],
        );
        assert_eq!(
            value,
            "00-4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b-00f067aa0ba902b7-01"
        );
        // What the engine sends, it would itself continue.
        let parsed = parse_traceparent(&value).unwrap();
        assert_eq!(parsed.trace_id, [0x4b; 16]);
        assert!(parsed.sampled);
    }

    #[test]
    fn a_declared_traceparent_is_not_overwritten() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("traceparent", "declared".parse().unwrap());
        insert_traceparent(&mut headers, "00-aa-bb-01");
        assert_eq!(headers.get("traceparent").unwrap(), "declared");
        assert_eq!(headers.len(), 1);
        // A declaration may spell the name in any case: it is the same header.
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::HeaderName::from_bytes(b"TraceParent").unwrap(),
            "declared".parse().unwrap(),
        );
        insert_traceparent(&mut headers, "00-aa-bb-01");
        assert_eq!(headers.get("traceparent").unwrap(), "declared");
        assert_eq!(headers.len(), 1);
        let mut headers = reqwest::header::HeaderMap::new();
        insert_traceparent(&mut headers, "00-aa-bb-01");
        assert_eq!(headers.get("traceparent").unwrap(), "00-aa-bb-01");
    }

    #[test]
    fn nothing_is_propagated_outside_a_request() {
        let _switch = PROPAGATION.lock().unwrap_or_else(|p| p.into_inner());
        // Outside a request, whatever the switches say.
        enable();
        enable_propagation();
        let span = ChildSpan::outbound("action", "POST", "http://handler.example/x");
        assert_eq!(span.traceparent(), None);
        let mut request = reqwest::Request::new(
            reqwest::Method::POST,
            "http://handler.example/x".parse().unwrap(),
        );
        span.propagate(&mut request);
        assert!(request.headers().is_empty());
        // A span that records nothing sends nothing.
        assert_eq!(ChildSpan(None).traceparent(), None);
    }

    #[test]
    fn a_recording_span_sends_its_own_id_once_propagation_is_on() {
        let _switch = PROPAGATION.lock().unwrap_or_else(|p| p.into_inner());
        let _turn = QUEUE_READERS.lock().unwrap_or_else(|p| p.into_inner());
        enable();
        enable_propagation();
        let current = Current {
            trace_id: [7; 16],
            span_id: [9; 8],
            call: Arc::new(Mutex::new(Call::default())),
        };
        CURRENT.sync_scope(current, || {
            let span = ChildSpan::outbound("action", "POST", "http://handler.example/x");
            let open = span.0.as_ref().expect("recording");
            let expected = format_traceparent(&[7; 16], &open.span_id);
            assert_eq!(span.traceparent().as_deref(), Some(expected.as_str()));
            let mut request = reqwest::Request::new(
                reqwest::Method::POST,
                "http://handler.example/x".parse().unwrap(),
            );
            span.propagate(&mut request);
            assert_eq!(
                request.headers().get("traceparent").unwrap(),
                expected.as_str()
            );
            assert_eq!(request.headers().len(), 1);
        });
        let _ = take(QUEUE_CAPACITY);
    }

    /// A listener answering 200 to each request, keeping each request's
    /// header lines, lower-cased.
    fn header_recorder() -> (String, Arc<Mutex<Vec<Vec<String>>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                let lines = String::from_utf8_lossy(&head)
                    .lines()
                    .skip(1)
                    .filter(|line| !line.is_empty())
                    .map(str::to_ascii_lowercase)
                    .collect();
                record.lock().unwrap().push(lines);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                );
            }
        });
        (url, seen)
    }

    /// What [`ChildSpan::send`] puts on the wire, inside a recorded request:
    /// the span's `traceparent` with the switch on, nothing with it off
    /// (`DONAT_OTLP_PROPAGATE=false`), and a declared one, in any case, as
    /// declared.
    #[test]
    fn send_adds_the_traceparent_only_with_the_switch_and_never_over_a_declared_one() {
        let _switch = PROPAGATION.lock().unwrap_or_else(|p| p.into_inner());
        let _turn = QUEUE_READERS.lock().unwrap_or_else(|p| p.into_inner());
        enable();
        let (url, seen) = header_recorder();
        let client = reqwest::Client::new();
        let sent = |on: bool, declared: Option<&'static str>| {
            set_propagation(on);
            let current = Current {
                trace_id: [7; 16],
                span_id: [9; 8],
                call: Arc::new(Mutex::new(Call::default())),
            };
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let span_id = runtime.block_on(CURRENT.scope(current, async {
                let span = ChildSpan::outbound("action", "POST", &url);
                let mut request = client.post(&url);
                if let Some(value) = declared {
                    request = request.header("TraceParent", value);
                }
                let response = span.send(request).await.expect("the recorder answers");
                assert_eq!(response.status(), 200);
                hex(&span.0.as_ref().expect("recording").span_id)
            }));
            let lines = seen.lock().unwrap().pop().expect("a request arrived");
            let traceparents: Vec<String> = lines
                .into_iter()
                .filter_map(|line| line.strip_prefix("traceparent: ").map(str::to_string))
                .collect();
            (span_id, traceparents)
        };

        let (span_id, on) = sent(true, None);
        assert_eq!(
            on,
            vec![format!("00-07070707070707070707070707070707-{span_id}-01")]
        );
        let (_, off) = sent(false, None);
        assert!(off.is_empty(), "{off:?}");
        let declared = "00-11111111111111111111111111111111-2222222222222222-01";
        let (_, kept) = sent(true, Some(declared));
        assert_eq!(kept, vec![declared.to_string()]);
        set_propagation(true);
        let _ = take(QUEUE_CAPACITY);
    }

    #[test]
    fn a_method_outside_the_standard_set_is_other() {
        assert_eq!(known_method("PATCH"), "PATCH");
        assert_eq!(known_method("BREW"), "_OTHER");
        assert_eq!(known_method("get"), "_OTHER");
    }

    #[test]
    fn an_outbound_span_names_the_host_and_never_the_path() {
        assert_eq!(
            host_of("https://api.example.com/v1/customers/42?key=secret").as_deref(),
            Some("api.example.com")
        );
        assert_eq!(host_of("not a url"), None);
    }
}
