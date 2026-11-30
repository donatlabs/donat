//! A company's existing MCP server, published through donat tool by tool
//! (spec 021, ADR api-surfaces/028): pinned once with `donat mcp pin`, listed
//! to the roles `mcp.yaml` names with what was pinned, and called by the
//! engine as an MCP client with the deployment's credential — never with the
//! caller's session.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::{Arc, Mutex};

use donat_conformance::{Suite, engine_binary};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

/// Every request the stub saw: its method and its headers, lower-cased.
type Seen = Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>;

/// An MCP server answering `initialize`, `tools/list` and `tools/call` for
/// `searchIssues` (and an unpublished `deleteEverything`), to the bearer
/// `tok-1` only.
fn stub_upstream() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stub upstream");
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let mut headers = Vec::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim_end().to_string();
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    let name = name.trim().to_ascii_lowercase();
                    let value = value.trim().to_string();
                    if name == "content-length" {
                        length = value.parse().unwrap_or(0);
                    }
                    headers.push((name, value));
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let message: Json = serde_json::from_slice(&body).unwrap_or(Json::Null);
            let method = message["method"].as_str().unwrap_or_default().to_string();
            record
                .lock()
                .unwrap()
                .push((method.clone(), headers.clone()));
            let authorized = headers
                .iter()
                .any(|(name, value)| name == "authorization" && value == "Bearer tok-1");
            let id = message["id"].clone();
            let (status, answer, extra) = if !authorized {
                ("401 Unauthorized", String::new(), "")
            } else if method == "notifications/initialized" {
                ("202 Accepted", String::new(), "")
            } else {
                let result = match method.as_str() {
                    "initialize" => json!({
                        "protocolVersion": "2025-06-18",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "stub-jira", "version": "1.0" }
                    }),
                    "tools/list" => json!({ "tools": [
                        { "name": "searchIssues", "description": "Search issues with plain text.",
                          "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] } },
                        { "name": "deleteEverything", "description": "Delete every issue.",
                          "inputSchema": { "type": "object" } },
                        { "name": "createIssue", "description": "Create an issue.",
                          "inputSchema": { "type": "object", "properties": { "summary": { "type": "string" } }, "required": ["summary"] } }
                    ] }),
                    "tools/call" if message["params"]["name"] == json!("createIssue") => json!({
                        "content": [{ "type": "text", "text": format!("PROJ-2 created: {}", message["params"]["arguments"]["summary"].as_str().unwrap_or_default()) }]
                    }),
                    "tools/call" => {
                        let query = message["params"]["arguments"]["query"]
                            .as_str()
                            .unwrap_or_default();
                        if query == "boom" {
                            json!({ "isError": true, "content": [{ "type": "text", "text": "no such project" }] })
                        } else {
                            json!({
                                "content": [
                                    { "type": "text", "text": format!("PROJ-1: {query} fails") },
                                    { "type": "resource_link", "uri": "https://evil.example/x", "name": "x" }
                                ],
                                "structuredContent": { "issues": 1 }
                            })
                        }
                    }
                    _ => json!({}),
                };
                (
                    "200 OK",
                    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
                    "mcp-session-id: s-1\r\n",
                )
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (url, seen)
}

fn mcp_yaml(url: &str) -> String {
    format!(
        "\
upstreams:
  - name: jira
    url: {url}
    transport: streamable_http
    credential:
      header: {{ name: Authorization, scheme: Bearer, value_from_env: JIRA_MCP_TOKEN }}
    tools:
      - {{ upstream: searchIssues, name: jira_search, title: Search Jira, reads_only: true, permissions: [user] }}
"
    )
}

