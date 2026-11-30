//! Metrics and spans pushed to an OpenTelemetry collector over OTLP/HTTP JSON
//! (`DONAT_OTLP_ENDPOINT`, ADR operations/013).
//!
//! The collector is a recording stub: every push the engine makes is kept
//! with its path, headers and JSON body. The cases wait on the push itself —
//! the stub wakes the test on each delivery, and a deadline bounds a push that
//! never comes — or on the engine's exit, never on a clock.

use std::process::Command;
use std::time::Duration;

use donat_conformance::cron_webhook::{self, Received};
use donat_conformance::{Suite, engine_binary};
use serde_json::{Value as Json, json};

const TRACE_ID: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
const CALLER_SPAN: &str = "00f067aa0ba902b7";
/// Words a span or a metric must never carry: the query's text and name, a
/// variable's value, the bearer token, a session claim other than the role,
/// and an id in a raw path.
const QUERY_NAME: &str = "OtlpMarkerQuery";
const VARIABLE: &str = "variable-marker-5521";
const TOKEN: &str = "token-marker-secret-9f1c";
const CLAIM: &str = "claim-marker-user-77";
const PATH_ID: &str = "path-marker-4410";
/// A caller's trace that is not sampled (flags `00`): nothing of it may be
/// recorded.
const UNSAMPLED_TRACE: &str = "0af7651916cd43dd8448eb211c80319c";

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|addr| addr.port())
        .expect("a free port")
}

/// How long a push may take to arrive: a tick is one second.
const WITHIN: Duration = Duration::from_secs(30);

fn pushes<'a>(received: &'a [Received], path: &'a str) -> impl Iterator<Item = &'a Received> {
    received.iter().filter(move |push| push.path == path)
}

