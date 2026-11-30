//! A process calls an outside app with the account of the person who started
//! it (ADR declarative-saas/102).
//!
//! Driven against the real binary. A connector instance `crm` declares
//! `config.oauth2.holder: person`; a process whose `request` state calls it is
//! started by a person's own GraphQL call, by a call that names no person, and
//! by a table event trigger's `invoke`. A stub provider records the
//! `Authorization` each request carried, and the stub token endpoint checks
//! PKCE the way a provider does. People connect their account either through
//! an operator's `donat connector authorize --holder`, or themselves through
//! the engine's own login at `/connect/crm`. A deployment-held instance,
//! `ledger`, beside it, is unchanged.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use donat_conformance::provider_stub::{self, ProviderStub, ScriptedResponse};
use donat_conformance::{Running, Suite, VALIDATE_SESSION_ENV, engine_binary};
use serde_json::{Value as Json, json};

use crate::mcp_gateway_connect::{PUBLIC, SESSION_KEY, post_from, returned, signed_in, started};
use crate::mcp_gateway_oauth::{
    CREDENTIAL_KEY, TENANCY, TENANTED_TABLES, TokenEndpoint, run_authorize, token_endpoint,
};

const CONTACTS: &str = "/contacts";
const ENTRIES: &str = "/entries";

/// One http operation, the way the processes call it.
fn operation(name: &str, path: &str) -> String {
    format!(
        "    - name: {name}
      version: 1.0.0
      method: POST
      path: {path}
      input_contract: {{ contact_id: uuid! }}
      body: {{ contact_id: {{ input: contact_id }} }}
      success_statuses: [200]
      response:
        status: {{ json_pointer: /status, type: string!, max_bytes: 64 }}
      effect:
        provider_idempotent:
          side_effect_steps:
            - step: request
              fixed_binding: {{ header: Idempotency-Key }}
              scope: conformance-{name}-v1
              minimum_retention_ms: 600000
              clock_safety_margin_ms: 1000
              evidence:
                source_record_id: source.conformance.provider-stub.v1
                fact_ids: [fact.conformance.fixed-idempotency-key]
      bounds:
        deadline_ms: 2000
        maximum_calls: 1
        maximum_pages: 1
        maximum_items: 1
        maximum_aggregate_request_bytes: 1024
        maximum_aggregate_response_bytes: 1024
        maximum_output_canonical_bytes: 1024
        maximum_redirects: 0
        maximum_json_depth: 4
        maximum_json_nodes: 16
      error_map:
        rules:
          - {{ statuses: [401, 403], class: authentication, code: provider_refused }}
          - {{ statuses: [500, 502, 503, 504], class: http_5xx, code: provider_unavailable }}
        fallback: {{ class: permanent, code: provider_error }}
      capacity:
        max_in_flight: 4
        rate_limit: {{ permits: 50, per: 1s, burst: 10 }}
        serialize_by: {{ input: contact_id }}
      timeout: 2s
      retry:
        maximum_attempts: 3
        backoff: 100ms
        retry_on: [transport, timeout, http_429, http_5xx]
      redaction: {{ request_headers: [Authorization] }}
"
    )
}

/// `crm`, held per person and connected by each person, and `ledger`, held by
/// the deployment.
fn connectors_yaml(token_url: &str) -> String {
    format!(
        "- name: crm
  module: http
  config:
    endpoint_identity: conformance-crm-v1
    credential_identity: conformance-crm-oauth
    base_url: {{ value_from_env: PROVIDER_BASE_URL }}
    oauth2:
      holder: person
      connect: person
      authorization_endpoint: http://127.0.0.1:9/authorize
      token_endpoint: {token_url}
      redirect_uri: {PUBLIC}/connect/crm/callback
      client_id: {{ value_from_env: PROVIDER_CLIENT_ID }}
      scopes: [read]
  operations:
{}- name: ledger
  module: http
  config:
    endpoint_identity: conformance-ledger-v1
    credential_identity: conformance-ledger-oauth
    base_url: {{ value_from_env: PROVIDER_BASE_URL }}
    oauth2:
      authorization_endpoint: http://127.0.0.1:9/authorize
      token_endpoint: {token_url}
      redirect_uri: http://127.0.0.1:9/callback
      client_id: {{ value_from_env: PROVIDER_CLIENT_ID }}
      scopes: [read]
  operations:
{}",
        operation("push_contact", CONTACTS),
        operation("post_entry", ENTRIES)
    )
}

