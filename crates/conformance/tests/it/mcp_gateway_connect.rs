//! A person connects their own account at a company MCP server, signed in to
//! the engine in their browser, with no operator (ADR api-surfaces/033).
//!
//! Driven against the real binary: people sign in through the engine's own
//! login, are sent from `GET /connect/<upstream>` to the panel's confirmation
//! page, start with the form's `POST /connect/<upstream>`, are sent to a stub
//! provider, and come back to `/connect/<upstream>/callback` with the code.
//! The stub token endpoint checks PKCE and the redirect the way a provider
//! does. An agent's call that finds the person not connected asks them, in
//! URL mode, to connect.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use donat_conformance::browser::{client, cookie_pair, location, query_of};
use donat_conformance::{Running, Suite, VALIDATE_SESSION_ENV, engine_binary};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

use crate::mcp_gateway_oauth::{
    CREDENTIAL_KEY, Seen, TENANCY, TENANTED_TABLES, TokenEndpoint, mcp_stub, pin, refused_boot,
    searched_as, token_endpoint,
};

/// The engine's public URL as these suites configure it. It is only ever
/// compared and printed, never dialled.
pub(crate) const PUBLIC: &str = "http://127.0.0.1:0";
pub(crate) const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";
const PASSWORD: &str = "correct horse battery staple";

fn oauth2(upstream: &str, token_url: &str, connect: &str) -> String {
    format!(
        "      oauth2:
        holder: person
        connect: {connect}
        authorization_endpoint: http://127.0.0.1:9/authorize
        token_endpoint: {token_url}
        revocation_endpoint: {token_url}
        redirect_uri: {PUBLIC}/connect/{upstream}/callback
        client_id: {{ value_from_env: UPSTREAM_CLIENT_ID }}
        scopes: [read]
"
    )
}

fn upstream_yaml(base: &str, token_url: &str, name: &str, connect: &str, role: &str) -> String {
    format!(
        "  - name: {name}
    url: {base}/{name}/mcp
    transport: streamable_http
    credential:
{}    tools:
      - {{ upstream: search, name: {name}_search, reads_only: true, permissions: [{role}] }}
",
        oauth2(name, token_url, connect)
    )
}

/// `jira` and `docs` are connected by each person; `wiki` by an operator.
fn mcp_yaml(base: &str, token_url: &str) -> String {
    format!(
        "upstreams:\n{}{}{}",
        upstream_yaml(base, token_url, "jira", "person", "user"),
        upstream_yaml(base, token_url, "docs", "person", "user"),
        upstream_yaml(base, token_url, "wiki", "operator", "user")
    )
}

struct Stand {
    s: Running,
    tokens: TokenEndpoint,
    seen: Seen,
}

fn stand(name: &str, mcp: impl Fn(&str, &str) -> String, upstreams: &[&str]) -> Stand {
    let tokens = token_endpoint();
    let valid: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(
        [
            "tok-c-alice-1",
            "tok-c-bob-1",
            "tok-c-alpha-1",
            "tok-c-beta-1",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
    ));
    let (base, seen) = mcp_stub(valid);
    let s = Suite::new(name)
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1")
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&mcp(&base, &tokens.url)).expect("mcp.yaml parses"),
    );
    for upstream in upstreams {
        s.add_metadata_file(
            &format!("mcp_upstreams/{upstream}.yaml"),
            &pin(upstream, &base),
        );
    }
    Stand { s, tokens, seen }
}

