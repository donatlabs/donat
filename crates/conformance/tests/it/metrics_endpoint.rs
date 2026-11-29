//! What the engine counts, served for a Prometheus scrape on a port of its own
//! (`DONAT_METRICS_PORT`, ADR operations/011).

use donat_conformance::Suite;
use serde_json::json;

/// A free port, found by binding to port 0 and letting it go.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|addr| addr.port())
        .expect("a free port")
}

#[test]
fn calls_are_counted_and_served_on_the_metrics_port_only() {
    let port = free_port();
    let s = Suite::new("metrics_endpoint")
        .env("DONAT_METRICS_PORT", &port.to_string())
        .start();
    s.setup_v1q("mcp/setup.yaml");
    // One answered call and one refused one, as the same role.
    let headers = [("X-Donat-Role".to_string(), "user".to_string())];
    let (status, _) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list_tables", "arguments": {} } }),
        &headers,
    );
    assert_eq!(status, 200);
    let (status, _) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "describe_table", "arguments": { "table": "no_such_table" } } }),
        &headers,
    );
    assert_eq!(status, 200);

    let text = reqwest::blocking::get(format!("http://127.0.0.1:{port}/metrics"))
        .expect("scrape")
        .text()
        .expect("text");
    assert!(text.contains("donat_build_info{version="), "{text}");
    assert!(
        text.contains("donat_requests_total{surface=\"mcp\",role=\"user\",status=\"ok\"} 1"),
        "{text}"
    );
    assert!(text.contains("donat_mcp_tool_calls_total{tool="), "{text}");
    assert!(
        text.contains("donat_request_duration_seconds_count{surface=\"mcp\"} 2"),
        "{text}"
    );
    // No person, no tenant: the labels are the deployment's own words.
    assert!(!text.contains("subject"), "{text}");

    // The API port does not serve it.
    let api = reqwest::blocking::get(format!("{}/metrics", s.base_url())).expect("get");
    assert_ne!(api.status().as_u16(), 200);
}