/// A process with one request state calling `connector`.
fn process(name: &str, connector: &str, operation: &str) -> String {
    process_scoped(name, connector, operation, "")
}

/// [`process`], its idempotency scoped by `scope`: `crm_owned_sync` scopes
/// it by the starter's user id, which puts the person variable in the
/// process's required caller session whoever starts it.
fn process_scoped(name: &str, connector: &str, operation: &str, scope: &str) -> String {
    format!(
        "- name: {name}
  kind: process
  version: 1
  source: default
  permissions: [{{ role: user }}]
  input: [{{ name: request_id, type: uuid! }}]
  output: [{{ name: status, type: string! }}]
  idempotency: {{ key: {{ input: request_id }}{scope} }}
  start_at: call
  states:
    - id: call
      request:
        connector: {connector}
        operation: {operation}
        input: {{ contact_id: {{ input: request_id }} }}
        idempotency_key: {{ stable: {{ run: id, state: call }} }}
        timeout: {{ schedule_to_start: 5s, start_to_close: 3s }}
        retry:
          retry_on: [transport, timeout, http_429, http_5xx]
          max_attempts: 3
          initial_interval: 100ms
          max_interval: 1s
          jitter: deterministic_full
        next: done
        on_error:
          routes: [{{ kinds: [authentication], next: no_account }}]
          fallback: {{ next: failed }}
    - id: done
      output: {{ values: {{ status: {{ state: call, field: status }} }} }}
    - id: no_account
      fail: {{ code: no_account, message: the account the request needs is not there }}
    - id: failed
      fail: {{ code: failed, message: the request failed }}
"
    )
}

fn command(name: &str, process: &str) -> String {
    format!(
        "- name: {name}
  source: default
  permissions: [{{ role: user }}]
  arguments: [{{ name: request_id, type: uuid! }}]
  steps: []
  result: {{ request_id: {{ arg: request_id }} }}
  idempotency: {{ key: {{ argument: request_id }}, scope: command, retention: 1d }}
  effects:
    - start_process:
        process: {process}
        input: {{ request_id: {{ arg: request_id }} }}
        idempotency_key: {{ argument: request_id }}
"
    )
}

/// The tracked tables: `ticket`, whose insert starts `crm_sync` through an
/// event trigger's `invoke` bound to the row's owner, in an untenanted
/// deployment; the tenant registry `shop` in a tenanted one.
fn databases_yaml(tenanted: bool) -> String {
    let tables = if tenanted {
        "    - table: { schema: public, name: shop }
      select_permissions:
        - role: user
          permission: { columns: '*', filter: {} }
"
    } else {
        "    - table: { schema: public, name: ticket }
      event_triggers:
        - name: on_ticket
          definition: { enable_manual: false, insert: { columns: '*' } }
          retry_conf: { num_retries: 0 }
          invoke:
            command: start_crm_owned_sync
            session:
              role: user
              vars: { x-donat-user-id: { column: owner } }
            arguments:
              request_id: { column: id }
"
    };
    format!(
        "- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
{tables}"
    )
}