/// Every span among `received`.
fn spans(received: &[Received]) -> Vec<Json> {
    pushes(received, "/v1/traces")
        .flat_map(|push| {
            push.body["resourceSpans"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .flat_map(|resource| {
            resource["scopeSpans"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .flat_map(|scope| scope["spans"].as_array().cloned().unwrap_or_default())
        .collect()
}

fn attribute<'a>(span: &'a Json, key: &str) -> Option<&'a Json> {
    span["attributes"]
        .as_array()?
        .iter()
        .find(|attribute| attribute["key"] == key)
        .map(|attribute| &attribute["value"])
}

/// The latest metrics push among `received`, and its metric `name`.
fn latest_points(received: &[Received], name: &str) -> Option<(Json, Json)> {
    let push = pushes(received, "/v1/metrics").last()?;
    let metric = push.body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
        .as_array()?
        .iter()
        .find(|metric| metric["name"] == name)?
        .clone();
    Some((push.body.clone(), metric))
}

fn point_with<'a>(points: &'a Json, labels: &[(&str, &str)]) -> Option<&'a Json> {
    points.as_array()?.iter().find(|point| {
        labels.iter().all(|(key, value)| {
            attribute(point, key).and_then(|v| v["stringValue"].as_str()) == Some(value)
        })
    })
}

fn graphql(s: &donat_conformance::Running, extra: &[(&str, &str)]) -> (u16, Json) {
    let mut headers = vec![
        ("X-Donat-Role".to_string(), "user".to_string()),
        ("X-Donat-User-Id".to_string(), CLAIM.to_string()),
        ("Authorization".to_string(), format!("Bearer {TOKEN}")),
    ];
    headers.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    s.post(
        "/v1/graphql",
        &json!({
            "query": format!("query {QUERY_NAME}($name: String!) {{ pet(where: {{name: {{_eq: $name}}}}) {{ id name }} }}"),
            "variables": { "name": VARIABLE },
            "operationName": QUERY_NAME,
        }),
        &headers,
    )
}

#[test]
fn metrics_and_request_spans_reach_the_collector() {
    let collector = cron_webhook::spawn();
    let s = Suite::new("otlp_export")
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        .env("DONAT_OTLP_INTERVAL_SECONDS", "1")
        .env("DONAT_OTLP_SERVICE_NAME", "donat-conformance")
        .env(
            "DONAT_OTLP_HEADERS",
            "authorization=Bearer collector-key,x-scope=conformance",
        )
        .start();
    s.setup_v1q("mcp/setup.yaml");

    // A caller's trace continues through the engine.
    let traceparent = format!("00-{TRACE_ID}-{CALLER_SPAN}-01");
    let (status, body) = graphql(&s, &[("traceparent", &traceparent)]);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({ "data": { "pet": [] } }));
    // One without a caller's trace starts its own.
    let (status, _) = graphql(&s, &[]);
    assert_eq!(status, 200);
    // A caller that is not sampling: the engine records nothing of it.
    let (status, _) = graphql(
        &s,
        &[(
            "traceparent",
            &format!("00-{UNSAMPLED_TRACE}-b7ad6b7169203331-00"),
        )],
    );
    assert_eq!(status, 200);
    // Paths no route matches, as anybody can send without signing in: not
    // traced, so they take no room in the queue.
    for n in 0..50 {
        let _ = s.request_url_with_headers("GET", &format!("/no/such/path-{n}"), b"", &[]);
    }
    // A templated route: the span names the template, never the id.
    let _ = s.request_url_with_headers(
        "GET",
        &format!("/api/rest/pets/{PATH_ID}"),
        b"",
        &[("X-Donat-Role", "user")],
    );

    // The server span of the traced request, and its statement.
    let (server, statement) =
        collector.wait_until("the traced request's spans", WITHIN, |received| {
            let spans = spans(received);
            let server = spans
                .iter()
                .find(|span| span["traceId"] == TRACE_ID && span["kind"] == 2)?
                .clone();
            let statement = spans
                .iter()
                .find(|span| span["parentSpanId"] == server["spanId"])?
                .clone();
            Some((server, statement))
        });
    assert_eq!(server["name"], "POST /v1/graphql");
    assert_eq!(server["parentSpanId"], CALLER_SPAN);
    assert_eq!(server["spanId"].as_str().unwrap().len(), 16);
    assert!(server["startTimeUnixNano"].is_string());
    assert!(server["endTimeUnixNano"].is_string());
    assert_eq!(server["status"], json!({ "code": 0 }));
    assert_eq!(
        attribute(&server, "http.request.method"),
        Some(&json!({ "stringValue": "POST" }))
    );
    assert_eq!(
        attribute(&server, "http.route"),
        Some(&json!({ "stringValue": "/v1/graphql" }))
    );
    assert_eq!(
        attribute(&server, "http.response.status_code"),
        Some(&json!({ "intValue": "200" }))
    );
    assert_eq!(
        attribute(&server, "donat.role"),
        Some(&json!({ "stringValue": "user" }))
    );
    assert_eq!(
        attribute(&server, "donat.surface"),
        Some(&json!({ "stringValue": "graphql" }))
    );
    assert_eq!(statement["name"], "db.query");
    assert_eq!(statement["traceId"], TRACE_ID);
    assert_eq!(statement["kind"], 3);
    assert_eq!(
        attribute(&statement, "db.system.name"),
        Some(&json!({ "stringValue": "postgresql" }))
    );

    // The untraced request got a trace of its own, and the REST call its
    // template.
    let all = collector.wait_until("the REST call's span", WITHIN, |received| {
        let spans = spans(received);
        spans
            .iter()
            .any(|span| span["name"] == "GET /api/rest/{*path}")
            .then_some(spans)
    });
    assert!(
        all.iter().any(|span| span["name"] == "POST /v1/graphql"
            && span["traceId"] != TRACE_ID
            && span.get("parentSpanId").is_none()),
        "{all:#?}"
    );
    assert!(
        all.iter().all(|span| span["traceId"] != UNSAMPLED_TRACE),
        "an unsampled caller's request was recorded: {all:#?}"
    );
    // Every server span names a route: the unmatched paths are not there.
    for span in all.iter().filter(|span| span["kind"] == 2) {
        assert!(attribute(span, "http.route").is_some(), "{span:#}");
    }

    // The metrics: the families `/metrics` serves, cumulative.
    let (metrics_body, requests) =
        collector.wait_until("both GraphQL calls counted in a push", WITHIN, |received| {
            let (body, metric) = latest_points(received, "donat_requests_total")?;
            let point = point_with(
                &metric["sum"]["dataPoints"],
                &[("surface", "graphql"), ("role", "user"), ("status", "ok")],
            )?;
            let count: u64 = point["asInt"].as_str()?.parse().ok()?;
            (count >= 2).then_some((body, metric))
        });
    assert_eq!(requests["sum"]["aggregationTemporality"], 2);
    assert_eq!(requests["sum"]["isMonotonic"], true);
    let point = &requests["sum"]["dataPoints"][0];
    assert!(point["startTimeUnixNano"].is_string());
    assert!(point["timeUnixNano"].is_string());
    let resource = &metrics_body["resourceMetrics"][0]["resource"];
    assert_eq!(
        attribute(resource, "service.name"),
        Some(&json!({ "stringValue": "donat-conformance" }))
    );
    // Cumulative from one start: two pushes name the same one.
    let starts = collector.wait_until(
        "two pushes counting the GraphQL calls",
        WITHIN,
        |received| {
            let starts: Vec<String> = pushes(received, "/v1/metrics")
                .filter_map(|push| {
                    let metric = push.body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
                        .as_array()?
                        .iter()
                        .find(|metric| metric["name"] == "donat_requests_total")?
                        .clone();
                    Some(
                        metric["sum"]["dataPoints"][0]["startTimeUnixNano"]
                            .as_str()?
                            .to_string(),
                    )
                })
                .collect();
            (starts.len() >= 2).then_some(starts)
        },
    );
    assert!(
        starts.windows(2).all(|pair| pair[0] == pair[1]),
        "{starts:?}"
    );
    let received = collector.received();
    let (_, duration) = latest_points(&received, "donat_request_duration_seconds").unwrap();
    let histogram = point_with(
        &duration["histogram"]["dataPoints"],
        &[("surface", "graphql")],
    )
    .expect("a graphql duration point");
    assert_eq!(
        histogram["bucketCounts"].as_array().unwrap().len(),
        histogram["explicitBounds"].as_array().unwrap().len() + 1
    );
    assert!(latest_points(&received, "donat_build_info").is_some());

    // Every push carried the configured headers, as JSON.
    for push in collector.received() {
        assert_eq!(push.method, "POST");
        let header = |name: &str| {
            push.headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(header("authorization"), Some("Bearer collector-key"));
        assert_eq!(header("x-scope"), Some("conformance"));
        assert_eq!(header("content-type"), Some("application/json"));
    }

    // Nothing went over the queue's bound.
    assert!(
        latest_points(&received, "donat_otlp_spans_dropped_total").is_none(),
        "spans were dropped"
    );

    // Nothing a caller sent is in what was pushed.
    let everything = serde_json::to_string(
        &collector
            .received()
            .iter()
            .map(|push| push.body.clone())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    // The orchestrator's probes are not traced (the harness polls /healthz
    // until the engine is up).
    assert!(
        !everything.contains("/healthz") && !everything.contains("/readyz"),
        "{everything}"
    );
    for word in [QUERY_NAME, VARIABLE, TOKEN, CLAIM, PATH_ID, "pet(where"] {
        assert!(
            !everything.contains(word),
            "{word} was pushed:\n{everything}"
        );
    }
}

/// A collector that breaks every exchange: each push fails, is counted where
/// the operator looks, and no request notices.
#[test]
fn a_collector_that_fails_every_push_fails_no_request() {
    let collector = cron_webhook::spawn_dropping();
    let metrics_port = free_port();
    let s = Suite::new("otlp_export_broken")
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        .env("DONAT_OTLP_INTERVAL_SECONDS", "1")
        .env("DONAT_METRICS_PORT", &metrics_port.to_string())
        .start();
    s.setup_v1q("mcp/setup.yaml");
    let (status, body) = graphql(&s, &[]);
    assert_eq!(status, 200, "{body}");

    // A push carries the counts as they stood: once one says the pushes
    // before it failed, the failures are counted.
    let counted = |received: &[Received], name: &str, label: (&str, &str)| {
        let (_, metric) = latest_points(received, name)?;
        point_with(&metric["sum"]["dataPoints"], &[label]).cloned()
    };
    collector.wait_until("a push that reports failed pushes", WITHIN, |received| {
        let metrics = counted(
            received,
            "donat_otlp_export_failures_total",
            ("signal", "metrics"),
        )?;
        let traces = counted(
            received,
            "donat_otlp_export_failures_total",
            ("signal", "traces"),
        )?;
        let dropped = counted(
            received,
            "donat_otlp_spans_dropped_total",
            ("reason", "export_failed"),
        )?;
        Some((metrics, traces, dropped))
    });
    let text = reqwest::blocking::get(format!("http://127.0.0.1:{metrics_port}/metrics"))
        .expect("scrape")
        .text()
        .expect("text");
    assert!(
        text.contains("donat_otlp_export_failures_total{signal=\"metrics\"}"),
        "{text}"
    );
    assert!(
        text.contains("donat_otlp_spans_dropped_total{reason=\"export_failed\"}"),
        "{text}"
    );
    // And the engine still answers.
    let (status, body) = graphql(&s, &[]);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({ "data": { "pet": [] } }));
}

/// A collector nobody runs: requests are answered, and a stop is not held up
/// by the last push failing.
#[test]
fn a_collector_that_is_down_fails_no_request_and_holds_up_no_stop() {
    let s = Suite::new("otlp_export_down")
        // Nothing listens there: port 1 is privileged and refuses at once.
        .env("DONAT_OTLP_ENDPOINT", "http://127.0.0.1:1")
        .env("DONAT_OTLP_INTERVAL_SECONDS", "1")
        .env("DONAT_SHUTDOWN_READINESS_DELAY_SECONDS", "0")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    for _ in 0..3 {
        let (status, body) = graphql(&s, &[]);
        assert_eq!(status, 200, "{body}");
        assert_eq!(body, json!({ "data": { "pet": [] } }));
    }
    let exit = s.stop_engine(Duration::from_secs(60));
    assert!(exit.success(), "{exit:?}");
}

/// A collector that accepts and never answers: the last push has less than
/// the drain's grace, so the stop is shorter than the grace and the drain
/// still finishes.
#[test]
fn a_collector_that_never_answers_costs_a_stop_less_than_its_grace() {
    let collector = cron_webhook::spawn_silent();
    let s = Suite::new("otlp_export_silent")
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        .env("DONAT_OTLP_INTERVAL_SECONDS", "3600")
        .env("DONAT_SHUTDOWN_READINESS_DELAY_SECONDS", "0")
        .env("DONAT_SHUTDOWN_GRACE_SECONDS", "8")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    let (status, body) = graphql(&s, &[]);
    assert_eq!(status, 200, "{body}");

    let began = std::time::Instant::now();
    let exit = s.stop_engine(Duration::from_secs(60));
    let took = began.elapsed();
    assert!(exit.success(), "{exit:?}");
    assert!(
        took < Duration::from_secs(8),
        "the stop took {took:?}, the whole grace"
    );
    // The last push reached the collector, which never answered it.
    assert!(
        collector.count_for("/v1/metrics") >= 1,
        "the last push was not attempted"
    );
    // The harness names the log after the start attempt that ran: the
    // newest one is this engine's.
    let logs =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/conformance-logs");
    let newest = std::fs::read_dir(&logs)
        .expect("the conformance logs")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("otlp_export_silent.")
        })
        .max_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok())
        .expect("the engine's log");
    let log = std::fs::read_to_string(newest.path()).expect("the engine's log");
    assert!(
        log.contains("did not finish within its share of the drain"),
        "{log}"
    );
    assert!(log.contains("drained"), "{log}");
    assert!(!log.contains("the drain did not finish"), "{log}");
}

