//! A person connects their own account at a company MCP server, signed in to
//! the engine in their browser, with no operator (ADR api-surfaces/033).
//!
//! Driven against the real binary: people sign in through the engine's own
//! login, start at `/connect/<upstream>`, are sent to a stub provider, and come
//! back to `/connect/<upstream>/callback` with the code; the token endpoint is
//! a stub. An agent's call that finds the person not connected asks them, in
//! URL mode, to connect.

use std::collections::HashSet;
use std::process::Command;
use std::sync::{Arc, Mutex};

use donat_conformance::browser::{client, cookie_pair, location, query_of};
use donat_conformance::{Running, Suite, engine_binary};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

use crate::mcp_gateway_oauth::{
    CREDENTIAL_KEY, Seen, TokenEndpoint, mcp_stub, pin, searched_as, token_endpoint,
};

/// The engine's public URL as these suites configure it. It is only ever
/// compared and printed, never dialled.
const PUBLIC: &str = "http://127.0.0.1:0";
const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";

fn oauth2(upstream: &str, token_url: &str, connect: &str) -> String {
    format!(
        "      oauth2:
        holder: person
        connect: {connect}
        authorization_endpoint: http://127.0.0.1:9/authorize
        token_endpoint: {token_url}
        redirect_uri: {PUBLIC}/connect/{upstream}/callback
        client_id: {{ value_from_env: UPSTREAM_CLIENT_ID }}
        scopes: [read]
"
    )
}

/// `jira` and `docs` are connected by each person; `wiki` by an operator.
fn mcp_yaml(base: &str, token_url: &str) -> String {
    let upstream = |name: &str, connect: &str| {
        format!(
            "  - name: {name}
    url: {base}/{name}/mcp
    transport: streamable_http
    credential:
{}    tools:
      - {{ upstream: search, name: {name}_search, reads_only: true, permissions: [user] }}
",
            oauth2(name, token_url, connect)
        )
    };
    format!(
        "upstreams:\n{}{}{}",
        upstream("jira", "person"),
        upstream("docs", "person"),
        upstream("wiki", "operator")
    )
}

struct Stand {
    s: Running,
    tokens: TokenEndpoint,
    seen: Seen,
}

fn stand(name: &str) -> Stand {
    let tokens = token_endpoint();
    let valid: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(
        ["tok-alice-1", "tok-bob-1", "tok-alice-2"]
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
        serde_yaml::from_str::<McpMetadata>(&mcp_yaml(&base, &tokens.url))
            .expect("mcp.yaml parses"),
    );
    for upstream in ["jira", "docs", "wiki"] {
        s.add_metadata_file(
            &format!("mcp_upstreams/{upstream}.yaml"),
            &pin(upstream, &base),
        );
    }
    Stand { s, tokens, seen }
}

/// Invite `user_id` as `user` and accept the invitation: the engine's own
/// session cookie, as a browser holds it.
fn signed_in(s: &Running, user_id: &str) -> String {
    let output = Command::new(engine_binary())
        .args([
            "auth",
            "invite",
            "--email",
            &format!("{user_id}@example.test"),
            "--role",
            "user",
            "--user-id",
            user_id,
        ])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC)
        .output()
        .expect("run donat auth invite");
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
        .json(&json!({ "password": "correct horse battery staple" }))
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
fn browse(s: &Running, path: &str, cookie: Option<&str>) -> (u16, Option<String>) {
    let mut request = client().get(format!("{}{path}", s.base_url()));
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    let response = request.send().expect("the engine responds");
    let status = response.status().as_u16();
    let to = (status == 303).then(|| location(&response));
    (status, to)
}