/// The deployment's metadata directory, which the engine serves and the
/// deploy-time commands are pointed at.
fn deployment(label: &str, token_url: &str, tenanted: bool) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dist_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    let mut files = vec![
        ("version.yaml", "version: 3\n".to_string()),
        // An MCP surface the deployment publishes through `mcp.yaml`, as
        // every engine tool is: nothing of its own, and the engine's
        // `describe_my_connections` for a role that may start `crm_sync`.
        ("mcp.yaml", "tools: []\n".to_string()),
        ("databases/databases.yaml", databases_yaml(tenanted)),
        ("connectors.yaml", connectors_yaml(token_url)),
        (
            "flows.yaml",
            format!(
                "{}{}{}",
                process("crm_sync", "crm", "push_contact"),
                process_scoped(
                    "crm_owned_sync",
                    "crm",
                    "push_contact",
                    ", scope: [{ session_variable: X-Donat-User-Id }]",
                ),
                process("ledger_post", "ledger", "post_entry")
            ),
        ),
        (
            "commands.yaml",
            format!(
                "{}{}{}",
                command("start_crm_sync", "crm_sync"),
                command("start_crm_owned_sync", "crm_owned_sync"),
                command("start_ledger_post", "ledger_post")
            ),
        ),
    ];
    if tenanted {
        files.push(("tenancy.yaml", TENANCY.to_string()));
    }
    for (rel, text) in files {
        std::fs::write(dir.join(rel), text).unwrap();
    }
    dir
}

struct Stand {
    s: Running,
    dir: PathBuf,
    tokens: TokenEndpoint,
    provider: ProviderStub,
}

fn ok() -> ScriptedResponse {
    ScriptedResponse::ok(json!({ "status": "accepted" }))
}

/// A stand whose deployment-held `ledger` is authorized by an operator before
/// the engine first starts: it does not start without that row.
fn stand(label: &str, tenanted: bool, setup: &str) -> Stand {
    let tokens = token_endpoint();
    let provider = provider_stub::spawn();
    provider.set_default(CONTACTS, ok());
    provider.set_default(ENTRIES, ok());
    let dir = deployment(label, &tokens.url, tenanted);
    let metadata = donat_metadata::load_metadata_dir(&dir).expect("the deployment loads");
    // The untenanted deployment's trigger is one `donat validate` refuses
    // (see the last test), and `migrate` and the engine accept: what is
    // proved here is that the engine refuses the trigger's request anyway.
    let s = Suite::new(label)
        .initial_metadata(metadata)
        .with_migrations()
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("PROVIDER_CLIENT_ID", "client-1")
        .env("PROVIDER_BASE_URL", provider.base_url())
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .env("DONAT_EVENTS_POLL_SECONDS", "1")
        .start();
    database(&s)
        .batch_execute(setup)
        .expect("create the tables");
    let said = authorize(&s, &dir, "ledger", &[], "ledger");
    assert!(said.contains("subject        acct-ledger"), "{said}");
    Stand {
        s,
        dir,
        tokens,
        provider,
    }
}

fn database(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to the database")
}

/// A deploy-time command with what an operator's shell holds.
fn donat(s: &Running, dir: &Path) -> Command {
    let mut command = Command::new(engine_binary());
    command
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("PROVIDER_CLIENT_ID", "client-1")
        .env("PROVIDER_BASE_URL", "http://127.0.0.1:9")
        .arg("--metadata-dir")
        .arg(dir);
    command
}

/// `donat connector authorize --instance <instance> <extra>`, approved at the
/// stub provider as `code`. `crm`'s registered redirect is the engine's own
/// callback, so that is the address pasted back.
fn authorize(s: &Running, dir: &Path, instance: &str, extra: &[&str], code: &str) -> String {
    let mut command = donat(s, dir);
    command.args([
        "connector",
        "authorize",
        "--source",
        "default",
        "--instance",
        instance,
    ]);
    command.args(extra);
    if instance == "crm" {
        run_authorize_to(command, code, &format!("{PUBLIC}/connect/crm/callback"))
    } else {
        run_authorize(command, code)
    }
}

