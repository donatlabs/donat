//! Secret references read again while the engine runs (ADR operations/014,
//! amending 012): with `DONAT_SECRETS_REFRESH_SECONDS` set, a credential that
//! changes in the store reaches the next call that reads it, with no restart;
//! a store that fails keeps the last value read and counts the failure; and
//! the loop stops with the engine.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use donat_conformance::{Suite, VALIDATE_SESSION_ENV, engine_binary};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

const FIRST: &str = "jira-secret-first";
const SECOND: &str = "jira-secret-second";

/// What the stub Vault serves and what it saw.
#[derive(Default)]
struct VaultState {
    /// The `jira_token` key of `secret/donat`.
    value: String,
    /// While set, reading the secret answers 503.
    failing: bool,
    /// Tokens issued by AppRole sign-ins, and those revoked since.
    issued: Vec<String>,
    revoked: Vec<String>,
    /// Reads of the secret, answered or not.
    reads: usize,
}

/// A Vault that signs an AppRole in with a fresh token each time, serves the
/// KV v2 secret `secret/donat` to a live token, and revokes a token that asks
/// to be. It answers as long as the test runs.
fn stub_vault(value: &str) -> (String, Arc<Mutex<VaultState>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stub Vault");
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(VaultState {
        value: value.to_string(),
        ..VaultState::default()
    }));
    let shared = state.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let mut token = None;
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    break;
                }
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("x-vault-token:") {
                    token = Some(value.trim().to_string());
                }
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let body = String::from_utf8_lossy(&body);
            let mut state = shared.lock().unwrap();
            let live = token.as_ref().is_some_and(|token| {
                state.issued.contains(token) && !state.revoked.contains(token)
            });
            let (status, answer) = if request_line.starts_with("POST /v1/auth/approle/login ")
                && body.contains("\"role_id\":\"role-1\"")
                && body.contains("\"secret_id\":\"secret-1\"")
            {
                let issued = format!("t-{}", state.issued.len() + 1);
                state.issued.push(issued.clone());
                (
                    "200 OK",
                    json!({ "auth": { "client_token": issued } }).to_string(),
                )
            } else if request_line.starts_with("POST /v1/auth/token/revoke-self ") && live {
                state.revoked.push(token.clone().unwrap());
                ("204 No Content", String::new())
            } else if request_line.starts_with("GET /v1/secret/data/donat ") && live {
                state.reads += 1;
                if state.failing {
                    (
                        "503 Service Unavailable",
                        r#"{"errors":["Vault is sealed"]}"#.to_string(),
                    )
                } else {
                    (
                        "200 OK",
                        json!({ "data": { "data": { "jira_token": state.value } } }).to_string(),
                    )
                }
            } else {
                (
                    "403 Forbidden",
                    r#"{"errors":["permission denied"]}"#.to_string(),
                )
            };
            drop(state);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (addr, state)
}

/// The `authorization` header of every message an upstream was sent.
type Seen = Arc<Mutex<Vec<String>>>;

/// An MCP server answering `initialize` and `tools/call` of `searchIssues` to
/// any bearer, recording the bearer each message carried.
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
            let mut authorization = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    break;
                }
                let line = line.trim_end().to_string();
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    let name = name.trim().to_ascii_lowercase();
                    if name == "content-length" {
                        length = value.trim().parse().unwrap_or(0);
                    }
                    if name == "authorization" {
                        authorization = value.trim().to_string();
                    }
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let message: Json = serde_json::from_slice(&body).unwrap_or(Json::Null);
            let method = message["method"].as_str().unwrap_or_default().to_string();
            record.lock().unwrap().push(authorization);
            let (status, answer) = match method.as_str() {
                "notifications/initialized" => ("202 Accepted", String::new()),
                "initialize" => (
                    "200 OK",
                    json!({ "jsonrpc": "2.0", "id": message["id"], "result": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "stub-jira", "version": "1.0" }
                    } })
                    .to_string(),
                ),
                _ => (
                    "200 OK",
                    json!({ "jsonrpc": "2.0", "id": message["id"], "result": {
                        "content": [{ "type": "text", "text": "PROJ-1" }]
                    } })
                    .to_string(),
                ),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\nmcp-session-id: s-1\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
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