/// Start connecting `upstream` as `cookie`: the `state` the provider will
/// carry back.
fn started(s: &Running, upstream: &str, cookie: &str) -> String {
    let (status, to) = browse(s, &format!("/connect/{upstream}"), Some(cookie));
    assert_eq!(status, 303);
    let to = to.expect("a location");
    assert!(to.starts_with("http://127.0.0.1:9/authorize?"), "{to}");
    let query = query_of(&to);
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert!(query.contains_key("code_challenge"), "{to}");
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some(format!("http%3A%2F%2F127.0.0.1%3A0%2Fconnect%2F{upstream}%2Fcallback").as_str())
    );
    query.get("state").cloned().expect("a state")
}

/// The provider sending `cookie`'s browser back to `upstream`'s callback.
fn returned(s: &Running, upstream: &str, cookie: Option<&str>, query: &str) -> String {
    let (status, to) = browse(s, &format!("/connect/{upstream}/callback?{query}"), cookie);
    assert_eq!(status, 303, "{upstream} {query}");
    to.expect("a location")
}

fn credentials(s: &Running) -> Vec<(String, String, String)> {
    postgres::Client::connect(s.db_url(), postgres::NoTls)
        .expect("connect to the database")
        .query(
            "SELECT instance, holder_tenant, holder FROM donat.connector_credential ORDER BY 1, 3",
            &[],
        )
        .expect("read the credentials")
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

fn mcp_call(s: &Running, cookie: &str, tool: &str) -> Json {
    let (status, resp) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": tool, "arguments": { "query": "x" } } }),
        &[("Cookie".to_string(), cookie.to_string())],
    );
    assert_eq!(status, 200, "{resp}");
    resp["result"].clone()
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

const BOB_NOT_CONNECTED: &str = "your account at `jira` is not connected; connect it at http://127.0.0.1:0/connect/jira, then call `jira_search` again. Nothing was sent to `jira`.";

#[test]
fn a_person_connects_their_own_account_and_nobody_elses() {
    let Stand { s, tokens, seen } = stand("mcp_gateway_connect");
    let alice = signed_in(&s, "alice");
    let bob = signed_in(&s, "bob");

    // Nobody signed in is sent to sign in, and back here afterwards.
    assert_eq!(
        browse(&s, "/connect/jira", None),
        (303, Some("/login?redirect=%2Fconnect%2Fjira".to_string()))
    );

    // Alice starts; another person cannot finish her flow, nor can she finish
    // it at another upstream, and neither attempt spends it.
    let state = started(&s, "jira", &alice);
    assert_eq!(
        returned(&s, "jira", Some(&bob), &format!("code=alice&state={state}")),
        "/agent/servers?connect_error=invalid_state"
    );
    assert_eq!(
        returned(
            &s,
            "docs",
            Some(&alice),
            &format!("code=alice&state={state}")
        ),
        "/agent/servers?connect_error=invalid_state"
    );
    assert_eq!(
        returned(&s, "jira", None, &format!("code=alice&state={state}")),
        "/agent/servers?connect_error=signed_out"
    );
    assert!(credentials(&s).is_empty(), "nothing was written");
    assert!(
        tokens.grants.lock().unwrap().is_empty(),
        "no code was exchanged"
    );

    // Alice finishes: her token, for her, in her (empty) tenant, only.
    assert_eq!(
        returned(
            &s,
            "jira",
            Some(&alice),
            &format!("code=alice&state={state}")
        ),
        "/agent/servers?connected=jira"
    );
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
            &format!("code=alice&state={state}")
        ),
        "/agent/servers?connect_error=invalid_state"
    );

    // An expired state is refused, and swept.
    let late = started(&s, "jira", &bob);
    let mut database = postgres::Client::connect(s.db_url(), postgres::NoTls).unwrap();
    database
        .execute(
            "UPDATE donat.upstream_connect SET expires_at = now() - interval '1 minute'",
            &[],
        )
        .unwrap();
    assert_eq!(
        returned(&s, "jira", Some(&bob), &format!("code=bob&state={late}")),
        "/agent/servers?connect_error=invalid_state"
    );
    let pending: i64 = database
        .query_one("SELECT count(*) FROM donat.upstream_connect", &[])
        .unwrap()
        .get(0);
    assert_eq!(pending, 0, "expired connections are swept");

    // A provider's refusal comes back as its code, and nothing else.
    let refused = started(&s, "jira", &bob);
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
        "searched as tok-alice-1"
    );

    // Bob's client cannot be sent to a URL: he is told where to go, and
    // nothing is sent.
    let sent = seen.lock().unwrap().len();
    let told = mcp_call(&s, &bob, "jira_search");
    assert_eq!(told["isError"], json!(true), "{told}");
    assert_eq!(told["content"][0]["text"], json!(BOB_NOT_CONNECTED));
    let form_only = modern_call(&s, &bob, json!({ "form": {} }), None);
    assert_eq!(form_only["content"][0]["text"], json!(BOB_NOT_CONNECTED));

    // A client that can be: asked, in URL mode, to connect.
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
    let state = started(&s, "jira", &bob);
    assert_eq!(
        returned(&s, "jira", Some(&bob), &format!("code=bob&state={state}")),
        "/agent/servers?connected=jira"
    );
    let answered = modern_call(
        &s,
        &bob,
        json!({ "url": {} }),
        Some(json!({ "connect": { "action": "accept" } })),
    );
    assert_eq!(searched_as(&answered), "searched as tok-bob-1");

    // What the agent is told about its person's own accounts.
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
    assert_eq!(
        of("jira")["connect_url"],
        json!("http://127.0.0.1:0/connect/jira")
    );
    assert_eq!(of("docs")["connected"], json!(false));
    assert_eq!(of("wiki")["connected"], json!(false));
    assert!(of("wiki").get("connect_url").is_none(), "{}", of("wiki"));

    // Disconnecting is a page on this origin's, and removes only your own.
    let disconnect = |origin: Option<&str>| {
        let mut request = client()
            .post(format!("{}/connect/jira/disconnect", s.base_url()))
            .header("cookie", &alice);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        request
            .send()
            .expect("the engine responds")
            .status()
            .as_u16()
    };
    assert_eq!(disconnect(None), 403);
    assert_eq!(disconnect(Some("https://elsewhere.example")), 403);
    assert_eq!(
        credentials(&s).len(),
        2,
        "a refused disconnect removes nothing"
    );
    assert_eq!(disconnect(Some(PUBLIC)), 204);
    assert_eq!(
        credentials(&s),
        [("jira".to_string(), String::new(), "bob".to_string())]
    );
    assert_eq!(
        mcp_call(&s, &alice, "jira_search")["content"][0]["text"],
        json!(BOB_NOT_CONNECTED)
    );

    // The journal says what happened, and holds no code, state or token.
    let journal: Vec<(String, String)> = database
        .query(
            "SELECT kind, detail::text FROM donat.auth_event \
             WHERE kind LIKE 'upstream%' ORDER BY event_id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let kinds: Vec<&str> = journal.iter().map(|(kind, _)| kind.as_str()).collect();
    for kind in [
        "upstream_connect_started",
        "upstream_connected",
        "upstream_connect_refused",
        "upstream_disconnected",
    ] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    for (_, detail) in &journal {
        assert!(
            !detail.contains("tok-") && !detail.contains(&state) && !detail.contains("code"),
            "{detail}"
        );
    }
}

#[test]
fn an_upstream_an_operator_connects_has_no_connect_routes() {
    let Stand { s, .. } = stand("mcp_gateway_connect_operator");
    let alice = signed_in(&s, "alice");
    assert_eq!(browse(&s, "/connect/wiki", Some(&alice)).0, 404);
    assert_eq!(
        browse(&s, "/connect/wiki/callback?code=x&state=y", Some(&alice)).0,
        404
    );
    let disconnected = client()
        .post(format!("{}/connect/wiki/disconnect", s.base_url()))
        .header("cookie", &alice)
        .header("origin", PUBLIC)
        .send()
        .expect("the engine responds");
    assert_eq!(disconnected.status().as_u16(), 404);
    assert_eq!(browse(&s, "/connect/nowhere", Some(&alice)).0, 404);
}
