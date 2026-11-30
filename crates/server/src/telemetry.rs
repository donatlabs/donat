//! What the engine counts about its calls, for a Prometheus scrape (ADR
//! operations/011).
//!
//! Every call the journal sees is counted here too, whether or not the
//! deployment keeps a journal: by surface, role and outcome, with its
//! duration in a histogram, and an MCP call by the tool it named. The text is
//! served on its own port (`DONAT_METRICS_PORT`), never beside the API, so
//! the counts a deployment's operator scrapes are not handed to its callers.
//!
//! Labels are bounded by what the deployment declares — its surfaces, its
//! roles, its published tools, the engine's error codes — and never carry a
//! person, a tenant or anything a caller typed.
//!
//! The same counts are pushed over OTLP when the deployment names a
//! collector (`crate::otlp`, ADR operations/013); this module is what both
//! read.
//!
//! The metric names, the counter/histogram split and the latency buckets
//! follow the reference listed in `THIRD_PARTY_NOTICES.md`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The upper bounds of the latency histogram, in seconds.
pub const LATENCY_BUCKETS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0,
];

/// The environment variable naming the port `/metrics` is served on.
pub const METRICS_PORT_VARIABLE: &str = "DONAT_METRICS_PORT";

#[derive(Debug, Default, Clone)]
pub(crate) struct Histogram {
    /// One count per bucket, cumulative only when rendered. A duration above
    /// the last bound is in `count` and in no bucket.
    pub(crate) counts: [u64; LATENCY_BUCKETS.len()],
    pub(crate) sum: f64,
    pub(crate) count: u64,
}

impl Histogram {
    fn observe(&mut self, seconds: f64) {
        if let Some(index) = LATENCY_BUCKETS.iter().position(|bound| seconds <= *bound) {
            self.counts[index] += 1;
        }
        self.sum += seconds;
        self.count += 1;
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Registry {
    /// `(surface, role, status)` → calls.
    pub(crate) requests: BTreeMap<(String, String, String), u64>,
    /// `(surface, role, error_code)` → calls not answered.
    pub(crate) failures: BTreeMap<(String, String, String), u64>,
    /// `surface` → durations.
    pub(crate) durations: BTreeMap<String, Histogram>,
    /// `(tool, status)` → MCP tool calls.
    pub(crate) tools: BTreeMap<(String, String), u64>,
    /// `signal` (`metrics`, `traces`) → pushes to the OTLP collector that
    /// failed (ADR operations/013).
    pub(crate) export_failures: BTreeMap<String, u64>,
    /// `reason` (`queue_full`, `export_failed`) → spans that never reached
    /// the collector.
    pub(crate) spans_dropped: BTreeMap<String, u64>,
    /// `variable` → secret references read again whose value had changed
    /// (ADR operations/014).
    pub(crate) secret_rotations: BTreeMap<String, u64>,
    /// `variable` → secret references that could not be read again, their
    /// last good value kept.
    pub(crate) secret_refresh_failures: BTreeMap<String, u64>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        // The counts are cumulative from here: the OTLP push names this as
        // every series' start.
        let _ = started_unix_nano();
        Mutex::new(Registry::default())
    })
}

/// When this process began counting, in nanoseconds since the Unix epoch.
pub fn started_unix_nano() -> u64 {
    static STARTED: OnceLock<u64> = OnceLock::new();
    *STARTED.get_or_init(unix_nano_now)
}