/// Invite `user_id` as `role` (in `tenant`, where given) and accept the
/// invitation: the engine's own session cookie, as a browser holds it.
pub(crate) fn signed_in(s: &Running, user_id: &str, role: &str, tenant: Option<&str>) -> String {
    let mut invite = Command::new(engine_binary());
    invite
        .args([
            "auth",
            "invite",
            "--email",
            &format!("{user_id}@example.test"),
            "--role",
            role,
            "--user-id",
            user_id,
        ])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC);
    if let Some(tenant) = tenant {
        invite.args(["--tenant", tenant]);
    }
    let output = invite.output().expect("run donat auth invite");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    let id = printed
        .lines()
        .find_map(|line| line.strip_prefix("invitation: "))
        .and_then(|link| link.rsplit_once('/'))
        .map(|(_, id)| id.to_string())
        .unwrap_or_else(|| panic!("an invitation link in {printed:?}"));
    let accepted = client()
        .post(format!("{}/auth/invitation/{id}", s.base_url()))
        .json(&json!({ "password": PASSWORD }))
        .send()
        .expect("the engine responds");
    assert_eq!(
        accepted.status().as_u16(),
        200,
        "the invitation is accepted"
    );
    cookie_pair(&accepted, "donat_session").expect("accepting signs the person in")
}

/// `GET path` as the browser of `cookie` (or of nobody), redirects not
/// followed: the status and where it points.
pub(crate) fn browse(s: &Running, path: &str, cookie: Option<&str>) -> (u16, Option<String>) {
    let mut request = client().get(format!("{}{path}", s.base_url()));
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    let response = request.send().expect("the engine responds");
    let status = response.status().as_u16();
    let to = (status == 303).then(|| location(&response));
    (status, to)
}

/// `POST path` as the browser of `cookie`, from a page at `origin`: the status
/// and where it points.
pub(crate) fn post_from(
    s: &Running,
    path: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
) -> (u16, Option<String>) {
    let mut request = client()
        .post(format!("{}{path}", s.base_url()))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("");
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let response = request.send().expect("the engine responds");
    let status = response.status().as_u16();
    let to = (status == 303).then(|| location(&response));
    (status, to)
}

fn database(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to the database")
}

fn pending(s: &Running) -> i64 {
    database(s)
        .query_one("SELECT count(*) FROM donat.upstream_connect", &[])
        .unwrap()
        .get(0)
}

/// Start connecting `upstream` as `cookie`, as the panel's confirmation form
/// does, to be approved as `code`: the `state` the provider will carry back.
/// The token endpoint is told what the exchange of `code` must prove.
pub(crate) fn started(
    s: &Running,
    tokens: &TokenEndpoint,
    upstream: &str,
    cookie: &str,
    code: &str,
) -> String {
    let (status, to) = post_from(
        s,
        &format!("/connect/{upstream}"),
        Some(cookie),
        Some(PUBLIC),
    );
    assert_eq!(status, 303);
    let to = to.expect("a location");
    assert!(to.starts_with("http://127.0.0.1:9/authorize?"), "{to}");
    let query = query_of(&to);
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let callback = format!("{PUBLIC}/connect/{upstream}/callback");
    let encoded = format!("http%3A%2F%2F127.0.0.1%3A0%2Fconnect%2F{upstream}%2Fcallback");
    assert_eq!(query.get("redirect_uri"), Some(&encoded), "{to}");
    tokens.expect(code, &query["code_challenge"], &callback);
    query.get("state").cloned().expect("a state")
}

/// The provider sending `cookie`'s browser back to `upstream`'s callback.
pub(crate) fn returned(s: &Running, upstream: &str, cookie: Option<&str>, query: &str) -> String {
    let (status, to) = browse(s, &format!("/connect/{upstream}/callback?{query}"), cookie);
    assert_eq!(status, 303, "{upstream} {query}");
    to.expect("a location")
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

fn mcp_call_with(s: &Running, headers: &[(String, String)], tool: &str) -> Json {
    let (status, resp) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": tool, "arguments": { "query": "x" } } }),
        headers,
    );
    assert_eq!(status, 200, "{resp}");
    resp["result"].clone()
}

fn mcp_call(s: &Running, cookie: &str, tool: &str) -> Json {
    mcp_call_with(s, &[("Cookie".to_string(), cookie.to_string())], tool)
}

