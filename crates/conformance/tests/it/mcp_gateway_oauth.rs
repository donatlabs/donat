//! A company MCP server called with an OAuth2 access token (spec 021 §3, ADR
//! api-surfaces/028): the deployment's own account, or — `holder: person` —
//! the account of the person the verified session names.
//!
//! Every token here is obtained the way an operator obtains one: `donat
//! connector authorize`, against a stub token endpoint, with the redirect
//! pasted back on standard input. The engine then sends the holder's token as
//! `Authorization: Bearer`, refreshes it on use when it has expired or the
//! server refuses it, and refuses a person who has not connected without
//! sending anything.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use donat_conformance::{Running, Suite, engine_binary};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

/// A sealing key for this suite only (32 bytes of base64).
const CREDENTIAL_KEY: &str = "dGhpcyBpcyBhIGNvbmZvcm1hbmNlIHRlc3Qga2V5ISE=";

/// One HTTP request: request line, lower-cased headers, body.
type Request = (String, Vec<(String, String)>, Vec<u8>);

/// One HTTP request read off a socket.
fn read_request(stream: &std::net::TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).ok()?;
    let mut headers = Vec::new();
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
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
    reader.read_exact(&mut body).ok()?;
    Some((request_line, headers, body))
}

fn respond(mut stream: std::net::TcpStream, status: &str, extra: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A token endpoint: the code `C` buys `tok-C-1` with refresh token `ref-C`
/// and account `acct-C`; each refresh with `ref-C` buys the next `tok-C-n`.
/// Every grant it answered, as `(grant_type, code or refresh token)`.
struct TokenEndpoint {
    url: String,
    grants: Arc<Mutex<Vec<(String, String)>>>,
}

fn token_endpoint() -> TokenEndpoint {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the token endpoint");
    let url = format!("http://{}/oauth/token", listener.local_addr().unwrap());
    let grants: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let record = grants.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let Some((_, _, body)) = read_request(&stream) else {
                continue;
            };
            let form: Vec<(String, String)> = url_form(&String::from_utf8_lossy(&body));
            let field = |name: &str| {
                form.iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default()
            };
            let grant_type = field("grant_type");
            let answer = match grant_type.as_str() {
                "authorization_code" => {
                    let code = field("code");
                    record
                        .lock()
                        .unwrap()
                        .push((grant_type.clone(), code.clone()));
                    json!({
                        "access_token": format!("tok-{code}-1"),
                        "refresh_token": format!("ref-{code}"),
                        "token_type": "Bearer",
                        "expires_in": 3600,
                        "scope": "read",
                        "sub": format!("acct-{code}"),
                    })
                }
                "refresh_token" => {
                    let refresh = field("refresh_token");
                    let mut grants = record.lock().unwrap();
                    grants.push((grant_type.clone(), refresh.clone()));
                    let holder = refresh.trim_start_matches("ref-").to_string();
                    let issued = grants
                        .iter()
                        .filter(|(_, value)| value == &refresh || value == &holder)
                        .count();
                    json!({
                        "access_token": format!("tok-{holder}-{issued}"),
                        "token_type": "Bearer",
                        "expires_in": 3600,
                        "scope": "read",
                    })
                }
                _ => {
                    respond(
                        stream,
                        "400 Bad Request",
                        "",
                        r#"{"error":"unsupported_grant_type"}"#,
                    );
                    continue;
                }
            };
            respond(stream, "200 OK", "", &answer.to_string());
        }
    });
    TokenEndpoint { url, grants }
}

fn url_form(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (decode(key), decode(value)))
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.replace('+', " ").into_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Every request the MCP stub saw: path, JSON-RPC method, `Authorization`.
type Seen = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

/// An MCP server at `/jira/mcp` and `/wiki/mcp` that answers only the bearer
/// tokens in `valid`, and whose `search` tool says which token it was called
/// with.
fn mcp_stub(valid: Arc<Mutex<HashSet<String>>>) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the MCP stub");
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let Some((request_line, headers, body)) = read_request(&stream) else {
                continue;
            };
            let path = request_line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_string();
            let message: Json = serde_json::from_slice(&body).unwrap_or(Json::Null);
            let method = message["method"].as_str().unwrap_or_default().to_string();
            let authorization = headers
                .iter()
                .find(|(name, _)| name == "authorization")
                .map(|(_, value)| value.clone());
            record
                .lock()
                .unwrap()
                .push((path, method.clone(), authorization.clone()));
            let token = authorization
                .as_deref()
                .and_then(|value| value.strip_prefix("Bearer "))
                .unwrap_or_default()
                .to_string();
            if !valid.lock().unwrap().contains(&token) {
                respond(stream, "401 Unauthorized", "", "");
                continue;
            }
            if method == "notifications/initialized" {
                respond(stream, "202 Accepted", "", "");
                continue;
            }
            let result = match method.as_str() {
                "initialize" => json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "stub", "version": "1.0" }
                }),
                "tools/list" => json!({ "tools": [
                    { "name": "search", "description": format!("Search, listed as {token}."),
                      "inputSchema": { "type": "object" } }
                ] }),
                "tools/call" => json!({
                    "content": [{ "type": "text", "text": format!("searched as {token}") }]
                }),
                _ => json!({}),
            };
            respond(
                stream,
                "200 OK",
                "mcp-session-id: s-1\r\n",
                &json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }).to_string(),
            );
        }
    });
    (base, seen)
}