/// Now, in nanoseconds since the Unix epoch.
pub fn unix_nano_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Everything counted so far, copied out of the lock.
pub(crate) fn snapshot() -> Registry {
    match registry().lock() {
        Ok(registry) => registry.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

/// Count one push to the OTLP collector that failed.
pub fn count_export_failure(signal: &str) {
    if let Ok(mut registry) = registry().lock() {
        *registry.export_failures.entry(signal.into()).or_default() += 1;
    }
}

/// Count spans that will never reach the collector, and why.
pub fn count_dropped_spans(reason: &str, spans: u64) {
    if spans == 0 {
        return;
    }
    if let Ok(mut registry) = registry().lock() {
        *registry.spans_dropped.entry(reason.into()).or_default() += spans;
    }
}

/// Start counting rotations and refresh failures of `variable`, at 0: a
/// series that appears at its first failure hides that failure from a rate.
pub fn register_secret_variable(variable: &str) {
    if let Ok(mut registry) = registry().lock() {
        registry
            .secret_rotations
            .entry(variable.into())
            .or_default();
        registry
            .secret_refresh_failures
            .entry(variable.into())
            .or_default();
    }
}

/// Count one secret reference read again whose value had changed.
pub fn count_secret_rotation(variable: &str) {
    if let Ok(mut registry) = registry().lock() {
        *registry
            .secret_rotations
            .entry(variable.into())
            .or_default() += 1;
    }
}

/// Count one secret reference that could not be read again.
pub fn count_secret_refresh_failure(variable: &str) {
    if let Ok(mut registry) = registry().lock() {
        *registry
            .secret_refresh_failures
            .entry(variable.into())
            .or_default() += 1;
    }
}

/// One call, as it is counted.
pub struct Observation<'a> {
    pub surface: &'a str,
    pub role: &'a str,
    pub status: &'a str,
    /// The engine's error code, for a call that was not answered.
    pub error_code: Option<&'a str>,
    /// The tool an MCP call named, when it is one the deployment has.
    pub tool: Option<&'a str>,
    pub elapsed: Duration,
}

/// Count one call.
pub fn observe(call: Observation<'_>) {
    let Ok(mut registry) = registry().lock() else {
        return;
    };
    *registry
        .requests
        .entry((call.surface.into(), call.role.into(), call.status.into()))
        .or_default() += 1;
    if call.status != "ok" {
        let code = call.error_code.unwrap_or("none");
        *registry
            .failures
            .entry((call.surface.into(), call.role.into(), code.into()))
            .or_default() += 1;
    }
    registry
        .durations
        .entry(call.surface.into())
        .or_default()
        .observe(call.elapsed.as_secs_f64());
    if call.surface == "mcp" {
        let tool = call.tool.unwrap_or("unknown");
        *registry
            .tools
            .entry((tool.into(), call.status.into()))
            .or_default() += 1;
    }
}

/// A label value as the exposition format quotes it.
fn label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Everything counted, in the Prometheus text exposition format.
pub fn render() -> String {
    let registry = match registry().lock() {
        Ok(registry) => registry,
        Err(poisoned) => poisoned.into_inner(),
    };
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# HELP donat_build_info The engine's version.\n# TYPE donat_build_info gauge\ndonat_build_info{{version=\"{}\"}} 1",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(
        out,
        "# HELP donat_requests_total Calls made into the engine, by surface, role and outcome.\n# TYPE donat_requests_total counter"
    );
    for ((surface, role, status), count) in &registry.requests {
        let _ = writeln!(
            out,
            "donat_requests_total{{surface=\"{}\",role=\"{}\",status=\"{}\"}} {count}",
            label(surface),
            label(role),
            label(status)
        );
    }
    let _ = writeln!(
        out,
        "# HELP donat_failed_requests_total Calls the engine refused or could not finish, by error code.\n# TYPE donat_failed_requests_total counter"
    );
    for ((surface, role, code), count) in &registry.failures {
        let _ = writeln!(
            out,
            "donat_failed_requests_total{{surface=\"{}\",role=\"{}\",error_code=\"{}\"}} {count}",
            label(surface),
            label(role),
            label(code)
        );
    }
    let _ = writeln!(
        out,
        "# HELP donat_request_duration_seconds How long a call took, from the moment it reached the engine to its answer.\n# TYPE donat_request_duration_seconds histogram"
    );
    for (surface, histogram) in &registry.durations {
        let surface = label(surface);
        let mut cumulative = 0;
        for (bound, count) in LATENCY_BUCKETS.iter().zip(histogram.counts) {
            cumulative += count;
            let _ = writeln!(
                out,
                "donat_request_duration_seconds_bucket{{surface=\"{surface}\",le=\"{bound}\"}} {cumulative}"
            );
        }
        let _ = writeln!(
            out,
            "donat_request_duration_seconds_bucket{{surface=\"{surface}\",le=\"+Inf\"}} {}\ndonat_request_duration_seconds_sum{{surface=\"{surface}\"}} {}\ndonat_request_duration_seconds_count{{surface=\"{surface}\"}} {}",
            histogram.count, histogram.sum, histogram.count
        );
    }
    let _ = writeln!(
        out,
        "# HELP donat_mcp_tool_calls_total MCP tool calls, by the tool named and outcome.\n# TYPE donat_mcp_tool_calls_total counter"
    );
    for ((tool, status), count) in &registry.tools {
        let _ = writeln!(
            out,
            "donat_mcp_tool_calls_total{{tool=\"{}\",status=\"{}\"}} {count}",
            label(tool),
            label(status)
        );
    }
    // The exporter's own counts, only once there is something to say: a
    // deployment that pushes nothing serves the text it always did.
    if !registry.export_failures.is_empty() {
        let _ = writeln!(
            out,
            "# HELP donat_otlp_export_failures_total Pushes to the OTLP collector that failed, by signal.\n# TYPE donat_otlp_export_failures_total counter"
        );
        for (signal, count) in &registry.export_failures {
            let _ = writeln!(
                out,
                "donat_otlp_export_failures_total{{signal=\"{}\"}} {count}",
                label(signal)
            );
        }
    }
    if !registry.spans_dropped.is_empty() {
        let _ = writeln!(
            out,
            "# HELP donat_otlp_spans_dropped_total Spans that never reached the OTLP collector, by reason.\n# TYPE donat_otlp_spans_dropped_total counter"
        );
        for (reason, count) in &registry.spans_dropped {
            let _ = writeln!(
                out,
                "donat_otlp_spans_dropped_total{{reason=\"{}\"}} {count}",
                label(reason)
            );
        }
    }
    // Secret references read again, only where the deployment re-reads them.
    if !registry.secret_rotations.is_empty() {
        let _ = writeln!(
            out,
            "# HELP donat_secret_rotations_total Secret references read again whose value had changed, by variable.\n# TYPE donat_secret_rotations_total counter"
        );
        for (variable, count) in &registry.secret_rotations {
            let _ = writeln!(
                out,
                "donat_secret_rotations_total{{variable=\"{}\"}} {count}",
                label(variable)
            );
        }
    }
    if !registry.secret_refresh_failures.is_empty() {
        let _ = writeln!(
            out,
            "# HELP donat_secret_refresh_failures_total Secret references that could not be read again, their last value kept, by variable.\n# TYPE donat_secret_refresh_failures_total counter"
        );
        for (variable, count) in &registry.secret_refresh_failures {
            let _ = writeln!(
                out,
                "donat_secret_refresh_failures_total{{variable=\"{}\"}} {count}",
                label(variable)
            );
        }
    }
    out
}