/// A modern `tools/call` from a client whose elicitation modes are `modes`,
/// with `responses` as its `inputResponses`.
fn modern_call(s: &Running, cookie: &str, modes: Json, responses: Option<Json>) -> Json {
    let mut params = json!({
        "name": "jira_search",
        "arguments": { "query": "x" },
        "_meta": { "io.modelcontextprotocol/clientCapabilities": { "elicitation": modes } }
    });
    if let Some(responses) = responses {
        params["inputResponses"] = responses;
    }
    let (status, body, _) = s.post_modern(
        "tools/call",
        params,
        &[("Cookie".to_string(), cookie.to_string())],
    );
    assert_eq!(status, 200, "{body}");
    body["result"].clone()
}

const NOT_CONNECTED: &str = "your account at `jira` is not connected; connect it at http://127.0.0.1:0/connect/jira, then call `jira_search` again. Nothing was sent to `jira`.";

#[test]
fn a_person_connects_their_own_account_and_nobody_elses() {
    let Stand { s, tokens, seen } =
        stand("mcp_gateway_connect", mcp_yaml, &["jira", "docs", "wiki"]);
    let alice = signed_in(&s, "alice", "user", None);
    let bob = signed_in(&s, "bob", "user", None);
    let mut states = Vec::new();

    // The address an agent sends its person to writes nothing: signed in, on
    // to the page that names them and asks; nobody signed in, to sign in.
    assert_eq!(
        browse(&s, "/connect/jira", Some(&alice)),
        (303, Some("/agent/servers?confirm=jira".to_string()))
    );
    assert_eq!(
        browse(&s, "/connect/jira", None),
        (303, Some("/login?redirect=%2Fconnect%2Fjira".to_string()))
    );
    assert_eq!(pending(&s), 0, "asking starts nothing");

    // Starting is a page on this origin's: another site's form, or a request
    // that names no origin, is refused and stores nothing.
    for origin in [Some("https://elsewhere.example"), None] {
        assert_eq!(post_from(&s, "/connect/jira", Some(&alice), origin).0, 403);
    }
    assert_eq!(pending(&s), 0);
    // From this origin with nobody signed in: sign in first.
    assert_eq!(
        post_from(&s, "/connect/jira", None, Some(PUBLIC)),
        (303, Some("/login?redirect=%2Fconnect%2Fjira".to_string()))
    );

    // One flow per person and upstream: starting again replaces the first.
    let first = started(&s, &tokens, "jira", &alice, "c-alice-old");
    let state = started(&s, &tokens, "jira", &alice, "c-alice");
    states.extend([first.clone(), state.clone()]);
    assert_eq!(pending(&s), 1);
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&alice),
            &format!("code=c-alice-old&state={first}")
        ),
        "/agent/servers?connect_error=invalid_state"
    );

    // Another person cannot finish her flow, nor can she at another upstream,
    // nor can a browser signed in as nobody; none of these spends it.
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&bob),
            &format!("code=c-alice&state={state}")
        ),
        "/agent/servers?connect_error=invalid_state"
    );
    assert_eq!(
        returned(
            &s,
            "docs",
            Some(&alice),
            &format!("code=c-alice&state={state}")
        ),
        "/agent/servers?connect_error=invalid_state"
    );
    assert_eq!(
        returned(&s, "jira", None, &format!("code=c-alice&state={state}")),
        "/agent/servers?connect_error=signed_out"
    );
    assert!(credentials(&s).is_empty(), "nothing was written");
    assert!(
        tokens.grants.lock().unwrap().is_empty(),
        "no code was exchanged"
    );

    // Alice finishes: the provider saw the verifier of her challenge and the
    // callback she started with, and her token is stored for her only.
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&alice),
            &format!("code=c-alice&state={state}")
        ),
        "/agent/servers?connected=jira"
    );
    assert_eq!(*tokens.proven.lock().unwrap(), ["c-alice"]);
    assert_eq!(
        credentials(&s),
        [("jira".to_string(), String::new(), "alice".to_string())]
    );
    // A state is spent once.
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&alice),
            &format!("code=c-alice&state={state}")
        ),
        "/agent/servers?connect_error=invalid_state"
    );

    // An expired state is refused, and swept.
    let late = started(&s, &tokens, "jira", &bob, "c-bob-late");
    states.push(late.clone());
    database(&s)
        .execute(
            "UPDATE donat.upstream_connect SET expires_at = now() - interval '1 minute'",
            &[],
        )
        .unwrap();
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&bob),
            &format!("code=c-bob-late&state={late}")
        ),
        "/agent/servers?connect_error=invalid_state"
    );
    assert_eq!(pending(&s), 0, "expired connections are swept");

    // A provider's refusal comes back as its code, and nothing else.
    let refused = started(&s, &tokens, "jira", &bob, "c-bob-refused");
    states.push(refused.clone());
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&bob),
            &format!("error=access_denied%3Cb%3E&state={refused}")
        ),
        "/agent/servers?connect_error=provider_access_deniedb"
    );

    // Alice's agent now calls with her own account.
    assert_eq!(
        searched_as(&mcp_call(&s, &alice, "jira_search")),
        "searched as tok-c-alice-1"
    );

    // Bob's client cannot be sent to a URL: he is told where to go, and
    // nothing is sent.
    let sent = seen.lock().unwrap().len();
    let told = mcp_call(&s, &bob, "jira_search");
    assert_eq!(told["isError"], json!(true), "{told}");
    assert_eq!(told["content"][0]["text"], json!(NOT_CONNECTED));
    let form_only = modern_call(&s, &bob, json!({ "form": {} }), None);
    assert_eq!(form_only["content"][0]["text"], json!(NOT_CONNECTED));

    // A client that can be: asked, in URL mode, to connect, at the address
    // that writes nothing.
    let asked = modern_call(&s, &bob, json!({ "url": {} }), None);
    assert_eq!(asked["resultType"], json!("input_required"), "{asked}");
    let request = &asked["inputRequests"]["connect"];
    assert_eq!(request["method"], json!("elicitation/create"));
    assert_eq!(request["params"]["mode"], json!("url"));
    assert_eq!(
        request["params"]["url"],
        json!("http://127.0.0.1:0/connect/jira")
    );
    assert_eq!(
        request["params"]["message"],
        json!("Connect your account at `jira`, then I will try again.")
    );
    assert!(
        request["params"]["elicitationId"]
            .as_str()
            .is_some_and(|id| !id.is_empty()),
        "{request}"
    );
    assert_eq!(seen.lock().unwrap().len(), sent, "nothing was sent");

    // Bob connects; his client calls again with his answer, and it is made.
    let state = started(&s, &tokens, "jira", &bob, "c-bob");
    states.push(state.clone());
    assert_eq!(
        returned(&s, "jira", Some(&bob), &format!("code=c-bob&state={state}")),
        "/agent/servers?connected=jira"
    );
    let answered = modern_call(
        &s,
        &bob,
        json!({ "url": {} }),
        Some(json!({ "connect": { "action": "accept" } })),
    );
    assert_eq!(searched_as(&answered), "searched as tok-c-bob-1");

    // What the agent is told about its person's own accounts, including which
    // provider account is bound.
    let (_, described) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": "describe_upstreams", "arguments": {} } }),
        &[("Cookie".to_string(), alice.clone())],
    );
    let upstreams = described["result"]["structuredContent"]["upstreams"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let of = |name: &str| {
        upstreams
            .iter()
            .find(|upstream| upstream["name"] == json!(name))
            .cloned()
            .unwrap_or_else(|| panic!("{name} is described: {described}"))
    };
    assert_eq!(of("jira")["account"], json!("yours"));
    assert_eq!(of("jira")["connected"], json!(true));
    assert_eq!(of("jira")["connected_as"], json!("acct-c-alice"));
    assert_eq!(
        of("jira")["connect_url"],
        json!("http://127.0.0.1:0/connect/jira")
    );
    assert_eq!(of("docs")["connected"], json!(false));
    assert!(of("docs").get("connected_as").is_none());
    assert_eq!(of("wiki")["connected"], json!(false));
    assert!(of("wiki").get("connect_url").is_none(), "{}", of("wiki"));

    // Disconnecting is a page on this origin's, and removes only your own.
    let disconnect =
        |origin: Option<&str>| post_from(&s, "/connect/jira/disconnect", Some(&alice), origin).0;
    assert_eq!(disconnect(None), 403);
    assert_eq!(disconnect(Some("https://elsewhere.example")), 403);
    assert_eq!(
        credentials(&s).len(),
        2,
        "a refused disconnect removes nothing"
    );
    assert_eq!(disconnect(Some(PUBLIC)), 204);
    // The provider was told first, with her refresh token, best-effort.
    assert!(
        tokens
            .grants
            .lock()
            .unwrap()
            .contains(&("revoke".to_string(), "ref-c-alice".to_string())),
        "the provider is told before the row goes"
    );
    assert_eq!(
        credentials(&s),
        [("jira".to_string(), String::new(), "bob".to_string())]
    );
    assert_eq!(
        mcp_call(&s, &alice, "jira_search")["content"][0]["text"],
        json!(NOT_CONNECTED)
    );

    // Refusals nobody signed in caused are journaled a bounded number of
    // times per network, however many there are.
    for _ in 0..30 {
        browse(&s, "/connect/jira", None);
        post_from(&s, "/connect/jira/disconnect", None, None);
    }

    // The journal says what happened, and holds no code, state or token: every
    // row's detail is scanned for every value this test used.
    let mut journal = database(&s);
    let rows: Vec<(String, Option<String>, String)> = journal
        .query(
            "SELECT kind, user_id, detail::text FROM donat.auth_event ORDER BY event_id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    for kind in [
        "upstream_connect_started",
        "upstream_connected",
        "upstream_connect_refused",
        "upstream_disconnected",
    ] {
        assert!(rows.iter().any(|(k, ..)| k == kind), "{kind} is journaled");
    }
    let anonymous = rows
        .iter()
        .filter(|(kind, user, _)| kind == "upstream_connect_refused" && user.is_none())
        .count();
    assert!(
        (1..=20).contains(&anonymous),
        "{anonymous} anonymous refusals journaled out of more than 60"
    );
    let codes = [
        "c-alice-old",
        "c-alice",
        "c-bob-late",
        "c-bob-refused",
        "c-bob",
    ];
    let secrets: Vec<String> = states
        .iter()
        .cloned()
        .chain(codes.iter().map(|code| code.to_string()))
        .chain(codes.iter().map(|code| format!("tok-{code}-1")))
        .chain(codes.iter().map(|code| format!("ref-{code}")))
        .collect();
    for (kind, _, detail) in &rows {
        for secret in &secrets {
            assert!(
                !detail.contains(secret.as_str()),
                "{kind}: {detail} holds {secret}"
            );
        }
    }
}