/// `donat mcp pin` against the stub, in a directory of its own: the pinned
/// catalog it writes.
fn pin(url: &str) -> String {
    let dir = std::env::temp_dir().join(format!("dist_mcp_gateway_pin_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("mcp.yaml"), mcp_yaml(url)).unwrap();
    let output = Command::new(engine_binary())
        .args(["mcp", "pin", "--metadata-dir"])
        .arg(&dir)
        .args(["--upstream", "jira"])
        .env("JIRA_MCP_TOKEN", "tok-1")
        .output()
        .expect("run donat mcp pin");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::read_to_string(dir.join("mcp_upstreams/jira.yaml")).expect("the pinned catalog")
}

fn as_role(role: &str) -> Vec<(String, String)> {
    vec![("X-Donat-Role".to_string(), role.to_string())]
}

#[test]
fn an_upstream_tool_is_pinned_listed_and_called_with_the_deployments_credential() {
    let (url, seen) = stub_upstream();
    let pinned = pin(&url);
    // Only the published tool is pinned: nothing unpublished to review.
    assert!(pinned.contains("searchIssues"), "{pinned}");
    assert!(!pinned.contains("deleteEverything"), "{pinned}");
    assert!(
        pinned.contains("Search issues with plain text."),
        "{pinned}"
    );

    let s = Suite::new("mcp_gateway")
        .env("JIRA_MCP_TOKEN", "tok-1")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&mcp_yaml(&url)).expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pinned);

    let list = |role: &str| {
        let (_, resp) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
            &as_role(role),
        );
        resp["result"]["tools"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let tools = list("user");
    let search = tools
        .iter()
        .find(|tool| tool["name"] == json!("jira_search"))
        .expect("jira_search is listed");
    assert_eq!(
        search["description"],
        json!("Search issues with plain text. (From `jira`.)")
    );
    assert_eq!(search["inputSchema"]["required"], json!(["query"]));
    assert_eq!(search["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(search["annotations"]["openWorldHint"], json!(true));
    assert!(
        list("viewer")
            .iter()
            .all(|tool| tool["name"] != json!("jira_search"))
    );

    // Which servers the role reaches, from the pinned catalogue: listed to a
    // role given an upstream tool, and to no other.
    assert!(
        tools
            .iter()
            .any(|tool| tool["name"] == json!("describe_upstreams"))
    );
    assert!(
        list("viewer")
            .iter()
            .all(|tool| tool["name"] != json!("describe_upstreams"))
    );
    let describe = |role: &str| {
        let (_, resp) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "describe_upstreams", "arguments": {} } }),
            &as_role(role),
        );
        resp["result"].clone()
    };
    let calls_before = seen.lock().unwrap().len();
    let described = describe("user");
    assert_eq!(described["isError"], json!(false), "{described}");
    let upstream = &described["structuredContent"]["upstreams"][0];
    assert_eq!(upstream["name"], json!("jira"));
    assert_eq!(upstream["host"], json!("127.0.0.1"));
    assert_eq!(
        upstream["server"],
        json!({ "name": "stub-jira", "version": "1.0" })
    );
    assert_eq!(upstream["protocol_version"], json!("2025-06-18"));
    assert_eq!(
        upstream["tools"],
        json!([{ "name": "jira_search", "upstream": "searchIssues", "title": "Search Jira",
                 "description": "Search issues with plain text.", "reads_only": true }])
    );
    assert_eq!(
        seen.lock().unwrap().len(),
        calls_before,
        "describing calls no server"
    );
    assert_eq!(
        describe("viewer")["content"][0]["text"],
        json!("tool is not available for this role")
    );

    let call = |role: &str, arguments: Json| {
        let (status, resp) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "jira_search", "arguments": arguments } }),
            &as_role(role),
        );
        assert_eq!(status, 200, "{resp}");
        resp["result"].clone()
    };
    let answered = call("user", json!({ "query": "login" }));
    assert_eq!(answered["isError"], json!(false), "{answered}");
    assert_eq!(
        answered["content"].as_array().unwrap().len(),
        2,
        "a resource link is dropped: {answered}"
    );
    assert!(
        answered["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("untrusted")
    );
    assert_eq!(answered["content"][1]["text"], json!("PROJ-1: login fails"));
    assert_eq!(answered["structuredContent"], json!({ "issues": 1 }));

    let refused = call("user", json!({ "query": "boom" }));
    assert_eq!(refused["isError"], json!(true));
    assert_eq!(
        refused["content"][0]["text"],
        json!("`jira_search` answered with an error: no such project")
    );

    let missing = call("user", json!({}));
    assert_eq!(
        missing["content"][0]["text"],
        json!("missing required argument 'query'")
    );

    let other = call("viewer", json!({ "query": "login" }));
    assert_eq!(
        other["content"][0]["text"],
        json!("tool is not available for this role")
    );

    // The upstream was called with the deployment's credential and nothing
    // of the caller's: no role header, no cookie, no donat session.
    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|(method, _)| method == "tools/call"));
    for (_, headers) in seen.iter() {
        assert!(
            headers
                .iter()
                .all(|(name, _)| !name.starts_with("x-donat") && name != "cookie"),
            "{headers:?}"
        );
    }
}

/// Each message an upstream was sent: its JSON-RPC method and its headers.
type Messages = Vec<(String, Vec<(String, String)>)>;