/// The catalog `donat mcp pin` would write, by hand: no second engine run.
fn pinned(url: &str) -> String {
    format!(
        "upstream: jira\nurl: {url}\npinned_at: 2026-11-30T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: searchIssues\n    description: Search issues with plain text.\n    input_schema: {{ type: object, properties: {{ query: {{ type: string }} }}, required: [query] }}\n"
    )
}

/// A free port, found by binding to port 0 and letting it go.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|addr| addr.port())
        .expect("a free port")
}

/// A suite whose `JIRA_MCP_TOKEN` is a reference into `vault`, read again
/// every `refresh` seconds, serving the upstream at `url`.
fn suite(
    name: &str,
    vault: &str,
    url: &str,
    refresh: &str,
    env: &[(&str, &str)],
) -> donat_conformance::Running {
    let mut suite = Suite::new(name)
        .env("JIRA_MCP_TOKEN", "vault://secret/donat#jira_token")
        .env("VAULT_ADDR", vault)
        .env("DONAT_VAULT_APPROLE_ROLE_ID", "role-1")
        .env("DONAT_VAULT_APPROLE_SECRET_ID", "secret-1")
        .env("DONAT_SECRETS_REFRESH_SECONDS", refresh)
        .env("DONAT_SHUTDOWN_READINESS_DELAY_SECONDS", "0");
    for (key, value) in env {
        suite = suite.env(key, value);
    }
    let s = suite.start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&mcp_yaml(url)).expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pinned(url));
    s
}

/// One `jira_search` call: every bearer the upstream was sent for it.
fn call(s: &donat_conformance::Running, seen: &Seen) -> Vec<String> {
    let before = seen.lock().unwrap().len();
    let (status, resp) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "jira_search", "arguments": { "query": "login" } } }),
        &[("X-Donat-Role".to_string(), "user".to_string())],
    );
    assert_eq!(status, 200, "{resp}");
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    seen.lock().unwrap()[before..].to_vec()
}

/// Wait until `metric` (a whole series line, without its value) is served at
/// `port` with a value of at least `at_least`, polling until `within`.
fn wait_for_metric(port: u16, metric: &str, at_least: u64, within: Duration) -> String {
    let deadline = Instant::now() + within;
    loop {
        let text = reqwest::blocking::get(format!("http://127.0.0.1:{port}/metrics"))
            .and_then(|response| response.text())
            .unwrap_or_default();
        let value = text
            .lines()
            .find_map(|line| line.strip_prefix(metric)?.trim().parse::<u64>().ok());
        if value.is_some_and(|value| value >= at_least) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "`{metric}` did not reach {at_least} within {within:?}:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What the engine of suite `name` wrote to its log: the newest attempt's.
fn engine_log(name: &str) -> String {
    let logs =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/conformance-logs");
    let newest = std::fs::read_dir(&logs)
        .expect("the conformance logs")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("{name}."))
        })
        .max_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok())
        .expect("the engine's log");
    std::fs::read_to_string(newest.path()).expect("the engine's log")
}