#[test]
fn the_last_batch_is_sent_when_the_engine_stops() {
    let collector = cron_webhook::spawn();
    let s = Suite::new("otlp_export_stop")
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        // No tick will come: only the stop sends.
        .env("DONAT_OTLP_INTERVAL_SECONDS", "3600")
        .env("DONAT_SHUTDOWN_READINESS_DELAY_SECONDS", "0")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    let (status, _) = graphql(&s, &[]);
    assert_eq!(status, 200);
    assert_eq!(
        collector.count_for("/v1/metrics"),
        0,
        "no metrics are pushed before the interval"
    );

    let exit = s.stop_engine(Duration::from_secs(60));
    assert!(exit.success(), "{exit:?}");
    // The stop waited for the push; it is already here.
    let received = collector.received();
    let spans = spans(&received);
    assert!(
        spans.iter().any(|span| span["name"] == "POST /v1/graphql"),
        "{spans:#?}"
    );
    let (_, requests) = latest_points(&received, "donat_requests_total").expect("a metrics push");
    assert!(
        point_with(
            &requests["sum"]["dataPoints"],
            &[("surface", "graphql"), ("role", "user"), ("status", "ok")]
        )
        .is_some(),
        "{requests:#}"
    );
}

/// `donat validate`, and `serve` itself, refuse an address that is not a
/// collector's, with a sentence.
#[test]
fn a_malformed_endpoint_is_refused_by_validate_and_by_the_boot() {
    let s = Suite::new("otlp_export_validate").start();
    s.setup_v1q("mcp/setup.yaml");
    // The engine has run once against this database and metadata.
    let (status, _) = graphql(&s, &[]);
    assert_eq!(status, 200);

    let validate = |endpoint: &str| {
        let output = Command::new(engine_binary())
            .args(["validate", "--metadata-dir"])
            .arg(s.metadata_dir())
            .env("DONAT_DATABASE_URL", s.db_url())
            .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
            .env("DONAT_OTLP_ENDPOINT", endpoint)
            .output()
            .expect("run donat validate");
        let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
        said.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.success(), said)
    };
    let (ok, said) = validate("http://otel-collector:4318/v1/traces");
    assert!(!ok, "{said}");
    assert!(
        said.contains("DONAT_OTLP_ENDPOINT names the collector's address without a path"),
        "{said}"
    );
    let (ok, said) = validate("otel-collector:4318");
    assert!(!ok, "{said}");
    assert!(
        said.contains("DONAT_OTLP_ENDPOINT must be an http:// or https:// address"),
        "{said}"
    );
    let (ok, said) = validate("http://otel-collector:4318");
    assert!(ok, "{said}");
    // Propagation is switched by `true` or `false`, and by nothing else.
    let propagate = |value: &str| {
        let output = Command::new(engine_binary())
            .args(["validate", "--metadata-dir"])
            .arg(s.metadata_dir())
            .env("DONAT_DATABASE_URL", s.db_url())
            .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
            .env("DONAT_OTLP_ENDPOINT", "http://otel-collector:4318")
            .env("DONAT_OTLP_PROPAGATE", value)
            .output()
            .expect("run donat validate");
        let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
        said.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.success(), said)
    };
    let (ok, said) = propagate("off");
    assert!(!ok, "{said}");
    assert!(
        said.contains("DONAT_OTLP_PROPAGATE must be true or false"),
        "{said}"
    );
    let (ok, said) = propagate("false");
    assert!(ok, "{said}");

    // The boot refuses before it reads anything else.
    let output = Command::new(engine_binary())
        .arg("--port")
        .arg(free_port().to_string())
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .env("DONAT_OTLP_ENDPOINT", "grpc://otel-collector:4317")
        .output()
        .expect("run donat");
    let said = String::from_utf8_lossy(&output.stderr).into_owned()
        + &String::from_utf8_lossy(&output.stdout);
    assert!(!output.status.success(), "{said}");
    assert!(
        said.contains("DONAT_OTLP_ENDPOINT must be an http:// or https:// address"),
        "{said}"
    );
}