#[test]
fn an_upstream_an_operator_connects_has_no_connect_routes() {
    let Stand { s, .. } = stand(
        "mcp_gateway_connect_operator",
        mcp_yaml,
        &["jira", "docs", "wiki"],
    );
    let alice = signed_in(&s, "alice", "user", None);
    assert_connect_routes_absent(&s, "wiki", &alice);
    assert_connect_routes_absent(&s, "nowhere", &alice);
}

/// With the engine's login on and no upstream a person connects, none of the
/// routes exists at all.
#[test]
fn a_deployment_where_nobody_connects_themselves_has_no_connect_routes() {
    let operator_only = |base: &str, token_url: &str| {
        format!(
            "upstreams:\n{}",
            upstream_yaml(base, token_url, "wiki", "operator", "user")
        )
    };
    let Stand { s, .. } = stand("mcp_gateway_connect_none", operator_only, &["wiki"]);
    let alice = signed_in(&s, "alice", "user", None);
    assert_connect_routes_absent(&s, "wiki", &alice);
    assert_connect_routes_absent(&s, "jira", &alice);
}

fn assert_connect_routes_absent(s: &Running, upstream: &str, cookie: &str) {
    assert_eq!(
        browse(s, &format!("/connect/{upstream}"), Some(cookie)).0,
        404
    );
    assert_eq!(
        post_from(
            s,
            &format!("/connect/{upstream}"),
            Some(cookie),
            Some(PUBLIC)
        )
        .0,
        404
    );
    assert_eq!(
        browse(
            s,
            &format!("/connect/{upstream}/callback?code=x&state=y"),
            Some(cookie)
        )
        .0,
        404
    );
    assert_eq!(
        post_from(
            s,
            &format!("/connect/{upstream}/disconnect"),
            Some(cookie),
            Some(PUBLIC)
        )
        .0,
        404
    );
}

