//! The OTLP/HTTP JSON encoding of what the engine counts and the spans it
//! records (ADR operations/013).
//!
//! The shapes are the protobuf messages of `opentelemetry-proto` in the
//! protobuf JSON mapping, with OTLP's two deviations: `traceId` and `spanId`
//! are hex rather than base64, and enum fields are integers. Every 64-bit
//! integer (`timeUnixNano`, `asInt`, `count`, `bucketCounts`) is a string, as
//! the mapping spells `fixed64`/`int64`.
//!
//! Metrics are **cumulative** from the moment the process began counting —
//! the same numbers `/metrics` serves, under the same names and labels — so a
//! collector that converts them to Prometheus series, and one that converts
//! cumulative to delta, both see what a scrape would have seen.

use serde_json::{Value as Json, json};

use super::trace::{SpanRecord, Value, hex};
use crate::telemetry::{Histogram, LATENCY_BUCKETS, Registry};

/// OTLP's `AGGREGATION_TEMPORALITY_CUMULATIVE`.
pub const CUMULATIVE: u8 = 2;

/// The instrumentation scope every metric and span is reported under.
pub const SCOPE_NAME: &str = "donat";

/// Who is reporting: OTLP's `Resource`.
#[derive(Debug, Clone)]
pub struct Resource {
    /// `service.name`: `DONAT_OTLP_SERVICE_NAME`, `donat` by default.
    pub service_name: String,
    /// `service.instance.id`: this process, so two replicas' cumulative
    /// series are never summed into one by the collector.
    pub instance_id: String,
}

impl Resource {
    fn to_json(&self) -> Json {
        json!({
            "attributes": [
                string_attribute("service.name", &self.service_name),
                string_attribute("service.version", env!("CARGO_PKG_VERSION")),
                string_attribute("service.instance.id", &self.instance_id),
            ]
        })
    }
}

fn scope() -> Json {
    json!({ "name": SCOPE_NAME, "version": env!("CARGO_PKG_VERSION") })
}

fn string_attribute(key: &str, value: &str) -> Json {
    json!({ "key": key, "value": { "stringValue": value } })
}

fn attribute(key: &str, value: &Value) -> Json {
    match value {
        Value::Str(text) => string_attribute(key, text),
        Value::Int(number) => json!({ "key": key, "value": { "intValue": number.to_string() } }),
    }
}

fn attributes(pairs: &[(&str, &str)]) -> Json {
    Json::Array(
        pairs
            .iter()
            .map(|(key, value)| string_attribute(key, value))
            .collect(),
    )
}

/// A cumulative, monotonic sum of integer data points.
fn counter<'a>(
    name: &str,
    description: &str,
    points: impl Iterator<Item = (Vec<(&'a str, &'a str)>, u64)>,
    start: &str,
    now: &str,
) -> Option<Json> {
    let data_points: Vec<Json> = points
        .map(|(labels, count)| {
            json!({
                "attributes": attributes(&labels),
                "startTimeUnixNano": start,
                "timeUnixNano": now,
                "asInt": count.to_string(),
            })
        })
        .collect();
    (!data_points.is_empty()).then(|| {
        json!({
            "name": name,
            "description": description,
            "unit": "1",
            "sum": {
                "aggregationTemporality": CUMULATIVE,
                "isMonotonic": true,
                "dataPoints": data_points,
            }
        })
    })
}

/// One histogram data point. OTLP's `bucketCounts` are per bucket, not
/// cumulative, and carry one more entry than `explicitBounds`: the last is
/// everything above the highest bound.
fn histogram_point(labels: &[(&str, &str)], histogram: &Histogram, start: &str, now: &str) -> Json {
    let in_bounds: u64 = histogram.counts.iter().sum();
    let mut buckets: Vec<Json> = histogram
        .counts
        .iter()
        .map(|count| Json::String(count.to_string()))
        .collect();
    buckets.push(Json::String(
        histogram.count.saturating_sub(in_bounds).to_string(),
    ));
    json!({
        "attributes": attributes(labels),
        "startTimeUnixNano": start,
        "timeUnixNano": now,
        "count": histogram.count.to_string(),
        "sum": histogram.sum,
        "bucketCounts": buckets,
        "explicitBounds": LATENCY_BUCKETS,
    })
}

