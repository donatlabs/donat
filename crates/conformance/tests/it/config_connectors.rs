//! A connector declared through the configuration tools (spec 022): its
//! address and its token are secrets the editors keep, the release that adds
//! it is served by starting the process again — what is built once at
//! start-up is not swapped — and a release a restart could not serve leaves
//! the process serving the one before, saying why.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use donat_conformance::{Running, Suite};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value as Json, json};

const KEY: &str = "config-connectors-test-key-of-at-least-32-bytes";
const CREDENTIAL_KEY: &str = "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=";

fn deployment(name: &str) -> Running {
    let suite = Suite::new(name)
        .from_current_release()
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            &json!({ "type": "HS256", "key": KEY }).to_string(),
        )
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("DONAT_SHUTDOWN_READINESS_DELAY_SECONDS", "0")
        .start();
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "init", "--editor", "owner"])
        .env("DONAT_DATABASE_URL", suite.db_url())
        .output()
        .unwrap();
    assert!(output.status.success());
    suite
}

fn owner() -> Vec<(String, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "sub": "ann", "iat": now, "exp": now + 3600,
        "https://donat.io/jwt/claims": {
            "x-donat-allowed-roles": ["owner"], "x-donat-default-role": "owner", "x-donat-user-id": "ann"
        }
    });
    let token = jsonwebtoken::encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap();
    vec![("Authorization".to_string(), format!("Bearer {token}"))]
}

fn call(s: &Running, name: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": name, "arguments": arguments } }),
        &owner(),
    );
    assert_eq!(status, 200, "{response}");
    let result = response["result"].clone();
    assert_eq!(result["isError"], json!(false), "{name}: {result}");
    result["structuredContent"].clone()
}

fn apply(s: &Running) -> String {
    let applied = std::process::Command::new(donat_conformance::engine_binary())
        .args(["apply", "--once"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            json!({ "type": "HS256", "key": KEY }).to_string(),
        )
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .output()
        .unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    )
}

const CONNECTORS: &str = r#"- name: carrier
  module: http
  config:
    endpoint_identity: carrier_v1
    credential_identity: carrier_bearer
    base_url: { value_from_env: APP_CARRIER_URL }
    headers:
      - name: Authorization
        value_from_env: APP_CARRIER_TOKEN
  operations:
    - name: quote
      version: v1
      method: POST
      path: /v1/quotes
      input_contract:
        destination: string!
      body:
        destination: { input: destination }
      success_statuses: [200]
      response:
        quote_id: { json_pointer: /quote_id, type: string!, max_bytes: 256 }
      effect: read_only
      bounds:
        deadline_ms: 5000
        maximum_calls: 1
        maximum_pages: 1
        maximum_items: 1
        maximum_aggregate_request_bytes: 4096
        maximum_aggregate_response_bytes: 4096
        maximum_output_canonical_bytes: 4096
        maximum_redirects: 0
        maximum_json_depth: 10
        maximum_json_nodes: 256
      error_map:
        rules:
          - { statuses: [401, 403], class: authentication, code: carrier_authentication }
          - { statuses: [500, 502, 503, 504], class: http_5xx, code: carrier_unavailable }
        fallback: { class: permanent, code: carrier_provider_error }
      timeout: 5s
      retry:
        maximum_attempts: 1
        backoff: 250ms
        retry_on: [transport]
      capacity:
        max_in_flight: 4
        rate_limit: { permits: 60, per: 1m, burst: 4 }
      redaction:
        request_headers: [Authorization]
"#;

fn release_state(s: &Running, number: i64) -> (String, Option<String>) {
    let row = postgres::Client::connect(s.db_url(), postgres::NoTls)
        .unwrap()
        .query_one(
            "SELECT state, outcome FROM donat_config.release WHERE number = $1",
            &[&number],
        )
        .unwrap();
    (row.get(0), row.get(1))
}

#[test]
fn a_connector_on_kept_secrets_is_served_by_starting_the_process_again() {
    let s = deployment("config_connectors_served");
    call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_CARRIER_URL", "value": "http://127.0.0.1:9/" }),
    );
    call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_CARRIER_TOKEN", "value": "Bearer carrier-secret" }),
    );
    call(
        &s,
        "config_write_document",
        json!({ "path": "connectors.yaml", "content": CONNECTORS }),
    );
    call(&s, "config_publish", json!({}));
    let said = apply(&s);
    assert!(said.contains("release 2 applied"), "{said}");

    // The serving process builds the connector from the kept secrets, then
    // stops — drained — to start again on the release.
    let exit = s
        .wait_engine_exit(Duration::from_secs(30))
        .expect("the engine stops to serve a release that adds a connector");
    // 75 (EX_TEMPFAIL): stopped on purpose, to be started again — so a
    // supervisor that restarts only on failure starts it too.
    assert_eq!(exit.code(), Some(75), "{exit:?}");

    // Started again (as its supervisor would), it serves release 2: the
    // connector resolved from secrets the environment does not set.
    let releases = call(&s, "config_releases", json!({}));
    assert_eq!(releases["releases"][0]["number"], json!(2), "{releases}");
    assert_eq!(
        releases["releases"][0]["current"],
        json!(true),
        "{releases}"
    );
    assert!(
        s.wait_engine_exit(Duration::from_secs(3)).is_none(),
        "started on the current release, the engine stays"
    );
}