fn oauth2(holder: &str, token_url: &str) -> String {
    format!(
        "      oauth2:
        holder: {holder}
        authorization_endpoint: http://127.0.0.1:9/authorize
        token_endpoint: {token_url}
        redirect_uri: http://127.0.0.1:9/callback
        client_id: {{ value_from_env: UPSTREAM_CLIENT_ID }}
        scopes: [read]
"
    )
}

fn mcp_yaml(base: &str, token_url: &str) -> String {
    format!(
        "\
upstreams:
  - name: jira
    url: {base}/jira/mcp
    transport: streamable_http
    credential:
{jira}    tools:
      - {{ upstream: search, name: jira_search, reads_only: true, permissions: [user] }}
  - name: wiki
    url: {base}/wiki/mcp
    transport: streamable_http
    credential:
{wiki}    tools:
      - {{ upstream: search, name: wiki_search, reads_only: true, permissions: [user] }}
",
        jira = oauth2("person", token_url),
        wiki = oauth2("deployment", token_url),
    )
}

fn pin(upstream: &str, base: &str) -> String {
    format!(
        "upstream: {upstream}\nurl: {base}/{upstream}/mcp\npinned_at: 2026-11-30T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: search\n    description: Search.\n    input_schema: {{ type: object }}\n"
    )
}

/// The metadata directory the deploy-time commands are pointed at: the same
/// `mcp.yaml` and pins the engine serves, and the `default` source.
fn cli_metadata(label: &str, base: &str, token_url: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dist_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("mcp_upstreams")).unwrap();
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(
        dir.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: []\n",
    )
    .unwrap();
    std::fs::write(dir.join("mcp.yaml"), mcp_yaml(base, token_url)).unwrap();
    for upstream in ["jira", "wiki"] {
        std::fs::write(
            dir.join(format!("mcp_upstreams/{upstream}.yaml")),
            pin(upstream, base),
        )
        .unwrap();
    }
    dir
}

/// A deploy-time command with what an operator's shell holds: the source's
/// database, the sealing key and the client id.
fn donat_command(s: &Running) -> Command {
    let mut command = Command::new(engine_binary());
    command
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1");
    command
}

fn donat(s: &Running, dir: &Path) -> Command {
    let mut command = donat_command(s);
    command.arg("--metadata-dir").arg(dir);
    command
}

/// `donat connector authorize` as an operator runs it: read the URL it
/// prints, approve as `code`, paste the redirect back. Returns what it said.
fn authorize(s: &Running, dir: &Path, instance: &str, holder: Option<&str>, code: &str) -> String {
    let mut command = donat(s, dir);
    command.args([
        "connector",
        "authorize",
        "--source",
        "default",
        "--instance",
        instance,
    ]);
    if let Some(holder) = holder {
        command.args(["--holder", holder]);
    }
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
    let state = url_form(&url)
        .into_iter()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value)
        .expect("the authorization URL carries a state");
    writeln!(
        child.stdin.take().unwrap(),
        "http://127.0.0.1:9/callback?code={code}&state={state}"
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
    let status = child.wait().expect("authorize exits");
    assert!(status.success(), "authorize failed:\n{printed}{stderr}");
    printed
}

fn as_person(person: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![("X-Donat-Role".to_string(), "user".to_string())];
    if let Some(person) = person {
        headers.push(("X-Donat-User-Id".to_string(), person.to_string()));
    }
    headers
}

fn call(s: &Running, tool: &str, person: Option<&str>) -> Json {
    let (status, resp) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": tool, "arguments": { "query": "x" } } }),
        &as_person(person),
    );
    assert_eq!(status, 200, "{resp}");
    resp["result"].clone()
}