/// An `ExportMetricsServiceRequest` of everything counted so far: the
/// families `/metrics` serves, under the same names and labels.
pub(crate) fn metrics_request(
    resource: &Resource,
    registry: &Registry,
    start_unix_nano: u64,
    now_unix_nano: u64,
) -> Json {
    let start = start_unix_nano.to_string();
    let now = now_unix_nano.to_string();
    let mut metrics = vec![json!({
        "name": "donat_build_info",
        "description": "The engine's version.",
        // No unit: a gauge of "1" is renamed `_ratio` by the collector's
        // Prometheus translation, and this is an info metric.
        "unit": "",
        "gauge": {
            "dataPoints": [{
                "attributes": attributes(&[("version", env!("CARGO_PKG_VERSION"))]),
                "timeUnixNano": now,
                "asInt": "1",
            }]
        }
    })];
    metrics.extend(counter(
        "donat_requests_total",
        "Calls made into the engine, by surface, role and outcome.",
        registry
            .requests
            .iter()
            .map(|((surface, role, status), count)| {
                (
                    vec![
                        ("surface", surface.as_str()),
                        ("role", role.as_str()),
                        ("status", status.as_str()),
                    ],
                    *count,
                )
            }),
        &start,
        &now,
    ));
    metrics.extend(counter(
        "donat_failed_requests_total",
        "Calls the engine refused or could not finish, by error code.",
        registry
            .failures
            .iter()
            .map(|((surface, role, code), count)| {
                (
                    vec![
                        ("surface", surface.as_str()),
                        ("role", role.as_str()),
                        ("error_code", code.as_str()),
                    ],
                    *count,
                )
            }),
        &start,
        &now,
    ));
    if !registry.durations.is_empty() {
        metrics.push(json!({
            "name": "donat_request_duration_seconds",
            "description": "How long a call took, from the moment it reached the engine to its answer.",
            "unit": "s",
            "histogram": {
                "aggregationTemporality": CUMULATIVE,
                "dataPoints": registry
                    .durations
                    .iter()
                    .map(|(surface, histogram)| {
                        histogram_point(&[("surface", surface.as_str())], histogram, &start, &now)
                    })
                    .collect::<Vec<_>>(),
            }
        }));
    }
    metrics.extend(counter(
        "donat_mcp_tool_calls_total",
        "MCP tool calls, by the tool named and outcome.",
        registry.tools.iter().map(|((tool, status), count)| {
            (
                vec![("tool", tool.as_str()), ("status", status.as_str())],
                *count,
            )
        }),
        &start,
        &now,
    ));
    metrics.extend(counter(
        "donat_otlp_export_failures_total",
        "Pushes to the OTLP collector that failed, by signal.",
        registry
            .export_failures
            .iter()
            .map(|(signal, count)| (vec![("signal", signal.as_str())], *count)),
        &start,
        &now,
    ));
    metrics.extend(counter(
        "donat_otlp_spans_dropped_total",
        "Spans that never reached the OTLP collector, by reason.",
        registry
            .spans_dropped
            .iter()
            .map(|(reason, count)| (vec![("reason", reason.as_str())], *count)),
        &start,
        &now,
    ));
    metrics.extend(counter(
        "donat_secret_rotations_total",
        "Secret references read again whose value had changed, by variable.",
        registry
            .secret_rotations
            .iter()
            .map(|(variable, count)| (vec![("variable", variable.as_str())], *count)),
        &start,
        &now,
    ));
    metrics.extend(counter(
        "donat_secret_refresh_failures_total",
        "Secret references that could not be read again, their last value kept, by variable.",
        registry
            .secret_refresh_failures
            .iter()
            .map(|(variable, count)| (vec![("variable", variable.as_str())], *count)),
        &start,
        &now,
    ));
    json!({
        "resourceMetrics": [{
            "resource": resource.to_json(),
            "scopeMetrics": [{
                "scope": scope(),
                "metrics": metrics,
            }]
        }]
    })
}