/// One person id in two tenants holds two accounts: each connects separately,
/// each call uses its own tenant's token.
#[test]
fn a_person_connects_separately_in_each_tenant() {
    let tokens = token_endpoint();
    let valid: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(
        ["tok-c-alpha-1", "tok-c-beta-1"]
            .into_iter()
            .map(String::from)
            .collect(),
    ));
    let (base, _) = mcp_stub(valid);
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_gateway_connect_tenanted_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("mcp_upstreams")).unwrap();
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    for (rel, text) in [
        ("version.yaml", "version: 3\n".to_string()),
        (
            "databases/databases.yaml",
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table: { schema: public, name: shop }\n      select_permissions:\n        - role: clerk\n          permission: { columns: '*', filter: {} }\n".to_string(),
        ),
        ("tenancy.yaml", TENANCY.to_string()),
        (
            "mcp.yaml",
            format!(
                "upstreams:\n{}",
                upstream_yaml(&base, &tokens.url, "jira", "person", "clerk")
            ),
        ),
        ("mcp_upstreams/jira.yaml", pin("jira", &base)),
    ] {
        std::fs::write(dir.join(rel), text).unwrap();
    }
    let metadata = donat_metadata::load_metadata_dir(&dir).expect("the deployment loads");
    let s = Suite::new("mcp_gateway_connect_tenanted")
        .initial_metadata(metadata)
        .with_migrations()
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1")
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .start();
    database(&s)
        .batch_execute(TENANTED_TABLES)
        .expect("create the registry");
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pin("jira", &base));

    // Alice, in alpha, connects.
    let in_alpha = signed_in(&s, "alice", "clerk", Some("alpha"));
    let state = started(&s, &tokens, "jira", &in_alpha, "c-alpha");
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&in_alpha),
            &format!("code=c-alpha&state={state}")
        ),
        "/agent/servers?connected=jira"
    );
    // Moved to beta (which ends her sessions), she signs in again and
    // connects there too: a second account, not a replacement.
    database(&s)
        .execute(
            "UPDATE donat.auth_user SET tenant_id = 'beta' WHERE user_id = 'alice'",
            &[],
        )
        .unwrap();
    let signed = client()
        .post(format!("{}/auth/login", s.base_url()))
        .json(&json!({ "email": "alice@example.test", "password": PASSWORD }))
        .send()
        .expect("the engine responds");
    assert_eq!(signed.status().as_u16(), 200);
    let in_beta = cookie_pair(&signed, "donat_session").expect("a session");
    let state = started(&s, &tokens, "jira", &in_beta, "c-beta");
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&in_beta),
            &format!("code=c-beta&state={state}")
        ),
        "/agent/servers?connected=jira"
    );
    assert_eq!(
        credentials(&s),
        [
            ("jira".to_string(), "alpha".to_string(), "alice".to_string()),
            ("jira".to_string(), "beta".to_string(), "alice".to_string()),
        ]
    );

    // Each call uses its own tenant's account.
    let as_alice_in = |tenant: &str| {
        vec![
            ("X-Donat-Role".to_string(), "clerk".to_string()),
            ("X-Donat-User-Id".to_string(), "alice".to_string()),
            ("X-Donat-Tenant-Id".to_string(), tenant.to_string()),
        ]
    };
    assert_eq!(
        searched_as(&mcp_call_with(&s, &as_alice_in("alpha"), "jira_search")),
        "searched as tok-c-alpha-1"
    );
    assert_eq!(
        searched_as(&mcp_call_with(&s, &as_alice_in("beta"), "jira_search")),
        "searched as tok-c-beta-1"
    );
    assert_eq!(
        searched_as(&mcp_call(&s, &in_beta, "jira_search")),
        "searched as tok-c-beta-1"
    );
}