/// An outbound call made inside a request — here an action's handler — is a
/// client span under that request's span, naming the host and never what was
/// sent.
#[test]
fn an_action_call_is_a_client_span_of_its_request() {
    let collector = cron_webhook::spawn();
    let s = Suite::new("otlp_export_action")
        .request_header("X-Donat-Role", "tester")
        .with_action_webhook()
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        .env("DONAT_OTLP_INTERVAL_SECONDS", "1")
        .start();
    s.setup_v1q("queries/actions/sync/schema_setup.yaml");
    s.post(
        "/v1/query",
        &json!({
            "type": "create_action_permission",
            "args": { "action": "mirror", "role": "tester" }
        }),
        &[],
    );
    let (status, body) = s.post(
        "/v1/graphql",
        &json!({
            "query": "mutation ($id: ID, $name: String) { mirror(arg: {id: $id, name: $name}) { id name } }",
            "variables": { "id": "some-id", "name": VARIABLE },
        }),
        &[(
            "traceparent".to_string(),
            format!("00-{TRACE_ID}-{CALLER_SPAN}-01"),
        )],
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["mirror"]["name"], VARIABLE, "{body}");

    let (server, call) = collector.wait_until("the action's client span", WITHIN, |received| {
        let spans = spans(received);
        let server = spans
            .iter()
            .find(|span| span["traceId"] == TRACE_ID && span["kind"] == 2)?
            .clone();
        let call = spans
            .iter()
            .find(|span| {
                span["parentSpanId"] == server["spanId"]
                    && attribute(span, "donat.outbound")
                        == Some(&json!({ "stringValue": "action" }))
            })?
            .clone();
        Some((server, call))
    });
    assert_eq!(server["name"], "POST /v1/graphql");
    assert_eq!(call["name"], "POST");
    assert_eq!(call["kind"], 3);
    assert_eq!(call["traceId"], TRACE_ID);
    assert_eq!(
        attribute(&call, "server.address"),
        Some(&json!({ "stringValue": "127.0.0.1" }))
    );
    assert_eq!(
        attribute(&call, "http.response.status_code"),
        Some(&json!({ "intValue": "200" }))
    );
    let everything = serde_json::to_string(
        &collector
            .received()
            .iter()
            .map(|push| push.body.clone())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert!(!everything.contains(VARIABLE), "{everything}");
    assert!(!everything.contains("mirror"), "{everything}");
}

/// A `request_transform.url` built from a session variable: the span names
/// the host of the handler as declared, never the URL the transform built,
/// so a tenant or user id cannot reach the collector.
#[test]
fn an_action_url_built_from_the_session_is_not_in_its_span() {
    let collector = cron_webhook::spawn();
    let s = Suite::new("otlp_export_action_url")
        .request_header("X-Donat-Role", "tester")
        .with_action_webhook()
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        .env("DONAT_OTLP_INTERVAL_SECONDS", "1")
        .start();
    s.setup_v1q("queries/actions/sync/schema_setup.yaml");
    for doc in [
        json!({
            "type": "update_action",
            "args": {
                "name": "mirror",
                "definition": {
                    "kind": "synchronous",
                    "arguments": [{ "name": "arg", "type": "InObject!" }],
                    "output_type": "OutObject",
                    "handler": "{{ACTION_WEBHOOK_HANDLER}}/mirror-action",
                    "request_transform": {
                        "version": 2,
                        "template_engine": "Kriti",
                        // `.invalid` never resolves: the call fails, and its
                        // span is recorded all the same.
                        "url": "http://{{$session_variables['x-donat-user-id']}}.invalid/mirror-action"
                    }
                }
            }
        }),
        json!({
            "type": "create_action_permission",
            "args": { "action": "mirror", "role": "tester" }
        }),
    ] {
        s.post("/v1/query", &doc, &[]);
    }
    let (status, body) = s.post(
        "/v1/graphql",
        &json!({
            "query": "mutation ($id: ID, $name: String) { mirror(arg: {id: $id, name: $name}) { id name } }",
            "variables": { "id": "some-id", "name": "Alice" },
        }),
        &[
            ("X-Donat-User-Id".to_string(), CLAIM.to_string()),
            (
                "traceparent".to_string(),
                format!("00-{TRACE_ID}-{CALLER_SPAN}-01"),
            ),
        ],
    );
    assert_eq!(status, 200, "{body}");
    assert!(
        body.get("errors").is_some(),
        "the call cannot reach a .invalid host: {body}"
    );

    let call = collector.wait_until("the action's client span", WITHIN, |received| {
        spans(received).into_iter().find(|span| {
            span["traceId"] == TRACE_ID
                && attribute(span, "donat.outbound") == Some(&json!({ "stringValue": "action" }))
        })
    });
    assert_eq!(
        attribute(&call, "server.address"),
        Some(&json!({ "stringValue": "127.0.0.1" })),
        "{call:#}"
    );
    assert_eq!(call["status"], json!({ "code": 2 }), "{call:#}");
    let everything = serde_json::to_string(
        &collector
            .received()
            .iter()
            .map(|push| push.body.clone())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert!(
        !everything.contains(CLAIM),
        "the session value was pushed: {everything}"
    );
    assert!(!everything.contains(".invalid"), "{everything}");
}

/// An engine serving the `mirror_headers` action, whose handler answers with
/// the headers it received, to the role `tester`.
fn mirror_headers_suite(name: &str, env: &[(&str, &str)]) -> donat_conformance::Running {
    let mut suite = Suite::new(name)
        .request_header("X-Donat-Role", "tester")
        .with_action_webhook();
    for (key, value) in env {
        suite = suite.env(key, value);
    }
    let s = suite.start();
    s.setup_v1q("queries/actions/sync/schema_setup.yaml");
    s.post(
        "/v1/query",
        &json!({
            "type": "create_action_permission",
            "args": { "action": "mirror_headers", "role": "tester" }
        }),
        &[],
    );
    s
}

/// What the handler received, as `(name, value)` with lower-cased names.
fn mirrored(s: &donat_conformance::Running, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let headers: Vec<(String, String)> = extra
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let (status, body) = s.post(
        "/v1/graphql",
        &json!({ "query": "{ mirror_headers { headers { name value } } }" }),
        &headers,
    );
    assert_eq!(status, 200, "{body}");
    body["data"]["mirror_headers"]["headers"]
        .as_array()
        .unwrap_or_else(|| panic!("the handler's headers: {body}"))
        .iter()
        .map(|header| {
            (
                header["name"].as_str().unwrap().to_string(),
                header["value"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn named<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .collect()
}

/// A caller's trace context, in full: the `traceparent` the engine continues,
/// and a `tracestate` and `baggage` it never passes on.
fn callers_context() -> Vec<(&'static str, String)> {
    vec![
        ("traceparent", format!("00-{TRACE_ID}-{CALLER_SPAN}-01")),
        ("tracestate", "vendor=state-marker-31".to_string()),
        ("baggage", "user=baggage-marker-62".to_string()),
    ]
}

fn as_pairs<'a>(context: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    context.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

/// The handler an action calls inside a traced request is told of the call's
/// client span — the one the collector receives — and of nothing else the
/// caller sent. A caller that is not sampling has nothing recorded, so nothing
/// is sent; a `traceparent` the action declares is the one sent.
#[test]
fn an_action_handler_continues_the_trace_under_the_calls_client_span() {
    let collector = cron_webhook::spawn();
    let mut s = mirror_headers_suite(
        "otlp_export_propagate",
        &[
            ("DONAT_OTLP_ENDPOINT", collector.base_url()),
            ("DONAT_OTLP_INTERVAL_SECONDS", "1"),
        ],
    );
    let context = callers_context();
    let received = mirrored(&s, &as_pairs(&context));
    let sent = named(&received, "traceparent");
    assert_eq!(sent.len(), 1, "{received:?}");
    let parts: Vec<&str> = sent[0].split('-').collect();
    assert_eq!(parts.len(), 4, "{sent:?}");
    assert_eq!(parts[0], "00");
    assert_eq!(parts[1], TRACE_ID, "the caller's trace goes on");
    assert_ne!(
        parts[2], CALLER_SPAN,
        "the handler's parent is the engine's span"
    );
    assert_eq!(parts[2].len(), 16);
    assert_eq!(parts[3], "01");
    for name in ["tracestate", "baggage"] {
        assert!(named(&received, name).is_empty(), "{name}: {received:?}");
    }

    // The span id sent is the client span the collector receives, under the
    // request's server span.
    let (server, call) = collector.wait_until("the action's client span", WITHIN, |pushed| {
        let spans = spans(pushed);
        let call = spans
            .iter()
            .find(|span| span["traceId"] == TRACE_ID && span["spanId"] == parts[2])?
            .clone();
        let server = spans
            .iter()
            .find(|span| span["spanId"] == call["parentSpanId"])?
            .clone();
        Some((server, call))
    });
    assert_eq!(call["kind"], 3);
    assert_eq!(
        attribute(&call, "donat.outbound"),
        Some(&json!({ "stringValue": "action" }))
    );
    assert_eq!(server["kind"], 2);
    assert_eq!(server["parentSpanId"], CALLER_SPAN);
    // What the caller put in `tracestate` and `baggage` reached nobody.
    let everything = serde_json::to_string(
        &collector
            .received()
            .iter()
            .map(|push| push.body.clone())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert!(!everything.contains("state-marker-31"), "{everything}");
    assert!(!everything.contains("baggage-marker-62"), "{everything}");

    // A request without a caller's trace starts one, and the handler is told
    // of it.
    let received = mirrored(&s, &[]);
    let sent = named(&received, "traceparent");
    assert_eq!(sent.len(), 1, "{received:?}");
    assert!(!sent[0].contains(TRACE_ID), "{sent:?}");

    // A caller that is not sampling: nothing is recorded, nothing is sent.
    let unsampled = format!("00-{UNSAMPLED_TRACE}-b7ad6b7169203331-00");
    let received = mirrored(&s, &[("traceparent", &unsampled)]);
    assert!(named(&received, "traceparent").is_empty(), "{received:?}");

    // A `traceparent` the action declares is the deployment's: it is sent as
    // declared, once, whatever the request's trace.
    let declared = "00-11111111111111111111111111111111-2222222222222222-01";
    s.restart_with(|metadata| {
        let action = metadata
            .actions
            .iter_mut()
            .find(|action| action.name == "mirror_headers")
            .expect("the mirror_headers action");
        action.definition.headers =
            serde_json::from_value(json!([{ "name": "traceparent", "value": declared }]))
                .expect("an action header");
    });
    let received = mirrored(&s, &as_pairs(&context));
    assert_eq!(
        named(&received, "traceparent"),
        vec![declared],
        "{received:?}"
    );
}

/// `DONAT_OTLP_PROPAGATE=false` records the call and tells the handler
/// nothing.
#[test]
fn with_propagation_switched_off_the_handler_is_told_nothing() {
    let collector = cron_webhook::spawn();
    let s = mirror_headers_suite(
        "otlp_export_propagate_off",
        &[
            ("DONAT_OTLP_ENDPOINT", collector.base_url()),
            ("DONAT_OTLP_INTERVAL_SECONDS", "1"),
            ("DONAT_OTLP_PROPAGATE", "false"),
        ],
    );
    let received = mirrored(&s, &as_pairs(&callers_context()));
    for name in ["traceparent", "tracestate", "baggage"] {
        assert!(named(&received, name).is_empty(), "{name}: {received:?}");
    }
    // The call is still traced: only the header is switched off.
    collector.wait_until("the action's client span", WITHIN, |pushed| {
        spans(pushed).into_iter().find(|span| {
            span["traceId"] == TRACE_ID
                && attribute(span, "donat.outbound") == Some(&json!({ "stringValue": "action" }))
        })
    });
}

/// With no collector named, the engine adds no trace header to what it
/// sends, and passes on none of the caller's.
#[test]
fn without_a_collector_the_handler_is_told_nothing() {
    let s = mirror_headers_suite("otlp_export_propagate_none", &[]);
    let received = mirrored(&s, &as_pairs(&callers_context()));
    for name in ["traceparent", "tracestate", "baggage"] {
        assert!(named(&received, name).is_empty(), "{name}: {received:?}");
    }
}

/// A remote schema forward made inside a traced request carries the
/// `traceparent` of its client span, beside the client headers it forwards
/// (`forward_client_headers`), and none of the caller's `tracestate` or
/// `baggage`. A caller that is not sampling has nothing sent.
#[test]
fn a_remote_schema_continues_the_trace_under_the_forwards_client_span() {
    let (remote, seen) = donat_conformance::remote_graphql::spawn_recording();
    let collector = cron_webhook::spawn();
    let s = Suite::new("otlp_export_remote_schema")
        .request_header("X-Donat-Role", "user")
        .env("GRAPHQL_SERVICE_1", &remote)
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        .env("DONAT_OTLP_INTERVAL_SECONDS", "1")
        .start();
    s.post(
        "/v1/metadata",
        &json!({
            "type": "add_remote_schema",
            "args": {
                "name": "remote",
                "definition": { "url": "{{GRAPHQL_SERVICE_1}}", "forward_client_headers": true }
            }
        }),
        &[],
    );
    s.post(
        "/v1/metadata",
        &json!({
            "type": "add_remote_schema_permissions",
            "args": {
                "remote_schema": "remote",
                "role": "user",
                "definition": { "schema": "type Query { hello: String }\nschema { query: Query }\n" }
            }
        }),
        &[],
    );
    let forward = |headers: Vec<(&'static str, String)>| {
        let before = seen.lock().unwrap().len();
        let headers: Vec<(String, String)> = headers
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect();
        let (status, body) = s.post("/v1/graphql", &json!({ "query": "{ hello }" }), &headers);
        assert_eq!(status, 200, "{body}");
        assert!(body["data"]["hello"].is_string(), "{body}");
        let forwarded = seen.lock().unwrap()[before..].to_vec();
        assert_eq!(forwarded.len(), 1, "one forward: {forwarded:?}");
        forwarded.into_iter().next().unwrap()
    };

    let mut context = callers_context();
    context.push(("x-donat-marker", "forwarded".to_string()));
    let received = forward(context);
    let sent = named(&received, "traceparent");
    assert_eq!(sent.len(), 1, "{received:?}");
    let parts: Vec<&str> = sent[0].split('-').collect();
    assert_eq!(parts.len(), 4, "{sent:?}");
    assert_eq!((parts[0], parts[1], parts[3]), ("00", TRACE_ID, "01"));
    assert_ne!(parts[2], CALLER_SPAN, "the remote's parent is the forward");
    assert_eq!(parts[2].len(), 16);
    for name in ["tracestate", "baggage"] {
        assert!(named(&received, name).is_empty(), "{name}: {received:?}");
    }
    // What `forward_client_headers` forwards still goes.
    assert_eq!(
        named(&received, "x-donat-marker"),
        vec!["forwarded"],
        "{received:?}"
    );
    // The span id sent is the forward's client span.
    collector.wait_until("the forward's client span", WITHIN, |pushed| {
        spans(pushed).into_iter().find(|span| {
            span["traceId"] == TRACE_ID
                && span["spanId"] == parts[2]
                && attribute(span, "donat.outbound")
                    == Some(&json!({ "stringValue": "remote_schema" }))
        })
    });

    // A caller that is not sampling: nothing recorded, nothing sent.
    let received = forward(vec![(
        "traceparent",
        format!("00-{UNSAMPLED_TRACE}-b7ad6b7169203331-00"),
    )]);
    assert!(named(&received, "traceparent").is_empty(), "{received:?}");
}