/// [`run_authorize`] for a registered redirect other than the stub's.
fn run_authorize_to(mut command: Command, code: &str, redirect: &str) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run donat connector authorize");
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut printed = String::new();
    let url = loop {
        let mut line = String::new();
        if stdout.read_line(&mut line).unwrap_or(0) == 0 {
            let mut stderr = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut stderr)
                .ok();
            panic!("authorize printed no URL:\n{printed}{stderr}");
        }
        printed.push_str(&line);
        if let Some(url) = line.trim().strip_prefix("http://127.0.0.1:9/authorize?") {
            break url.to_string();
        }
    };
    let state = crate::mcp_gateway_oauth::url_form(&url)
        .into_iter()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value)
        .expect("the authorization URL carries a state");
    writeln!(
        child.stdin.take().unwrap(),
        "{redirect}?code={code}&state={state}"
    )
    .unwrap();
    let mut rest = String::new();
    stdout.read_to_string(&mut rest).ok();
    printed.push_str(&rest);
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .ok();
    assert!(
        child.wait().expect("authorize exits").success(),
        "{printed}{stderr}"
    );
    printed
}

/// The headers of a call `person` makes as `user` (in `tenant`), through the
/// harness's authentication hook; no person at all for `None`.
fn as_person(person: Option<&str>, tenant: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![("X-Donat-Role".to_string(), "user".to_string())];
    if let Some(person) = person {
        headers.push(("X-Donat-User-Id".to_string(), person.to_string()));
    }
    if let Some(tenant) = tenant {
        headers.push(("X-Donat-Tenant-Id".to_string(), tenant.to_string()));
    }
    headers
}

/// Start a process through its command, as `headers`.
fn start(s: &Running, command: &str, request_id: &str, headers: &[(String, String)]) {
    let (status, body) = s.post(
        "/v1/graphql",
        &json!({
            "query": format!("mutation {{ {command}(request_id: \"{request_id}\") {{ request_id }} }}")
        }),
        headers,
    );
    assert_eq!(status, 200, "{body}");
    assert!(body.get("errors").is_none(), "{body}");
}

/// How the instance started with `request_id` ended: the state it stopped
/// in, and the activity error's sentence when its request failed.
fn ended(s: &Running, request_id: &str) -> (String, Option<String>) {
    let mut client = database(s);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let row = client
            .query_opt(
                "SELECT i.status, i.current_state,
                        (SELECT j.last_error_json ->> 'safe_message'
                           FROM donat.process_activity_jobs j
                          WHERE j.instance_id = i.id ORDER BY j.id DESC LIMIT 1)
                   FROM donat.process_instances i
                  WHERE i.input_json ->> 'request_id' = $1",
                &[&request_id],
            )
            .expect("poll the process instance");
        if let Some(row) = row
            && row.get::<_, String>(0) != "running"
        {
            return (row.get(1), row.get(2));
        }
        assert!(
            Instant::now() < deadline,
            "the process started with {request_id} did not end"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The `Authorization` of each request the provider received at `path`.
fn sent_as(provider: &ProviderStub, path: &str) -> Vec<String> {
    provider
        .calls_for(path)
        .iter()
        .map(|call| call.header("authorization").unwrap_or("").to_string())
        .collect()
}

fn mcp_tools(s: &Running, headers: &[(String, String)]) -> Vec<String> {
    let (status, body) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        headers,
    );
    assert_eq!(status, 200, "{body}");
    body["result"]["tools"]
        .as_array()
        .expect("a tool list")
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect()
}

fn my_connections(s: &Running, headers: &[(String, String)]) -> Json {
    let (status, body) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": "describe_my_connections", "arguments": {} } }),
        headers,
    );
    assert_eq!(status, 200, "{body}");
    body["result"]["structuredContent"].clone()
}