/// A deployment of `jira` with `connect: person` and `redirect`.
fn misconfigured(label: &str, redirect: &str) -> (PathBuf, String) {
    let tokens = token_endpoint();
    let (base, _) = mcp_stub(Arc::default());
    let dir = std::env::temp_dir().join(format!("dist_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("mcp_upstreams")).unwrap();
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    let mcp = format!(
        "upstreams:\n{}",
        upstream_yaml(&base, &tokens.url, "jira", "person", "user")
    )
    .replace(&format!("{PUBLIC}/connect/jira/callback"), redirect);
    for (rel, text) in [
        ("version.yaml", "version: 3\n".to_string()),
        (
            "databases/databases.yaml",
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: []\n".to_string(),
        ),
        ("mcp.yaml", mcp),
        ("mcp_upstreams/jira.yaml", pin("jira", &base)),
    ] {
        std::fs::write(dir.join(rel), text).unwrap();
    }
    (dir, base)
}

fn validate(dir: &Path, db: &str, login: bool) -> (bool, String) {
    let mut command = Command::new(engine_binary());
    command
        .args(["validate", "--metadata-dir"])
        .arg(dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", db)
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1");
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
}

/// `donat validate` refuses what `serve` would: `connect: person` without the
/// engine's login, or with a redirect that is not the engine's own callback.
#[test]
fn validate_and_serve_refuse_a_misconfigured_connect() {
    let s = Suite::new("mcp_gateway_connect_misconfigured").start();
    let (dir, _) = misconfigured(
        "mcp_gateway_connect_misconfigured",
        &format!("{PUBLIC}/connect/jira/callback"),
    );
    const NO_LOGIN: &str = "upstreams[jira] lets each person connect their own account (connect: person), which needs the engine's own sign-in: set DONAT_AUTH_PUBLIC_URL and DONAT_AUTH_SESSION_KEY";
    let (ok, said) = validate(&dir, s.db_url(), false);
    assert!(!ok, "validate passed:\n{said}");
    assert!(said.contains(NO_LOGIN), "{said}");
    let said = refused_boot(&dir, s.db_url(), "anonymous", "connect_no_login");
    assert!(said.contains(NO_LOGIN), "{said}");

    let (dir, _) = misconfigured(
        "mcp_gateway_connect_elsewhere",
        "http://127.0.0.1:0/oauth/jira",
    );
    let (ok, said) = validate(&dir, s.db_url(), true);
    assert!(!ok, "validate passed:\n{said}");
    assert!(
        said.contains(
            "upstreams[jira].credential.oauth2.redirect_uri must be `http://127.0.0.1:0/connect/jira/callback` with connect: person"
        ),
        "{said}"
    );
    // Configured right, it passes.
    let (dir, _) = misconfigured(
        "mcp_gateway_connect_right",
        &format!("{PUBLIC}/connect/jira/callback"),
    );
    let (ok, said) = validate(&dir, s.db_url(), true);
    assert!(ok, "{said}");
}