#[test]
fn a_rotated_credential_reaches_the_next_call_and_a_failing_store_keeps_the_last_one() {
    let (vault, state) = stub_vault(FIRST);
    let (url, seen) = stub_upstream();
    let metrics = free_port();
    let s = suite(
        "secret_rotation",
        &vault,
        &url,
        // The shortest interval the engine accepts, so the case waits seconds.
        "1",
        &[("DONAT_METRICS_PORT", &metrics.to_string())],
    );

    // Start-up read the reference: the first call carries the first value.
    let sent = call(&s, &seen);
    assert!(!sent.is_empty());
    assert!(
        sent.iter()
            .all(|bearer| *bearer == format!("Bearer {FIRST}")),
        "{sent:?}"
    );

    // The store changes; the loop reads it again and counts the change.
    state.lock().unwrap().value = SECOND.to_string();
    let text = wait_for_metric(
        metrics,
        "donat_secret_rotations_total{variable=\"JIRA_MCP_TOKEN\"}",
        1,
        Duration::from_secs(30),
    );
    assert!(
        text.contains("donat_secret_refresh_failures_total{variable=\"JIRA_MCP_TOKEN\"} 0"),
        "{text}"
    );
    // The next call carries it, with no restart.
    let sent = call(&s, &seen);
    assert!(
        sent.iter()
            .all(|bearer| *bearer == format!("Bearer {SECOND}")),
        "{sent:?}"
    );

    // The store fails: the failure is counted, and the last value read is kept.
    let reads = {
        let mut state = state.lock().unwrap();
        state.failing = true;
        state.reads
    };
    wait_for_metric(
        metrics,
        "donat_secret_refresh_failures_total{variable=\"JIRA_MCP_TOKEN\"}",
        1,
        Duration::from_secs(30),
    );
    assert!(state.lock().unwrap().reads > reads);
    let sent = call(&s, &seen);
    assert!(
        sent.iter()
            .all(|bearer| *bearer == format!("Bearer {SECOND}")),
        "{sent:?}"
    );

    // A token a pass logged in for is given back when the pass ends — the
    // one that read the change and the one that met the failure at least —
    // so a loop that runs for weeks does not fill the store with live tokens.
    {
        let state = state.lock().unwrap();
        assert!(
            state.revoked.len() >= 2,
            "issued {:?}, revoked {:?}",
            state.issued,
            state.revoked
        );
    }

    let exit = s.stop_engine(Duration::from_secs(60));
    assert!(exit.success(), "{exit:?}");
    let log = engine_log("secret_rotation");
    assert!(log.contains("JIRA_MCP_TOKEN"), "{log}");
    assert!(log.contains("the last value read is kept"), "{log}");
    assert!(log.contains("Vault answered 503"), "{log}");
    // The log names the variable, never a value.
    assert!(!log.contains(FIRST) && !log.contains(SECOND), "{log}");
}

#[test]
fn the_loop_stops_with_the_engine_without_waiting_out_its_interval() {
    let (vault, _state) = stub_vault(FIRST);
    let (url, seen) = stub_upstream();
    let s = suite(
        "secret_rotation_stop",
        &vault,
        &url,
        // An hour between passes, and a grace long enough that waiting for a
        // loop that ignores the stop would show.
        "3600",
        &[("DONAT_SHUTDOWN_GRACE_SECONDS", "120")],
    );
    let sent = call(&s, &seen);
    assert!(
        sent.iter()
            .all(|bearer| *bearer == format!("Bearer {FIRST}")),
        "{sent:?}"
    );
    let started = Instant::now();
    let exit = s.stop_engine(Duration::from_secs(150));
    let took = started.elapsed();
    assert!(exit.success(), "{exit:?}");
    assert!(took < Duration::from_secs(20), "the stop took {took:?}");
    let log = engine_log("secret_rotation_stop");
    assert!(log.contains("re-reading secret references"), "{log}");
    assert!(
        log.contains("secret references are no longer re-read"),
        "{log}"
    );
    assert!(!log.contains("the drain did not finish"), "{log}");
}

#[test]
fn validate_refuses_an_interval_that_is_not_one() {
    let dir = std::env::temp_dir().join(format!("dist_secret_rotation_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(
        dir.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: []\n",
    )
    .unwrap();
    for (value, ok) in [("0", false), ("soon", false), ("300", true)] {
        let output = Command::new(engine_binary())
            .args(["validate", "--metadata-dir"])
            .arg(&dir)
            .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
            .env("DONAT_DATABASE_URL", donat_conformance::pg_admin_url())
            .env("DONAT_SECRETS_REFRESH_SECONDS", value)
            .output()
            .expect("run donat validate");
        let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
        said.push_str(&String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.status.success(), ok, "{value}: {said}");
        if !ok {
            assert!(
                said.contains("serve would refuse to start: DONAT_SECRETS_REFRESH_SECONDS must be a whole number of seconds, 1 or more"),
                "{said}"
            );
        }
    }
}