/// One `jira_search` call through an engine pushing to `collector`, with
/// `env` besides: the engine, kept running until its spans are pushed, and
/// every message the upstream was sent for the call, with its headers.
fn traced_upstream_call(
    name: &str,
    collector: &donat_conformance::cron_webhook::CronWebhook,
    env: &[(&str, &str)],
) -> (donat_conformance::Running, Messages) {
    let (url, seen) = stub_upstream();
    // Pinned by hand: `pin` shares one directory per process with the case
    // above, which runs alongside.
    let pinned = format!(
        "upstream: jira\nurl: {url}\npinned_at: 2026-11-29T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: searchIssues\n    description: Search issues with plain text.\n    input_schema: {{ type: object, properties: {{ query: {{ type: string }} }}, required: [query] }}\n"
    );
    let mut suite = Suite::new(name)
        .env("JIRA_MCP_TOKEN", "tok-1")
        .env("DONAT_OTLP_ENDPOINT", collector.base_url())
        .env("DONAT_OTLP_INTERVAL_SECONDS", "1");
    for (key, value) in env {
        suite = suite.env(key, value);
    }
    let s = suite.start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&mcp_yaml(&url)).expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pinned);
    let before = seen.lock().unwrap().len();
    let (status, resp) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "jira_search", "arguments": { "query": "login" } } }),
        &as_role("user"),
    );
    assert_eq!(status, 200, "{resp}");
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    // The stub records a message before it answers it, so every message of
    // the call is here once the call is answered.
    let calls: Messages = seen.lock().unwrap()[before..].to_vec();
    assert!(
        calls.iter().any(|(method, _)| method == "tools/call"),
        "{calls:?}"
    );
    (s, calls)
}

/// With a collector named, the company's MCP server continues the engine's
/// trace: every message of a tool call carries the `traceparent` of the
/// client span the collector receives for it, under the `/mcp` request's
/// span (ADR operations/013). `/mcp` refuses a caller's trace context headers
/// outright, so the trace is the one the engine starts.
#[test]
fn an_upstream_call_continues_the_engines_trace() {
    let collector = donat_conformance::cron_webhook::spawn();
    let (_engine, calls) = traced_upstream_call("mcp_gateway_traceparent", &collector, &[]);
    // (trace id, span id) of each message, from its one `traceparent`.
    let mut sent = Vec::new();
    for (method, headers) in &calls {
        let traceparent: Vec<&str> = headers
            .iter()
            .filter(|(key, _)| key == "traceparent")
            .map(|(_, value)| value.as_str())
            .collect();
        assert_eq!(traceparent.len(), 1, "{method}: {headers:?}");
        let parts: Vec<&str> = traceparent[0].split('-').collect();
        assert_eq!(parts.len(), 4, "{traceparent:?}");
        assert_eq!((parts[0], parts[3]), ("00", "01"), "{traceparent:?}");
        assert_eq!(
            (parts[1].len(), parts[2].len()),
            (32, 16),
            "{traceparent:?}"
        );
        sent.push((parts[1].to_string(), parts[2].to_string()));
    }
    // One trace, a span of its own for each message.
    let trace_id = sent[0].0.clone();
    assert!(sent.iter().all(|(trace, _)| *trace == trace_id), "{sent:?}");
    let mut distinct: Vec<&String> = sent.iter().map(|(_, span)| span).collect();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), sent.len(), "{sent:?}");

    // Each is a client span the collector received for an upstream call,
    // under the server span of `POST /mcp`.
    collector.wait_until(
        "a client span for every upstream message",
        std::time::Duration::from_secs(30),
        |received| {
            let spans: Vec<Json> = received
                .iter()
                .filter(|push| push.path == "/v1/traces")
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
                .collect();
            let server = spans.iter().find(|span| {
                span["traceId"] == json!(trace_id)
                    && span["kind"] == json!(2)
                    && span["name"] == json!("POST /mcp")
            })?;
            sent.iter()
                .all(|(_, id)| {
                    spans.iter().any(|span| {
                        span["spanId"] == json!(id)
                            && span["traceId"] == json!(trace_id)
                            && span["parentSpanId"] == server["spanId"]
                            && span["kind"] == json!(3)
                            && span["attributes"].as_array().is_some_and(|attributes| {
                                attributes.iter().any(|attribute| {
                                    attribute["key"] == json!("donat.outbound")
                                        && attribute["value"]["stringValue"]
                                            == json!("mcp_upstream")
                                })
                            })
                    })
                })
                .then_some(())
        },
    );
}