fn credentials(s: &Running) -> Vec<(String, String, String)> {
    database(s)
        .query(
            "SELECT instance, holder_tenant, holder FROM donat.connector_credential ORDER BY 1, 2, 3",
            &[],
        )
        .expect("read the credentials")
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

const REQUESTS: [&str; 8] = [
    "550e8400-e29b-41d4-a716-446655440301",
    "550e8400-e29b-41d4-a716-446655440302",
    "550e8400-e29b-41d4-a716-446655440303",
    "550e8400-e29b-41d4-a716-446655440304",
    "550e8400-e29b-41d4-a716-446655440305",
    "550e8400-e29b-41d4-a716-446655440306",
    "550e8400-e29b-41d4-a716-446655440307",
    "550e8400-e29b-41d4-a716-446655440308",
];

#[test]
fn a_process_calls_with_the_account_of_the_person_who_started_it() {
    let Stand {
        s,
        dir,
        tokens,
        provider,
    } = stand(
        "connector_person_accounts",
        false,
        "CREATE TABLE public.ticket (id uuid PRIMARY KEY, owner text NOT NULL)",
    );

    // An operator connects alice's own account; bob connects none.
    let said = authorize(&s, &dir, "crm", &["--holder", "alice"], "alice");
    assert!(said.contains("holder         alice"), "{said}");
    assert!(!said.contains("tok-alice"), "no token is printed: {said}");
    // A per-person instance is never authorized as the deployment's account,
    // nor a deployment's per person.
    let refused = donat(&s, &dir)
        .args([
            "connector",
            "authorize",
            "--source",
            "default",
            "--instance",
            "crm",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run donat");
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("pass `--holder <person>`"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let refused = donat(&s, &dir)
        .args([
            "connector",
            "authorize",
            "--source",
            "default",
            "--instance",
            "ledger",
            "--holder",
            "alice",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run donat");
    assert!(!refused.status.success());
    // Listing says whose each row is, and that nothing is missing: a person
    // who has not connected is not a missing credential.
    let listed = donat(&s, &dir)
        .args(["connector", "credentials", "list", "--source", "default"])
        .output()
        .expect("run donat");
    assert!(listed.status.success(), "{listed:?}");
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(
        listed.contains("http / crm\n  holder         alice"),
        "{listed}"
    );
    assert!(
        listed.contains("http / ledger\n  holder         the deployment"),
        "{listed}"
    );

    // Alice starts the process: the provider receives her own token.
    start(
        &s,
        "start_crm_sync",
        REQUESTS[0],
        &as_person(Some("alice"), None),
    );
    assert_eq!(ended(&s, REQUESTS[0]), ("done".to_string(), None));
    assert_eq!(sent_as(&provider, CONTACTS), ["Bearer tok-alice-1"]);

    // Bob starts it unconnected: nothing is sent, and the process takes its
    // `on_error` route with a sentence that says whose and where.
    start(
        &s,
        "start_crm_sync",
        REQUESTS[1],
        &as_person(Some("bob"), None),
    );
    assert_eq!(
        ended(&s, REQUESTS[1]),
        (
            "no_account".to_string(),
            Some(format!(
                "`bob`'s account at `crm` is not connected; connect it at {PUBLIC}/connect/crm"
            ))
        )
    );
    // A call that names no person has no account.
    start(&s, "start_crm_sync", REQUESTS[2], &as_person(None, None));
    const NOBODY: &str = "no person started this process, so there is no account at `crm`";
    assert_eq!(
        ended(&s, REQUESTS[2]),
        ("no_account".to_string(), Some(NOBODY.to_string()))
    );
    // Nor does a trigger's: the row names alice, whose account is connected,
    // and still nobody acted — even though `crm_owned_sync` keeps her id in
    // its caller session, because its idempotency is scoped by it.
    let _ = s.base_url();
    database(&s)
        .execute(
            "INSERT INTO public.ticket VALUES ($1::text::uuid, 'alice')",
            &[&REQUESTS[3]],
        )
        .expect("insert a ticket");
    assert_eq!(
        ended(&s, REQUESTS[3]),
        ("no_account".to_string(), Some(NOBODY.to_string()))
    );
    assert_eq!(
        sent_as(&provider, CONTACTS).len(),
        1,
        "nothing was sent for bob, for nobody, or for the trigger"
    );

    // A 401 costs one refresh and one replay, with the refreshed token.
    provider.script(CONTACTS, vec![ScriptedResponse::status(401), ok()]);
    start(
        &s,
        "start_crm_sync",
        REQUESTS[4],
        &as_person(Some("alice"), None),
    );
    assert_eq!(ended(&s, REQUESTS[4]), ("done".to_string(), None));
    assert_eq!(
        sent_as(&provider, CONTACTS)[1..],
        ["Bearer tok-alice-1", "Bearer tok-alice-2"]
    );

    // The deployment-held instance is unchanged: whoever starts it, and
    // nobody, it goes out as the deployment's account.
    start(
        &s,
        "start_ledger_post",
        REQUESTS[5],
        &as_person(Some("bob"), None),
    );
    assert_eq!(ended(&s, REQUESTS[5]), ("done".to_string(), None));
    start(&s, "start_ledger_post", REQUESTS[6], &as_person(None, None));
    assert_eq!(ended(&s, REQUESTS[6]), ("done".to_string(), None));
    assert_eq!(
        sent_as(&provider, ENTRIES),
        ["Bearer tok-ledger-1", "Bearer tok-ledger-1"]
    );

    // `describe_my_connections` answers each person for themselves.
    assert!(
        mcp_tools(&s, &as_person(Some("bob"), None))
            .contains(&"describe_my_connections".to_string())
    );
    assert_eq!(
        my_connections(&s, &as_person(Some("alice"), None)),
        json!({ "connections": [{
            "name": "crm",
            "connected": true,
            "connected_as": "acct-alice",
            "connect_url": format!("{PUBLIC}/connect/crm"),
            "used_by": ["crm_sync", "crm_owned_sync"],
        }] })
    );
    assert_eq!(
        my_connections(&s, &as_person(Some("bob"), None)),
        json!({ "connections": [{
            "name": "crm",
            "connected": false,
            "connect_url": format!("{PUBLIC}/connect/crm"),
            "used_by": ["crm_sync", "crm_owned_sync"],
        }] })
    );
    // A role that starts no such process is not offered it.
    let auditor = vec![
        ("X-Donat-Role".to_string(), "auditor".to_string()),
        ("X-Donat-User-Id".to_string(), "alice".to_string()),
    ];
    let (_, body) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        &auditor,
    );
    assert!(
        !body.to_string().contains("describe_my_connections"),
        "{body}"
    );

    // Carol connects her own account, signed in to the engine: the address
    // an agent sends her to asks on the Connections screen first.
    let carol = signed_in(&s, "carol", "user", None);
    let (status, to) = crate::mcp_gateway_connect::browse(&s, "/connect/crm", Some(&carol));
    assert_eq!(
        (status, to.as_deref()),
        (303, Some("/agent/connections?confirm=crm"))
    );
    let state = started(&s, &tokens, "crm", &carol, "c-carol");
    assert_eq!(
        returned(
            &s,
            "crm",
            Some(&carol),
            &format!("code=c-carol&state={state}")
        ),
        "/agent/connections?connected=crm"
    );
    assert!(
        tokens
            .proven
            .lock()
            .unwrap()
            .contains(&"c-carol".to_string()),
        "the exchange proved PKCE"
    );
    start(
        &s,
        "start_crm_sync",
        REQUESTS[7],
        &as_person(Some("carol"), None),
    );
    assert_eq!(ended(&s, REQUESTS[7]), ("done".to_string(), None));
    assert_eq!(
        sent_as(&provider, CONTACTS).last().map(String::as_str),
        Some("Bearer tok-c-carol-1")
    );
    assert_eq!(
        credentials(&s),
        [
            ("crm".to_string(), String::new(), "alice".to_string()),
            ("crm".to_string(), String::new(), "carol".to_string()),
            ("ledger".to_string(), String::new(), String::new()),
        ]
    );

    // Disconnecting removes only carol's own row, from this origin only.
    assert_eq!(
        post_from(
            &s,
            "/connect/crm/disconnect",
            Some(&carol),
            Some("https://elsewhere.example")
        )
        .0,
        403
    );
    assert_eq!(
        post_from(&s, "/connect/crm/disconnect", Some(&carol), Some(PUBLIC)).0,
        204
    );
    assert_eq!(
        credentials(&s),
        [
            ("crm".to_string(), String::new(), "alice".to_string()),
            ("ledger".to_string(), String::new(), String::new()),
        ]
    );
    // A deployment-held instance has no connect route.
    assert_eq!(
        crate::mcp_gateway_connect::browse(&s, "/connect/ledger", Some(&carol)).0,
        404
    );

    // An operator revokes one person's row by name.
    let revoked = donat(&s, &dir)
        .args([
            "connector",
            "credentials",
            "revoke",
            "--source",
            "default",
            "--instance",
            "crm",
            "--holder",
            "alice",
        ])
        .output()
        .expect("run donat");
    assert!(revoked.status.success(), "{revoked:?}");
    assert_eq!(
        credentials(&s),
        [("ledger".to_string(), String::new(), String::new())]
    );
}

/// One person id in two tenants holds two accounts: a process alice starts
/// in each tenant uses that tenant's.
#[test]
fn a_person_s_account_is_their_account_in_the_tenant_they_started_it_in() {
    let Stand {
        s, dir, provider, ..
    } = stand("connector_person_accounts_tenanted", true, TENANTED_TABLES);
    authorize(
        &s,
        &dir,
        "crm",
        &["--holder", "alice", "--tenant", "alpha"],
        "alpha",
    );
    authorize(
        &s,
        &dir,
        "crm",
        &["--holder", "alice", "--tenant", "beta"],
        "beta",
    );
    assert_eq!(
        credentials(&s),
        [
            ("crm".to_string(), "alpha".to_string(), "alice".to_string()),
            ("crm".to_string(), "beta".to_string(), "alice".to_string()),
            ("ledger".to_string(), String::new(), String::new()),
        ]
    );
    start(
        &s,
        "start_crm_sync",
        REQUESTS[0],
        &as_person(Some("alice"), Some("beta")),
    );
    assert_eq!(ended(&s, REQUESTS[0]), ("done".to_string(), None));
    start(
        &s,
        "start_crm_sync",
        REQUESTS[1],
        &as_person(Some("alice"), Some("alpha")),
    );
    assert_eq!(ended(&s, REQUESTS[1]), ("done".to_string(), None));
    assert_eq!(
        sent_as(&provider, CONTACTS),
        ["Bearer tok-beta-1", "Bearer tok-alpha-1"]
    );
}

/// `donat validate` refuses what can only ever fail: a trigger whose
/// `invoke` starts a process that calls an instance held per person, and a
/// `connect: person` instance the engine cannot send people back to.
#[test]
fn validate_refuses_a_trigger_that_could_never_have_a_person() {
    let s = Suite::new("connector_person_accounts_validate").start();
    let tokens = token_endpoint();
    let dir = deployment("connector_person_accounts_validate", &tokens.url, false);
    let validate = |dir: &Path, login: bool| {
        let mut command = Command::new(engine_binary());
        command
            .args(["validate", "--metadata-dir"])
            .arg(dir)
            .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
            .env("DONAT_DATABASE_URL", s.db_url())
            .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
            .env("PROVIDER_CLIENT_ID", "client-1")
            .env("PROVIDER_BASE_URL", "http://127.0.0.1:9");
        if login {
            command
                .env("DONAT_AUTH_PUBLIC_URL", PUBLIC)
                .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY);
        }
        let output = command.output().expect("run donat validate");
        (
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    };
    database(&s)
        .batch_execute("CREATE TABLE public.ticket (id uuid PRIMARY KEY, owner text NOT NULL)")
        .expect("create the table");
    let (ok, said) = validate(&dir, true);
    assert!(!ok, "{said}");
    assert!(
        said.contains("event trigger 'on_ticket': command 'start_crm_owned_sync' starts process 'crm_owned_sync', whose state 'call' calls connector instance 'crm' with the account of the person who started it; a trigger is nobody, so it would never be called"),
        "{said}"
    );
    // Without the engine's own login, nobody can connect themselves.
    let (ok, said) = validate(&dir, false);
    assert!(!ok, "{said}");
    assert!(
        said.contains("connectors[crm] lets each person connect their own account (connect: person), which needs the engine's own sign-in"),
        "{said}"
    );
}