fn span_json(span: &SpanRecord) -> Json {
    let mut out = json!({
        "traceId": hex(&span.trace_id),
        "spanId": hex(&span.span_id),
        "name": span.name,
        "kind": span.kind as u8,
        "startTimeUnixNano": span.start_unix_nano.to_string(),
        "endTimeUnixNano": span.end_unix_nano.to_string(),
        "attributes": span
            .attributes
            .iter()
            .map(|(key, value)| attribute(key, value))
            .collect::<Vec<_>>(),
        // STATUS_CODE_ERROR is 2; UNSET (0) is what a span that did not fail
        // reports, as the conventions ask of instrumentation.
        "status": { "code": if span.error { 2 } else { 0 } },
    });
    if let Some(parent) = span.parent_span_id {
        out["parentSpanId"] = Json::String(hex(&parent));
    }
    out
}

/// An `ExportTraceServiceRequest` of `spans`.
pub fn traces_request(resource: &Resource, spans: &[SpanRecord]) -> Json {
    json!({
        "resourceSpans": [{
            "resource": resource.to_json(),
            "scopeSpans": [{
                "scope": scope(),
                "spans": spans.iter().map(span_json).collect::<Vec<_>>(),
            }]
        }]
    })
}

#[cfg(test)]
mod tests {
    use super::super::trace::SpanKind;
    use super::*;

    fn resource() -> Resource {
        Resource {
            service_name: "donat".to_string(),
            instance_id: "replica-1".to_string(),
        }
    }

    fn registry() -> Registry {
        let mut registry = Registry::default();
        registry
            .requests
            .insert(("graphql".into(), "user".into(), "ok".into()), 3);
        registry.failures.insert(
            ("graphql".into(), "user".into(), "permission-error".into()),
            1,
        );
        let mut histogram = Histogram::default();
        histogram.counts[0] = 2; // <= 5 ms
        histogram.counts[4] = 1; // <= 100 ms
        histogram.count = 4; // one above 120 s
        histogram.sum = 130.5;
        registry.durations.insert("graphql".into(), histogram);
        registry
            .tools
            .insert(("list_tables".into(), "ok".into()), 2);
        registry
    }