/// What the upstream answered: the token it was called with.
fn searched_as(result: &Json) -> String {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["content"][1]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

const NOT_CONNECTED: &str = "your account at `jira` is not connected, or it was refused; ask whoever operates this deployment to connect it (`donat connector authorize --instance jira --holder <your id>`). Nothing was sent to `jira`.";

#[test]
fn an_upstream_is_called_with_the_deployments_token_or_the_persons_own() {
    let tokens = token_endpoint();
    let valid: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(
        ["tok-dep-1", "tok-alice-1", "tok-alice-2", "tok-bob-1"]
            .into_iter()
            .map(String::from)
            .collect(),
    ));
    let (base, seen) = mcp_stub(valid.clone());

    let s = Suite::new("mcp_gateway_oauth")
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1")
        .start();
    let dir = cli_metadata("mcp_gateway_oauth", &base, &tokens.url);

    // The operator connects the deployment's account, and two people connect
    // their own, each signing in as themselves.
    let said = authorize(&s, &dir, "wiki", None, "dep");
    assert!(said.contains("subject        acct-dep"), "{said}");
    assert!(!said.contains("tok-dep"), "no token is printed: {said}");
    let said = authorize(&s, &dir, "jira", Some("alice"), "alice");
    assert!(said.contains("holder         alice"), "{said}");
    authorize(&s, &dir, "jira", Some("bob"), "bob");

    // A per-person upstream is never authorized as the deployment's account,
    // nor the deployment's per person.
    let refused = donat(&s, &dir)
        .args([
            "connector",
            "authorize",
            "--source",
            "default",
            "--instance",
            "jira",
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
            "wiki",
            "--holder",
            "alice",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run donat");
    assert!(!refused.status.success());

    let listed = donat(&s, &dir)
        .args(["connector", "credentials", "list", "--source", "default"])
        .output()
        .expect("run donat");
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(
        listed.contains("mcp / wiki\n  holder         the deployment"),
        "{listed}"
    );
    assert!(
        listed.contains("mcp / jira\n  holder         alice"),
        "{listed}"
    );
    assert!(
        listed.contains("mcp / jira\n  holder         bob"),
        "{listed}"
    );

    // `donat mcp pin` lists each upstream once with a stored token: the
    // deployment's, or the account of a person who has connected.
    let pinned = |upstream: &str, holder: Option<&str>| {
        let mut command = donat_command(&s);
        command
            .args(["mcp", "pin", "--metadata-dir"])
            .arg(&dir)
            .args(["--upstream", upstream]);
        if let Some(holder) = holder {
            command.args(["--holder", holder]);
        }
        command.output().expect("run donat mcp pin")
    };
    let refused = pinned("jira", None);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("pass `--holder <person>`"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    for (upstream, holder, listed_as) in [
        ("wiki", None, "tok-dep-1"),
        ("jira", Some("alice"), "tok-alice-1"),
    ] {
        let output = pinned(upstream, holder);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let written = std::fs::read_to_string(dir.join(format!("mcp_upstreams/{upstream}.yaml")))
            .expect("the pinned catalog");
        assert!(
            written.contains(&format!("Search, listed as {listed_as}.")),
            "{written}"
        );
    }

    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&mcp_yaml(&base, &tokens.url))
            .expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pin("jira", &base));
    s.add_metadata_file("mcp_upstreams/wiki.yaml", &pin("wiki", &base));

    // The listing says whose account a tool uses.
    let (_, listed) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &as_person(Some("alice")),
    );
    let description = |name: &str| {
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == json!(name))
            .map(|tool| tool["description"].clone())
            .unwrap_or_else(|| panic!("{name} is listed: {listed}"))
    };
    assert_eq!(
        description("jira_search"),
        json!("Search. (From `jira`.) Uses your own account at `jira`.")
    );
    assert_eq!(description("wiki_search"), json!("Search. (From `wiki`.)"));

    // The deployment's token, as a bearer, for anyone given the tool.
    assert_eq!(
        searched_as(&call(&s, "wiki_search", Some("alice"))),
        "searched as tok-dep-1"
    );

    // Each person's own token for their own call.
    assert_eq!(
        searched_as(&call(&s, "jira_search", Some("alice"))),
        "searched as tok-alice-1"
    );
    assert_eq!(
        searched_as(&call(&s, "jira_search", Some("bob"))),
        "searched as tok-bob-1"
    );

    // A person who never connected, and a session naming nobody, are refused
    // in one sentence, and nothing reaches the upstream.
    let before = seen.lock().unwrap().len();
    for person in [Some("carol"), None] {
        let refused = call(&s, "jira_search", person);
        assert_eq!(refused["isError"], json!(true), "{refused}");
        assert_eq!(refused["content"][0]["text"], json!(NOT_CONNECTED));
    }
    assert_eq!(seen.lock().unwrap().len(), before, "nothing was sent");

    // An expired token is refreshed on use, through the stored refresh token,
    // and the new one is what is sent.
    let mut database =
        postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to the database");
    database
        .execute(
            "UPDATE donat.connector_credential SET access_expires_at = now() - interval '1 hour' \
             WHERE holder = 'alice'",
            &[],
        )
        .expect("expire alice's token");
    assert_eq!(
        searched_as(&call(&s, "jira_search", Some("alice"))),
        "searched as tok-alice-2"
    );
    assert!(
        tokens
            .grants
            .lock()
            .unwrap()
            .contains(&("refresh_token".to_string(), "ref-alice".to_string())),
        "the refresh went through the token endpoint"
    );
    // Bob's token was not touched by Alice's refresh.
    assert_eq!(
        searched_as(&call(&s, "jira_search", Some("bob"))),
        "searched as tok-bob-1"
    );

    // A token the server stops accepting is refreshed once and the call
    // replayed once with the new one.
    {
        let mut valid = valid.lock().unwrap();
        valid.remove("tok-bob-1");
        valid.insert("tok-bob-2".to_string());
    }
    assert_eq!(
        searched_as(&call(&s, "jira_search", Some("bob"))),
        "searched as tok-bob-2"
    );

    // Nothing of the caller's session reached the upstream; every request
    // carried exactly the holder's bearer.
    for (path, _, authorization) in seen.lock().unwrap().iter() {
        let authorization = authorization.as_deref().unwrap_or_default();
        if path.starts_with("/wiki") {
            assert_eq!(authorization, "Bearer tok-dep-1");
        } else {
            assert!(
                [
                    "Bearer tok-alice-1",
                    "Bearer tok-alice-2",
                    "Bearer tok-bob-1",
                    "Bearer tok-bob-2"
                ]
                .contains(&authorization),
                "{authorization}"
            );
        }
    }

    // Revoking one person's credential disconnects that person only.
    let revoked = donat(&s, &dir)
        .args([
            "connector",
            "credentials",
            "revoke",
            "--source",
            "default",
            "--instance",
            "jira",
            "--holder",
            "bob",
        ])
        .output()
        .expect("run donat");
    assert!(
        revoked.status.success(),
        "{}",
        String::from_utf8_lossy(&revoked.stderr)
    );
    assert_eq!(
        call(&s, "jira_search", Some("bob"))["content"][0]["text"],
        json!(NOT_CONNECTED)
    );
    assert_eq!(
        searched_as(&call(&s, "jira_search", Some("alice"))),
        "searched as tok-alice-2"
    );
}