/// The port `/metrics` is served on, when the deployment asks for one.
pub fn metrics_port() -> Result<Option<u16>, String> {
    match std::env::var(METRICS_PORT_VARIABLE) {
        Err(_) => Ok(None),
        Ok(value) if value.trim().is_empty() => Ok(None),
        Ok(value) => value
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .map(Some)
            .ok_or_else(|| format!("{METRICS_PORT_VARIABLE} must be a port number, 1-65535")),
    }
}

/// The router of the metrics port: `GET /metrics` and nothing else.
pub fn router() -> axum::Router {
    axum::Router::new().route(
        "/metrics",
        axum::routing::get(|| async {
            (
                [(
                    axum::http::header::CONTENT_TYPE,
                    "text/plain; version=0.0.4; charset=utf-8",
                )],
                render(),
            )
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_counted_and_rendered_with_bounded_labels() {
        observe(Observation {
            surface: "mcp",
            role: "staff",
            status: "ok",
            error_code: None,
            tool: Some("catalogue_search"),
            elapsed: Duration::from_millis(30),
        });
        observe(Observation {
            surface: "mcp",
            role: "staff",
            status: "refused",
            error_code: Some("permission-error"),
            tool: None,
            elapsed: Duration::from_millis(2),
        });
        let text = render();
        assert!(
            text.contains("donat_requests_total{surface=\"mcp\",role=\"staff\",status=\"ok\"}"),
            "{text}"
        );
        assert!(text.contains("donat_failed_requests_total{surface=\"mcp\",role=\"staff\",error_code=\"permission-error\"}"));
        assert!(
            text.contains("donat_mcp_tool_calls_total{tool=\"catalogue_search\",status=\"ok\"}")
        );
        assert!(text.contains("donat_mcp_tool_calls_total{tool=\"unknown\",status=\"refused\"}"));
        assert!(
            text.contains("donat_request_duration_seconds_bucket{surface=\"mcp\",le=\"0.05\"}")
        );
        assert!(
            text.contains("donat_request_duration_seconds_bucket{surface=\"mcp\",le=\"+Inf\"}")
        );
        assert!(text.contains("# TYPE donat_request_duration_seconds histogram"));
    }

    #[test]
    fn secret_rotations_and_refresh_failures_are_rendered_by_variable_from_zero() {
        register_secret_variable("ROTATION_RENDER_TEST_KEY");
        let text = render();
        assert!(
            text.contains("# TYPE donat_secret_rotations_total counter"),
            "{text}"
        );
        assert!(
            text.contains("donat_secret_rotations_total{variable=\"ROTATION_RENDER_TEST_KEY\"} 0"),
            "{text}"
        );
        assert!(
            text.contains(
                "donat_secret_refresh_failures_total{variable=\"ROTATION_RENDER_TEST_KEY\"} 0"
            ),
            "{text}"
        );
        count_secret_rotation("ROTATION_RENDER_TEST_KEY");
        count_secret_refresh_failure("ROTATION_RENDER_TEST_KEY");
        count_secret_refresh_failure("ROTATION_RENDER_TEST_KEY");
        let text = render();
        assert!(
            text.contains("donat_secret_rotations_total{variable=\"ROTATION_RENDER_TEST_KEY\"} 1"),
            "{text}"
        );
        assert!(
            text.contains(
                "donat_secret_refresh_failures_total{variable=\"ROTATION_RENDER_TEST_KEY\"} 2"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_histogram_is_cumulative_when_rendered() {
        let mut histogram = Histogram::default();
        histogram.observe(0.004);
        histogram.observe(0.2);
        histogram.observe(500.0);
        assert_eq!(histogram.count, 3);
        assert_eq!(histogram.counts[0], 1);
        assert_eq!(
            histogram.counts.iter().sum::<u64>(),
            2,
            "500 s falls only in +Inf"
        );
    }

    #[test]
    fn a_label_value_is_quoted_as_the_format_requires() {
        assert_eq!(label("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }
}