    fn metric<'a>(body: &'a Json, name: &str) -> &'a Json {
        body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|metric| metric["name"] == name)
            .unwrap_or_else(|| panic!("no metric {name} in {body:#}"))
    }

    #[test]
    fn metrics_are_resource_and_scope_metrics_with_the_service_named() {
        let body = metrics_request(&resource(), &registry(), 1_000, 2_000);
        let resource = &body["resourceMetrics"][0]["resource"]["attributes"];
        assert_eq!(
            resource[0],
            json!({ "key": "service.name", "value": { "stringValue": "donat" } })
        );
        assert_eq!(resource[2]["key"], "service.instance.id");
        assert_eq!(
            body["resourceMetrics"][0]["scopeMetrics"][0]["scope"]["name"],
            "donat"
        );
    }

    #[test]
    fn a_counter_is_a_cumulative_monotonic_sum_with_string_times() {
        let body = metrics_request(&resource(), &registry(), 1_000, 2_000);
        let requests = metric(&body, "donat_requests_total");
        assert_eq!(requests["unit"], "1");
        assert_eq!(requests["sum"]["aggregationTemporality"], 2);
        assert_eq!(requests["sum"]["isMonotonic"], true);
        assert_eq!(
            requests["sum"]["dataPoints"][0],
            json!({
                "attributes": [
                    { "key": "surface", "value": { "stringValue": "graphql" } },
                    { "key": "role", "value": { "stringValue": "user" } },
                    { "key": "status", "value": { "stringValue": "ok" } },
                ],
                "startTimeUnixNano": "1000",
                "timeUnixNano": "2000",
                "asInt": "3",
            })
        );
        let failures = metric(&body, "donat_failed_requests_total");
        assert_eq!(
            failures["sum"]["dataPoints"][0]["attributes"][2]["value"]["stringValue"],
            "permission-error"
        );
        let tools = metric(&body, "donat_mcp_tool_calls_total");
        assert_eq!(tools["sum"]["dataPoints"][0]["asInt"], "2");
        let build = metric(&body, "donat_build_info");
        assert_eq!(build["gauge"]["dataPoints"][0]["asInt"], "1");
        assert_eq!(build["unit"], "", "a gauge of unit 1 becomes `_ratio`");
    }

    #[test]
    fn a_histogram_has_per_bucket_counts_and_one_more_than_its_bounds() {
        let body = metrics_request(&resource(), &registry(), 1_000, 2_000);
        let duration = metric(&body, "donat_request_duration_seconds");
        assert_eq!(duration["unit"], "s");
        assert_eq!(duration["histogram"]["aggregationTemporality"], 2);
        let point = &duration["histogram"]["dataPoints"][0];
        let bounds = point["explicitBounds"].as_array().unwrap();
        let buckets = point["bucketCounts"].as_array().unwrap();
        assert_eq!(bounds.len(), LATENCY_BUCKETS.len());
        assert_eq!(buckets.len(), bounds.len() + 1);
        assert_eq!(bounds[0], 0.005);
        assert_eq!(buckets[0], "2");
        assert_eq!(buckets[4], "1");
        assert_eq!(buckets[bounds.len()], "1", "the one above 120 s");
        assert_eq!(point["count"], "4");
        assert_eq!(point["sum"], 130.5);
        assert_eq!(point["startTimeUnixNano"], "1000");
        // The per-bucket counts add up to the count.
        let total: u64 = buckets
            .iter()
            .map(|count| count.as_str().unwrap().parse::<u64>().unwrap())
            .sum();
        assert_eq!(total, 4);
    }

    #[test]
    fn secret_rotations_and_refresh_failures_are_counters_by_variable() {
        let mut registry = Registry::default();
        registry.secret_rotations.insert("JIRA_MCP_TOKEN".into(), 2);
        registry
            .secret_refresh_failures
            .insert("JIRA_MCP_TOKEN".into(), 0);
        let body = metrics_request(&resource(), &registry, 1, 2);
        for (name, count) in [
            ("donat_secret_rotations_total", "2"),
            ("donat_secret_refresh_failures_total", "0"),
        ] {
            let family = metric(&body, name);
            assert_eq!(family["sum"]["isMonotonic"], true, "{name}");
            let point = &family["sum"]["dataPoints"][0];
            assert_eq!(point["asInt"], count, "{name}");
            assert_eq!(point["attributes"][0]["key"], "variable", "{name}");
            assert_eq!(
                point["attributes"][0]["value"]["stringValue"], "JIRA_MCP_TOKEN",
                "{name}"
            );
        }
    }

    #[test]
    fn a_family_with_nothing_counted_is_left_out() {
        let body = metrics_request(&resource(), &Registry::default(), 1, 2);
        let names: Vec<&str> = body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|metric| metric["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["donat_build_info"]);
    }

    #[test]
    fn a_span_has_hex_ids_integer_enums_and_string_times() {
        let spans = [
            SpanRecord {
                trace_id: [0x4b; 16],
                span_id: [0x01; 8],
                parent_span_id: Some([0x0a; 8]),
                name: "POST /v1/graphql".into(),
                kind: SpanKind::Server,
                start_unix_nano: 1_700_000_000_000_000_000,
                end_unix_nano: 1_700_000_000_250_000_000,
                attributes: vec![
                    ("http.request.method", Value::Str("POST".into())),
                    ("http.response.status_code", Value::Int(200)),
                ],
                error: false,
            },
            SpanRecord {
                trace_id: [0x4b; 16],
                span_id: [0x02; 8],
                parent_span_id: None,
                name: "db.query".into(),
                kind: SpanKind::Client,
                start_unix_nano: 5,
                end_unix_nano: 6,
                attributes: vec![],
                error: true,
            },
        ];
        let body = traces_request(&resource(), &spans);
        let scope = &body["resourceSpans"][0]["scopeSpans"][0];
        assert_eq!(scope["scope"]["name"], "donat");
        assert_eq!(
            scope["spans"][0],
            json!({
                "traceId": "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b",
                "spanId": "0101010101010101",
                "parentSpanId": "0a0a0a0a0a0a0a0a",
                "name": "POST /v1/graphql",
                "kind": 2,
                "startTimeUnixNano": "1700000000000000000",
                "endTimeUnixNano": "1700000000250000000",
                "attributes": [
                    { "key": "http.request.method", "value": { "stringValue": "POST" } },
                    { "key": "http.response.status_code", "value": { "intValue": "200" } },
                ],
                "status": { "code": 0 },
            })
        );
        assert_eq!(scope["spans"][1]["kind"], 3);
        assert_eq!(scope["spans"][1]["status"]["code"], 2);
        assert!(scope["spans"][1].get("parentSpanId").is_none());
        assert_eq!(
            body["resourceSpans"][0]["resource"]["attributes"][0]["value"]["stringValue"],
            "donat"
        );
    }
}