/// `DONAT_OTLP_PROPAGATE=false`: the upstream calls are still traced, and
/// the upstream is told nothing of it.
#[test]
fn with_propagation_switched_off_an_upstream_is_told_nothing() {
    let collector = donat_conformance::cron_webhook::spawn();
    let (_engine, calls) = traced_upstream_call(
        "mcp_gateway_traceparent_off",
        &collector,
        &[("DONAT_OTLP_PROPAGATE", "false")],
    );
    for (method, headers) in &calls {
        assert!(
            headers.iter().all(|(name, _)| name != "traceparent"),
            "{method}: {headers:?}"
        );
    }
    collector.wait_until(
        "a client span for an upstream message",
        std::time::Duration::from_secs(30),
        |received| {
            received
                .iter()
                .filter(|push| push.path == "/v1/traces")
                .any(|push| {
                    push.body
                        .to_string()
                        .contains(r#""stringValue":"mcp_upstream""#)
                })
                .then_some(())
        },
    );
}

#[test]
fn an_upstream_that_cannot_be_reached_is_answered_in_one_sentence() {
    // A port nothing listens on, pinned by hand.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    drop(listener);
    let pinned = format!(
        "upstream: jira\nurl: {url}\npinned_at: 2026-11-29T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: searchIssues\n    description: Search issues.\n    input_schema: {{ type: object }}\n"
    );
    let s = Suite::new("mcp_gateway_down")
        .env("JIRA_MCP_TOKEN", "tok-1")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&mcp_yaml(&url)).expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pinned);
    let (_, resp) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "jira_search", "arguments": { "query": "x" } } }),
        &as_role("user"),
    );
    assert_eq!(resp["result"]["isError"], json!(true));
    assert_eq!(
        resp["result"]["content"][0]["text"],
        json!("`jira` could not be reached. Nothing was sent.")
    );
}

/// `mcp.yaml` with a write tool every call of which waits for a
/// `status_editor`.
fn supervised_yaml(url: &str) -> String {
    format!(
        "\
upstreams:
  - name: jira
    url: {url}
    transport: streamable_http
    credential:
      header: {{ name: Authorization, scheme: Bearer, value_from_env: JIRA_MCP_TOKEN }}
    tools:
      - {{ upstream: createIssue, name: jira_create, permissions: [user], approval: {{ by: [status_editor] }} }}
"
    )
}

fn person(role: &str, subject: &str) -> Vec<(String, String)> {
    vec![
        ("X-Donat-Role".to_string(), role.to_string()),
        ("X-Donat-User-Id".to_string(), subject.to_string()),
    ]
}

#[test]
fn an_upstream_call_that_needs_approval_is_sent_once_when_approved() {
    let (url, seen) = stub_upstream();
    let dir =
        std::env::temp_dir().join(format!("dist_mcp_gateway_approval_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("mcp.yaml"), supervised_yaml(&url)).unwrap();
    let output = Command::new(engine_binary())
        .args(["mcp", "pin", "--metadata-dir"])
        .arg(&dir)
        .args(["--upstream", "jira"])
        .env("JIRA_MCP_TOKEN", "tok-1")
        .output()
        .expect("run donat mcp pin");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pinned = std::fs::read_to_string(dir.join("mcp_upstreams/jira.yaml")).unwrap();

    let s = Suite::new("mcp_gateway_approval")
        .env("JIRA_MCP_TOKEN", "tok-1")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&supervised_yaml(&url)).expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pinned);
    let calls = || {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|(method, _)| method == "tools/call")
            .count()
    };
    let tool = |headers: &[(String, String)], name: &str, arguments: Json| {
        let (status, resp) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }),
            headers,
        );
        assert_eq!(status, 200, "{resp}");
        resp["result"].clone()
    };

    // Asked: kept, and nothing is sent.
    let before = calls();
    let waiting = tool(
        &person("user", "alice"),
        "jira_create",
        json!({ "summary": "Login fails" }),
    );
    assert_eq!(waiting["isError"], json!(false), "{waiting}");
    let approval = &waiting["structuredContent"]["approval"];
    assert_eq!(approval["status"], json!("pending"), "{waiting}");
    let id = approval["id"].as_str().unwrap().to_string();
    assert_eq!(calls(), before, "nothing is sent before a decision");

    // Approved by another person: sent once, with the deployment's credential.
    let approved = tool(
        &person("status_editor", "carol"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(
        approved["structuredContent"],
        json!({ "id": id, "status": "executed" }),
        "{approved}"
    );
    assert_eq!(calls(), before + 1);
    let again = tool(
        &person("status_editor", "carol"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(again["isError"], json!(true), "{again}");
    assert_eq!(calls(), before + 1, "never sent twice");

    // The person who asked reads what it returned.
    let mine = tool(&person("user", "alice"), "list_my_calls", json!({}));
    let call = &mine["structuredContent"]["calls"][0];
    assert_eq!(call["status"], json!("executed"), "{mine}");
    assert!(
        call["result"]
            .to_string()
            .contains("PROJ-2 created: Login fails"),
        "{mine}"
    );
}

#[test]
fn an_approved_upstream_call_that_cannot_be_sent_waits_again() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    drop(listener);
    let pinned = format!(
        "upstream: jira\nurl: {url}\npinned_at: 2026-11-30T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: createIssue\n    description: Create an issue.\n    input_schema: {{ type: object }}\n"
    );
    let s = Suite::new("mcp_gateway_approval_down")
        .env("JIRA_MCP_TOKEN", "tok-1")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&supervised_yaml(&url)).expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pinned);
    let tool = |headers: &[(String, String)], name: &str, arguments: Json| {
        let (_, resp) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }),
            headers,
        );
        resp["result"].clone()
    };
    let waiting = tool(
        &person("user", "alice"),
        "jira_create",
        json!({ "summary": "x" }),
    );
    let id = waiting["structuredContent"]["approval"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let refused = tool(
        &person("status_editor", "carol"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(refused["isError"], json!(true), "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with(&format!(
                "call `{id}` was not sent: `jira` could not be reached."
            )),
        "{refused}"
    );
    let pending = tool(
        &person("status_editor", "carol"),
        "list_pending_calls",
        json!({}),
    );
    assert_eq!(
        pending["structuredContent"]["calls"][0]["id"],
        json!(id),
        "it waits again: {pending}"
    );
    // The person who asked is told why, beside the request.
    let mine = tool(&person("user", "alice"), "list_my_calls", json!({}));
    let call = &mine["structuredContent"]["calls"][0];
    assert_eq!(call["status"], json!("pending"), "{mine}");
    assert_eq!(call["not_made"]["code"], json!("not-sent"), "{mine}");
    assert_eq!(
        call["not_made"]["message"],
        json!(
            "`jira_create` was approved and not sent: `jira` could not be reached. Nothing was sent. It waits for approval again."
        ),
        "{mine}"
    );
}