#[test]
fn a_deployment_held_upstream_without_a_credential_does_not_start() {
    let tokens = token_endpoint();
    let (base, _) = mcp_stub(Arc::default());
    let s = Suite::new("mcp_gateway_oauth_unauthorized")
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1")
        .start();
    let dir = cli_metadata("mcp_gateway_oauth_unauthorized", &base, &tokens.url);
    // The engine refuses to serve: the deployment's account at `wiki` was
    // never connected. Nobody has connected at `jira` either, which is no
    // reason to stop: a person-held upstream needs nobody to have connected.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let log = std::env::temp_dir().join(format!(
        "dist_mcp_gateway_oauth_boot_{}.log",
        std::process::id()
    ));
    let child = Command::new(engine_binary())
        .args(["--port", &port.to_string(), "--metadata-dir"])
        .arg(&dir)
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1")
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log).unwrap())
        .spawn()
        .expect("run donat");
    // The exit is what is waited on; the bound only stops an engine that
    // wrongly started from serving forever.
    let pid = child.id().to_string();
    let (exited, exit) = std::sync::mpsc::channel();
    let mut child = child;
    std::thread::spawn(move || {
        let _ = exited.send(child.wait());
    });
    let Ok(status) = exit.recv_timeout(std::time::Duration::from_secs(120)) else {
        let _ = Command::new("kill").arg(&pid).status();
        panic!("the engine served without the deployment's credential at `wiki`");
    };
    assert!(!status.expect("wait for donat").success());
    let said = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        said.contains(
            "upstream `wiki` is called with the deployment's own OAuth2 account, which has no \
             stored credential"
        ),
        "{said}"
    );
    assert!(!said.contains("`jira`"), "{said}");
}