#[test]
fn a_release_whose_connector_a_restart_could_not_build_keeps_the_one_before() {
    let s = deployment("config_connectors_unbuilt");
    // Only the address is kept; the token is set nowhere.
    call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_CARRIER_URL", "value": "http://127.0.0.1:9/" }),
    );
    call(
        &s,
        "config_write_document",
        json!({ "path": "connectors.yaml", "content": CONNECTORS }),
    );
    call(&s, "config_publish", json!({}));
    let said = apply(&s);
    let (state, outcome) = release_state(&s, 2);
    if state == "refused" {
        // The applier refused it before any process saw it: equally safe.
        assert!(
            outcome
                .as_deref()
                .unwrap_or_default()
                .contains("APP_CARRIER_TOKEN"),
            "{outcome:?} {said}"
        );
        return;
    }
    // Applied: the serving process cannot build it, keeps release 1, and says
    // why on the release.
    assert!(
        s.wait_engine_exit(Duration::from_secs(5)).is_none(),
        "the engine does not stop for a release it could not start on"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let outcome = loop {
        let (_, outcome) = release_state(&s, 2);
        let outcome = outcome.unwrap_or_default();
        if outcome.contains("serves the one before") || std::time::Instant::now() > deadline {
            break outcome;
        }
        // gate:timing polls the release for the serving process's report
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(outcome.contains("serves the one before"), "{outcome}");
    assert!(outcome.contains("unavailable"), "{outcome}");
    // Still serving: the tools answer.
    call(&s, "config_releases", json!({}));
}

#[test]
fn processes_serving_one_deployment_start_again_one_at_a_time() {
    let s = deployment("config_connectors_one_at_a_time");
    call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_CARRIER_URL", "value": "http://127.0.0.1:9/" }),
    );
    call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_CARRIER_TOKEN", "value": "Bearer carrier-secret" }),
    );
    // A second process serving the same deployment, which takes two seconds
    // to leave once it starts to.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut second = std::process::Command::new(donat_conformance::engine_binary())
        .arg("serve")
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .env("DONAT_CONFIG_SOURCE", "database")
        .env("DONAT_PORT", port.to_string())
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            json!({ "type": "HS256", "key": KEY }).to_string(),
        )
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("DONAT_SHUTDOWN_READINESS_DELAY_SECONDS", "2")
        .env_remove("DONAT_METADATA_DIR")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while reqwest::blocking::get(format!("http://127.0.0.1:{port}/readyz"))
        .map(|r| r.status().as_u16())
        .unwrap_or(0)
        != 200
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the second process did not start"
        );
        // gate:timing polls a process's readiness route until it answers
        std::thread::sleep(Duration::from_millis(100));
    }

    // The turn to start again is a lock: held here, no process leaves.
    let mut holder = postgres::Client::connect(s.db_url(), postgres::NoTls).unwrap();
    holder
        .execute("SELECT pg_advisory_lock($1)", &[&0x646f_6e61_7472_7374_i64])
        .unwrap();
    call(
        &s,
        "config_write_document",
        json!({ "path": "connectors.yaml", "content": CONNECTORS }),
    );
    call(&s, "config_publish", json!({}));
    let said = apply(&s);
    assert!(said.contains("release 2 applied"), "{said}");
    assert!(
        s.wait_engine_exit(Duration::from_secs(5)).is_none(),
        "a process left without its turn"
    );
    assert!(
        second.try_wait().unwrap().is_none(),
        "a process left without its turn"
    );
    drop(holder);

    // The lock let go, each takes its turn — the one left alone too — and
    // leaves to start again.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let (mut harness, mut other) = (None, None);
    while harness.is_none() || other.is_none() {
        if harness.is_none() {
            harness = s.wait_engine_exit(Duration::from_millis(50));
        }
        if other.is_none() {
            other = second.try_wait().unwrap();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{harness:?} {other:?}"
        );
    }
    assert_eq!(harness.unwrap().code(), Some(75));
    assert_eq!(other.unwrap().code(), Some(75));
    let _ = second.kill();
}

#[test]
fn a_release_serve_would_not_start_on_is_refused_before_any_process_sees_it() {
    let s = deployment("config_connectors_refused_at_check");
    call(
        &s,
        "config_write_document",
        json!({ "path": "actions.yaml", "content": "actions:\n- name: echo\n  definition:\n    kind: synchronous\n    type: mutation\n    arguments: []\n    output_type: String\ncustom_types: {}\n" }),
    );
    call(&s, "config_publish", json!({}));
    apply(&s);
    let (state, outcome) = release_state(&s, 2);
    assert_eq!(state, "refused", "{outcome:?}");
    assert!(
        outcome
            .as_deref()
            .unwrap_or_default()
            .contains("declare no handler"),
        "{outcome:?}"
    );
    assert!(
        s.wait_engine_exit(Duration::from_secs(2)).is_none(),
        "the serving process is untouched"
    );
}