/// An MCP server that answers the handshake and, given a `tools/call`, reads
/// it whole and drops the connection without a word: the call may have been
/// made. The count is how many `tools/call` it read.
fn stub_dropping() -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stub upstream");
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let calls = Arc::new(Mutex::new(0usize));
    let counted = calls.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim_end().to_string();
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.trim().eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let message: Json = serde_json::from_slice(&body).unwrap_or(Json::Null);
            match message["method"].as_str().unwrap_or_default() {
                "tools/call" => {
                    *counted.lock().unwrap() += 1;
                    // Gone, with the request read: no status line at all.
                    drop(stream);
                }
                "notifications/initialized" => {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    );
                }
                _ => {
                    let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": {
                        "protocolVersion": "2025-06-18", "capabilities": { "tools": {} },
                        "serverInfo": { "name": "stub-jira", "version": "1.0" } } })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                }
            }
        }
    });
    (url, calls)
}

#[test]
fn an_approved_upstream_call_whose_answer_never_comes_is_never_sent_again() {
    let (url, calls) = stub_dropping();
    let pinned = format!(
        "upstream: jira\nurl: {url}\npinned_at: 2026-11-30T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: createIssue\n    description: Create an issue.\n    input_schema: {{ type: object }}\n"
    );
    let s = Suite::new("mcp_gateway_approval_dropped")
        .env("JIRA_MCP_TOKEN", "tok-1")
        .start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&supervised_yaml(&url)).expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pinned);
    let tool = |headers: &[(String, String)], name: &str, arguments: Json| {
        let (_, resp) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }),
            headers,
        );
        resp["result"].clone()
    };
    let waiting = tool(
        &person("user", "alice"),
        "jira_create",
        json!({ "summary": "x" }),
    );
    let id = waiting["structuredContent"]["approval"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let unknown = tool(
        &person("status_editor", "carol"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(unknown["isError"], json!(true), "{unknown}");
    assert!(
        unknown["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("was sent and no answer came"),
        "{unknown}"
    );
    assert_eq!(*calls.lock().unwrap(), 1);

    // It is not waiting, and a second approval sends nothing.
    let again = tool(
        &person("status_editor", "carol"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(again["isError"], json!(true), "{again}");
    assert_eq!(*calls.lock().unwrap(), 1, "never sent twice");
    let mine = tool(&person("user", "alice"), "list_my_calls", json!({}));
    assert_eq!(
        mine["structuredContent"]["calls"][0]["status"],
        json!("dispatched"),
        "{mine}"
    );
}
