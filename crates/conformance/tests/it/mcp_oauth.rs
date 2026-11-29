//! An agent's MCP client signing a person in, end to end.
//!
//! The client is told `401` at `/mcp`, discovers who issues tokens for the
//! endpoint, registers itself, sends the person to approve it, and exchanges
//! the code it gets back — with the PKCE verifier only it holds — for a token.
//! That token is a session of the person's: `/mcp` answers it under their one
//! role, and it ends when their row says so.
//!
//! Every hop is asserted by hand, the way a client would walk them, because
//! each is only worth anything if the last one works: a tool call answered as
//! the person, and nothing answered to anybody who skipped a step.

use base64::Engine as _;
use donat_conformance::browser::{client, cookie_pair, location, query_of};
use donat_conformance::{
    FixtureColumn, FixtureColumnType, Running, Suite, TableFixture, engine_binary,
};
use serde_json::{Value as Json, json};

const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";
const PUBLIC_URL: &str = "http://127.0.0.1:0";
const COOKIE: &str = "donat_session";
const PASSWORD: &str = "correct horse battery staple";
const REDIRECT: &str = "http://localhost:33418/callback";
/// RFC 8628 §3.4: the grant type a device polls the token endpoint with.
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// RFC 7636 appendix B: a verifier and the S256 challenge made from it.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

const NOTE_COLUMNS: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::BigInt,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "body",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

fn suite(name: &str, env: &[(&str, &str)]) -> Running {
    let mut suite = Suite::new(name)
        .no_authentication()
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY);
    for (key, value) in env {
        suite = suite.env(key, value);
    }
    let running = suite.start();
    running.install_table(&TableFixture {
        name: "note",
        columns: NOTE_COLUMNS,
        rows: vec![vec![json!(1), json!("visible to the operator")]],
        role: "operator",
        allow_aggregations: false,
        mutations: false,
    });
    running
}

fn database(suite: &Running) -> postgres::Client {
    postgres::Client::connect(suite.db_url(), postgres::NoTls).expect("connect to suite db")
}

/// Create a person with a password from the command line, and sign them in:
/// the session cookie a browser would hold.
fn signed_in(suite: &Running, base: &str, email: &str) -> String {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let run = |args: &[&str], stdin: Option<&str>| {
        let mut child = Command::new(engine_binary())
            .arg("auth")
            .args(args)
            .env("DONAT_DATABASE_URL", suite.db_url())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("running donat auth");
        if let Some(input) = stdin {
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(input.as_bytes())
                .expect("writing stdin");
        }
        let output = child.wait_with_output().expect("donat auth exits");
        assert!(
            output.status.success(),
            "donat auth {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run(&["user", "--email", email, "--role", "operator"], None);
    run(
        &["set-password", "--email", email, "--no-change-required"],
        Some(&format!("{PASSWORD}\n")),
    );
    let response = client()
        .post(format!("{base}/auth/login"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .expect("the engine responds");
    assert_eq!(response.status().as_u16(), 200);
    cookie_pair(&response, COOKIE).expect("a session")
}

/// One MCP request, as a client sends it.
fn mcp(
    base: &str,
    bearer: Option<&str>,
    method: &str,
    params: Json,
) -> reqwest::blocking::Response {
    let mut request = client()
        .post(format!("{base}/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }));
    if let Some(bearer) = bearer {
        request = request.bearer_auth(bearer);
    }
    request.send().expect("mcp responds")
}

fn body(response: reqwest::blocking::Response) -> Json {
    response.json::<Json>().expect("a JSON body")
}

/// Register a client, the way one introduces itself.
fn register(base: &str, redirect_uris: &[&str]) -> Json {
    let response = client()
        .post(format!("{base}/oauth/register"))
        .json(&json!({ "client_name": "Conformance Agent", "redirect_uris": redirect_uris }))
        .send()
        .expect("register responds");
    assert_eq!(response.status().as_u16(), 201, "registered");
    body(response)
}

fn authorization_query(client_id: &str, state: &str) -> String {
    format!(
        "response_type=code&client_id={client_id}&redirect_uri={}&code_challenge={CHALLENGE}\
         &code_challenge_method=S256&state={state}",
        REDIRECT.replace(':', "%3A").replace('/', "%2F")
    )
}

/// The person's answer on the consent screen, posted with their session.
fn decide(
    base: &str,
    session: Option<&str>,
    client_id: &str,
    approve: bool,
) -> reqwest::blocking::Response {
    let mut request = client()
        .post(format!("{base}/oauth/authorize"))
        .json(&json!({
            "response_type": "code",
            "client_id": client_id,
            "redirect_uri": REDIRECT,
            "code_challenge": CHALLENGE,
            "code_challenge_method": "S256",
            "state": "client-state",
            "approve": approve
        }));
    if let Some(session) = session {
        request = request.header(reqwest::header::COOKIE, session);
    }
    request.send().expect("authorize responds")
}

/// Approve, and return the code the client's address would receive.
fn approved_code(base: &str, session: &str, client_id: &str) -> String {
    let response = decide(base, Some(session), client_id, true);
    assert_eq!(response.status().as_u16(), 200, "approved");
    let redirect_to = body(response)["redirect_to"]
        .as_str()
        .expect("where to send the browser")
        .to_string();
    assert!(redirect_to.starts_with(REDIRECT), "{redirect_to}");
    let answer = query_of(&redirect_to);
    assert_eq!(
        answer.get("state").map(String::as_str),
        Some("client-state")
    );
    answer.get("code").expect("a code").clone()
}

fn exchange(base: &str, form: &[(&str, &str)]) -> reqwest::blocking::Response {
    client()
        .post(format!("{base}/oauth/token"))
        .form(form)
        .send()
        .expect("token responds")
}

fn code_exchange(
    base: &str,
    client_id: &str,
    code: &str,
    verifier: &str,
) -> reqwest::blocking::Response {
    exchange(
        base,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", client_id),
            ("redirect_uri", REDIRECT),
            ("code_verifier", verifier),
        ],
    )
}

/// The whole path a client walks, from being refused to being answered.
#[test]
fn a_client_goes_from_a_challenge_to_a_tool_call_answered_as_the_person() {
    let s = suite("mcp_oauth_flow", &[]);
    let base = s.base_url();

    // 1. Nothing authenticates the client: 401, and where to learn who does.
    let refused = mcp(&base, None, "initialize", json!({}));
    assert_eq!(refused.status().as_u16(), 401);
    let challenge = refused
        .headers()
        .get(reqwest::header::WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .expect("a challenge")
        .to_string();
    assert_eq!(
        challenge,
        format!("Bearer resource_metadata=\"{PUBLIC_URL}/.well-known/oauth-protected-resource\"")
    );

    // 2. Discovery: the endpoint names its authorization server, which says
    //    where everything else is.
    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        let resource = body(
            client()
                .get(format!("{base}{path}"))
                .send()
                .expect("metadata"),
        );
        assert_eq!(
            resource,
            json!({
                "resource": format!("{PUBLIC_URL}/mcp"),
                "authorization_servers": [PUBLIC_URL],
                "bearer_methods_supported": ["header"]
            })
        );
    }
    let server = body(
        client()
            .get(format!("{base}/.well-known/oauth-authorization-server"))
            .send()
            .expect("metadata"),
    );
    assert_eq!(
        server,
        json!({
            "issuer": PUBLIC_URL,
            "authorization_endpoint": format!("{PUBLIC_URL}/oauth/authorize"),
            "token_endpoint": format!("{PUBLIC_URL}/oauth/token"),
            "registration_endpoint": format!("{PUBLIC_URL}/oauth/register"),
            "revocation_endpoint": format!("{PUBLIC_URL}/oauth/revoke"),
            "revocation_endpoint_auth_methods_supported": ["none"],
            "device_authorization_endpoint": format!("{PUBLIC_URL}/oauth/device_authorization"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token", DEVICE_GRANT],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"]
        })
    );

    // 3. The client introduces itself. It is given an id and no secret.
    let registered = register(&base, &[REDIRECT]);
    let client_id = registered["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    assert_eq!(registered["token_endpoint_auth_method"], json!("none"));
    assert_eq!(
        registered["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    assert!(registered.get("client_secret").is_none());

    // 4. It sends the person to approve it. That request issues nothing: it
    //    hands the browser to the consent screen with the request intact.
    let query = authorization_query(&client_id, "client-state");
    let sent = client()
        .get(format!("{base}/oauth/authorize?{query}"))
        .send()
        .expect("authorize responds");
    assert_eq!(sent.status().as_u16(), 302);
    assert_eq!(location(&sent), format!("/connect?{query}"));
    // The screen is told who is asking and where the answer would go.
    let described = body(
        client()
            .get(format!("{base}/oauth/client?{query}"))
            .send()
            .expect("client responds"),
    );
    assert_eq!(
        described,
        json!({
            "client_name": "Conformance Agent",
            "redirect_address": "this computer (port 33418)"
        })
    );

    // 5. The person, signed in, approves; the client's address gets a code.
    let session = signed_in(&s, &base, "ada@example.test");
    let code = approved_code(&base, &session, &client_id);

    // 6. The code and the verifier become a token.
    let issued = code_exchange(&base, &client_id, &code, VERIFIER);
    assert_eq!(issued.status().as_u16(), 200);
    assert_eq!(
        issued
            .headers()
            .get(reqwest::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let issued = body(issued);
    assert_eq!(issued["token_type"], json!("Bearer"));
    assert_eq!(issued["expires_in"], json!(60 * 60));
    let access_token = issued["access_token"]
        .as_str()
        .expect("a token")
        .to_string();
    assert!(
        issued["refresh_token"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );

    // 7. And the endpoint that refused the client now answers it — as the
    //    person, under their role and no other.
    let initialized = mcp(
        &base,
        Some(&access_token),
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "conformance", "version": "0" }
        }),
    );
    assert_eq!(initialized.status().as_u16(), 200);
    let rows = body(mcp(
        &base,
        Some(&access_token),
        "tools/call",
        json!({ "name": "query", "arguments": { "table": "note", "columns": ["id", "body"] } }),
    ));
    assert_eq!(
        rows["result"]["structuredContent"]["rows"],
        json!([{ "id": 1, "body": "visible to the operator" }]),
        "{rows}"
    );
    // The same token is an ordinary session everywhere else too.
    let graphql = body(
        client()
            .post(format!("{base}/v1/graphql"))
            .bearer_auth(&access_token)
            .header("X-Donat-Role", "auditor")
            .json(&json!({ "query": "{ note { id } }" }))
            .send()
            .expect("graphql responds"),
    );
    assert_eq!(
        graphql["errors"][0]["extensions"]["code"],
        json!("access-denied"),
        "an approved client holds the person's one role and no other: {graphql}"
    );
}

/// A code works once, only with the verifier whose challenge was approved,
/// only for the client it was issued to, and only at the address it was sent
/// to. Every other attempt is refused the same way — and spends the code.
#[test]
fn a_code_is_redeemed_once_by_the_client_that_holds_its_verifier() {
    let s = suite("mcp_oauth_code", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let other_client = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let session = signed_in(&s, &base, "ada@example.test");

    let refused_as_invalid_grant = |response: reqwest::blocking::Response| {
        assert_eq!(response.status().as_u16(), 400);
        assert_eq!(body(response)["error"], json!("invalid_grant"));
    };

    // The wrong verifier — and the code is gone with the attempt.
    let code = approved_code(&base, &session, &client_id);
    refused_as_invalid_grant(code_exchange(
        &base,
        &client_id,
        &code,
        "another-verifier-of-a-perfectly-valid-length-000",
    ));
    refused_as_invalid_grant(code_exchange(&base, &client_id, &code, VERIFIER));

    // Another client presenting it.
    let code = approved_code(&base, &session, &client_id);
    refused_as_invalid_grant(code_exchange(&base, &other_client, &code, VERIFIER));

    // Another address.
    let code = approved_code(&base, &session, &client_id);
    refused_as_invalid_grant(exchange(
        &base,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", &client_id),
            ("redirect_uri", "http://localhost:33418/elsewhere"),
            ("code_verifier", VERIFIER),
        ],
    ));

    // Used properly, once — and never again.
    let code = approved_code(&base, &session, &client_id);
    assert_eq!(
        code_exchange(&base, &client_id, &code, VERIFIER)
            .status()
            .as_u16(),
        200
    );
    refused_as_invalid_grant(code_exchange(&base, &client_id, &code, VERIFIER));

    // A code somebody made up.
    refused_as_invalid_grant(code_exchange(&base, &client_id, "not-a-code", VERIFIER));
    // Nothing is stored that could be redeemed by reading the table.
    let stored: Vec<String> = database(&s)
        .query("select code_hash from donat.auth_code", &[])
        .expect("reading codes")
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert!(stored.is_empty(), "every code was spent: {stored:?}");
}

/// A code is issued only by a person, signed in, saying yes. A client cannot
/// approve itself, an unregistered one is not answered anywhere, and a code
/// is never sent to an address the client did not register.
#[test]
fn only_a_signed_in_person_approving_a_registered_client_issues_a_code() {
    let s = suite("mcp_oauth_consent", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let codes = |s: &Running| -> i64 {
        database(s)
            .query_one("select count(*) from donat.auth_code", &[])
            .expect("count")
            .get(0)
    };

    // Nobody signed in: no code, whatever the body says.
    let anonymous = decide(&base, None, &client_id, true);
    assert_eq!(anonymous.status().as_u16(), 401);
    assert_eq!(body(anonymous)["error"], json!("login_required"));

    let session = signed_in(&s, &base, "ada@example.test");

    // An application nobody registered is refused in place — sent nowhere.
    let unknown = "0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11";
    let sent = client()
        .get(format!(
            "{base}/oauth/authorize?{}",
            authorization_query(unknown, "s")
        ))
        .send()
        .expect("authorize responds");
    assert_eq!(sent.status().as_u16(), 400);
    assert!(sent.headers().get(reqwest::header::LOCATION).is_none());
    assert_eq!(
        decide(&base, Some(&session), unknown, true)
            .status()
            .as_u16(),
        400
    );

    // So is a registered one asking to be answered somewhere it did not name.
    let elsewhere = client()
        .get(format!(
            "{base}/oauth/authorize?response_type=code&client_id={client_id}\
             &redirect_uri=https%3A%2F%2Fevil.example%2Fcallback&code_challenge={CHALLENGE}\
             &code_challenge_method=S256"
        ))
        .send()
        .expect("authorize responds");
    assert_eq!(elsewhere.status().as_u16(), 400);
    assert!(elsewhere.headers().get(reqwest::header::LOCATION).is_none());

    // A request without PKCE is the client's mistake — and it is said here,
    // in place. Registering is open to anybody, so "a registered client's
    // address" is anybody's address: a browser is never sent to one before a
    // person has answered.
    let no_pkce = client()
        .get(format!(
            "{base}/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={}\
             &state=s",
            REDIRECT.replace(':', "%3A").replace('/', "%2F")
        ))
        .send()
        .expect("authorize responds");
    assert_eq!(no_pkce.status().as_u16(), 400);
    assert!(no_pkce.headers().get(reqwest::header::LOCATION).is_none());

    // A request that says a thing twice says two things: the engine and the
    // consent screen could each believe a different one, so neither is asked.
    let twice = format!(
        "{}&redirect_uri=https%3A%2F%2Fevil.example%2Fcallback",
        authorization_query(&client_id, "s")
    );
    for path in ["/oauth/authorize", "/oauth/client"] {
        let refused = client()
            .get(format!("{base}{path}?{twice}"))
            .send()
            .expect("the engine responds");
        assert_eq!(refused.status().as_u16(), 400, "{path}");
        assert!(refused.headers().get(reqwest::header::LOCATION).is_none());
    }
    assert_eq!(codes(&s), 0, "nothing above issued a code");

    // The person says no: the client is told, and still holds nothing.
    let declined = decide(&base, Some(&session), &client_id, false);
    assert_eq!(declined.status().as_u16(), 200);
    assert_eq!(
        body(declined)["redirect_to"],
        json!(format!("{REDIRECT}?error=access_denied&state=client-state"))
    );
    assert_eq!(codes(&s), 0);

    // A registration is refused an address a browser would run or leak a
    // code through.
    for refused in [
        json!({ "redirect_uris": [] }),
        json!({ "redirect_uris": ["http://example.com/callback"] }),
        json!({ "redirect_uris": ["javascript:alert(1)"] }),
        json!({ "redirect_uris": [REDIRECT, "https://example.com/cb#fragment"] }),
        // A scheme the platform gives a meaning of its own is not an
        // application's.
        json!({ "redirect_uris": ["mailto:somebody@example.com"] }),
        json!({ "redirect_uris": ["intent://callback"] }),
        // More addresses than any client has.
        json!({ "redirect_uris": [
            "https://a.example/1", "https://a.example/2", "https://a.example/3",
            "https://a.example/4", "https://a.example/5", "https://a.example/6"
        ] }),
    ] {
        let response = client()
            .post(format!("{base}/oauth/register"))
            .json(&refused)
            .send()
            .expect("register responds");
        assert_eq!(response.status().as_u16(), 400, "{refused}");
        assert_eq!(body(response)["error"], json!("invalid_redirect_uri"));
    }
}

/// An application's own scheme is somewhere a code may go: the reverse-domain
/// form native applications use, and the editors that register a bare word.
#[test]
fn an_applications_own_scheme_may_be_registered() {
    let s = suite("mcp_oauth_schemes", &[]);
    let base = s.base_url();
    let registered = register(
        &base,
        &[
            "com.example.agent:/oauth/callback",
            "cursor://anysphere.cursor-mcp/oauth/callback",
        ],
    );
    assert_eq!(
        registered["redirect_uris"],
        json!([
            "com.example.agent:/oauth/callback",
            "cursor://anysphere.cursor-mcp/oauth/callback"
        ])
    );
    // And the person is shown the whole of it.
    let described = body(
        client()
            .get(format!(
                "{base}/oauth/client?response_type=code&client_id={}\
                 &redirect_uri=cursor%3A%2F%2Fanysphere.cursor-mcp%2Foauth%2Fcallback\
                 &code_challenge={CHALLENGE}&code_challenge_method=S256",
                registered["client_id"].as_str().expect("a client id")
            ))
            .send()
            .expect("client responds"),
    );
    assert_eq!(
        described["redirect_address"],
        json!("cursor://anysphere.cursor-mcp/oauth/callback")
    );
}

/// The approval is the person's, given from the consent screen in their own
/// browser, and it cannot be given any other way: not by an application
/// holding their session, not by a page on another site, not by a form a page
/// could post without asking.
#[test]
fn an_approval_comes_from_the_persons_browser_on_the_consent_screen() {
    let s = suite("mcp_oauth_approval", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let session = signed_in(&s, &base, "ada@example.test");
    let token = session
        .split_once('=')
        .expect("a cookie pair")
        .1
        .to_string();
    let decision = json!({
        "response_type": "code",
        "client_id": client_id,
        "redirect_uri": REDIRECT,
        "code_challenge": CHALLENGE,
        "code_challenge_method": "S256",
        "state": "client-state",
        "approve": true
    });
    let authorize = format!("{base}/oauth/authorize");
    let codes = || -> i64 {
        database(&s)
            .query_one("select count(*) from donat.auth_code", &[])
            .expect("count")
            .get(0)
    };
    let login_required = |response: reqwest::blocking::Response, what: &str| {
        assert_eq!(response.status().as_u16(), 401, "{what}");
        assert_eq!(body(response)["error"], json!("login_required"), "{what}");
    };

    // The person's session held as a bearer is what an application holds. An
    // approved application approving the next one would need no person.
    login_required(
        client()
            .post(&authorize)
            .bearer_auth(&token)
            .json(&decision)
            .send()
            .expect("authorize responds"),
        "a bearer",
    );
    login_required(
        client()
            .post(&authorize)
            .header(reqwest::header::COOKIE, &session)
            .bearer_auth(&token)
            .json(&decision)
            .send()
            .expect("authorize responds"),
        "a bearer beside the cookie",
    );
    // A browser says where a request came from. Somewhere else is not the
    // consent screen, even carrying the person's cookie.
    login_required(
        client()
            .post(&authorize)
            .header(reqwest::header::COOKIE, &session)
            .header(reqwest::header::ORIGIN, "https://evil.example")
            .json(&decision)
            .send()
            .expect("authorize responds"),
        "another origin",
    );
    login_required(
        client()
            .post(&authorize)
            .header(reqwest::header::COOKIE, &session)
            .header("Sec-Fetch-Site", "cross-site")
            .json(&decision)
            .send()
            .expect("authorize responds"),
        "a cross-site request",
    );
    // What a page can post to another origin without asking — a form, or
    // text — is not read as a decision at all.
    let form = client()
        .post(&authorize)
        .header(reqwest::header::COOKIE, &session)
        .form(&[
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", REDIRECT),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("approve", "true"),
        ])
        .send()
        .expect("authorize responds");
    assert_eq!(form.status().as_u16(), 415);
    let text = client()
        .post(&authorize)
        .header(reqwest::header::COOKIE, &session)
        .header(reqwest::header::CONTENT_TYPE, "text/plain")
        .body(decision.to_string())
        .send()
        .expect("authorize responds");
    assert_eq!(text.status().as_u16(), 415);
    assert_eq!(codes(), 0, "nothing above issued a code");

    // The consent screen itself, saying where it is.
    let own = client()
        .post(&authorize)
        .header(reqwest::header::COOKIE, &session)
        .header(reqwest::header::ORIGIN, PUBLIC_URL)
        .header("Sec-Fetch-Site", "same-origin")
        .json(&decision)
        .send()
        .expect("authorize responds");
    assert_eq!(own.status().as_u16(), 200);
    assert_eq!(codes(), 1);
}

/// The session an application was handed does everything the person's does,
/// except what only the person may: it cannot allow another application —
/// whichever way it is presented. Otherwise one approval would be a licence
/// to approve, and a day's session a chain of them with no person in it.
#[test]
fn the_session_an_application_holds_cannot_approve_another_application() {
    let s = suite("mcp_oauth_chain", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let next_client = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let session = signed_in(&s, &base, "ada@example.test");
    let code = approved_code(&base, &session, &client_id);
    let connected = body(code_exchange(&base, &client_id, &code, VERIFIER));
    let access = connected["access_token"]
        .as_str()
        .expect("a token")
        .to_string();
    let as_a_cookie = format!("{COOKIE}={access}");

    // It is the person's session for everything their role is granted —
    // presented either way.
    let reads = |request: reqwest::blocking::RequestBuilder| -> bool {
        request
            .json(&json!({ "query": "{ note { id } }" }))
            .send()
            .expect("graphql responds")
            .json::<Json>()
            .expect("a JSON body")
            .get("errors")
            .is_none()
    };
    let graphql = format!("{base}/v1/graphql");
    assert!(reads(client().post(&graphql).bearer_auth(&access)));
    assert!(reads(
        client()
            .post(&graphql)
            .header(reqwest::header::COOKIE, &as_a_cookie)
    ));

    // And it is not the person at their browser. `decide` sends exactly what
    // the consent screen sends — a cookie and a decision.
    let refused = decide(&base, Some(&as_a_cookie), &next_client, true);
    assert_eq!(refused.status().as_u16(), 401);
    assert_eq!(body(refused)["error"], json!("login_required"));
    // The session a refresh hands over is an application's as well.
    let refreshed = body(exchange(
        &base,
        &[
            ("grant_type", "refresh_token"),
            (
                "refresh_token",
                connected["refresh_token"]
                    .as_str()
                    .expect("a refresh token"),
            ),
            ("client_id", &client_id),
        ],
    ));
    let refreshed_cookie = format!(
        "{COOKIE}={}",
        refreshed["access_token"].as_str().expect("a token")
    );
    assert_eq!(
        decide(&base, Some(&refreshed_cookie), &next_client, true)
            .status()
            .as_u16(),
        401
    );
    let codes: i64 = database(&s)
        .query_one("select count(*) from donat.auth_code", &[])
        .expect("count")
        .get(0);
    assert_eq!(codes, 0, "no approval was recorded");

    // The person's own session, the same way, still approves.
    assert_eq!(
        decide(&base, Some(&session), &next_client, true)
            .status()
            .as_u16(),
        200
    );
}

/// What somebody approved, they approved as the person their row was then.
/// When their sessions are ended — here, by changing a password — an approval
/// still on its way and an application already connected end with them.
#[test]
fn ending_a_persons_sessions_ends_what_they_approved() {
    let s = suite("mcp_oauth_ended", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let session = signed_in(&s, &base, "ada@example.test");

    // One application connected, and another approval not yet redeemed.
    let code = approved_code(&base, &session, &client_id);
    let connected = body(code_exchange(&base, &client_id, &code, VERIFIER));
    let access = connected["access_token"].as_str().expect("a token");
    let refresh = connected["refresh_token"]
        .as_str()
        .expect("a refresh token");
    assert_eq!(
        mcp(&base, Some(access), "tools/list", json!({}))
            .status()
            .as_u16(),
        200
    );
    let pending = approved_code(&base, &session, &client_id);
    let left = || -> i64 {
        database(&s)
            .query_one(
                "select (select count(*) from donat.auth_code) \
                      + (select count(*) from donat.auth_refresh_token)",
                &[],
            )
            .expect("count")
            .get(0)
    };
    assert_eq!(left(), 2);
    // Kept aside, to be written back below as an exchange already under way
    // would have written them: after the sessions were ended.
    database(&s)
        .batch_execute(
            "create table public.kept_code as select * from donat.auth_code; \
             create table public.kept_grant as select * from donat.auth_grant; \
             create table public.kept_refresh as select * from donat.auth_refresh_token",
        )
        .expect("keeping the grants aside");

    let changed = client()
        .post(format!("{base}/auth/password"))
        .header(reqwest::header::COOKIE, &session)
        .json(&json!({
            "current_password": PASSWORD,
            "new_password": "a brand new long password"
        }))
        .send()
        .expect("the engine responds");
    assert_eq!(changed.status().as_u16(), 200);
    let renewed = cookie_pair(&changed, COOKIE).expect("a new session");
    // Gone, in the transaction that changed the row — counted before anything
    // tries to redeem them, so it is the change that removed them.
    assert_eq!(left(), 0);

    // The other half of the rule. A grant written *after* the sessions ended
    // — the successor an exchange already under way records a moment later —
    // was never there for the change to remove. It is as new a row as any,
    // and it still descends from a session that has ended.
    database(&s)
        .batch_execute(
            "insert into donat.auth_code \
               (code_hash, client_id, user_id, user_role, redirect_uri, code_challenge, \
                session_issued_at) \
             select code_hash, client_id, user_id, user_role, redirect_uri, code_challenge, \
                    session_issued_at from public.kept_code; \
             insert into donat.auth_grant \
               (grant_id, client_id, user_id, user_role, redirect_uri, session_issued_at) \
             select grant_id, client_id, user_id, user_role, redirect_uri, session_issued_at \
             from public.kept_grant; \
             insert into donat.auth_refresh_token (token_hash, grant_id) \
             select token_hash, grant_id from public.kept_refresh",
        )
        .expect("writing the grants back, newly dated");
    assert_eq!(left(), 2);

    let invalid_grant = |response: reqwest::blocking::Response, what: &str| {
        assert_eq!(response.status().as_u16(), 400, "{what}");
        assert_eq!(body(response)["error"], json!("invalid_grant"), "{what}");
    };
    invalid_grant(
        code_exchange(&base, &client_id, &pending, VERIFIER),
        "a code approved before the password changed",
    );
    invalid_grant(
        exchange(
            &base,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("client_id", &client_id),
            ],
        ),
        "a refresh token issued before the password changed",
    );
    assert_eq!(
        mcp(&base, Some(access), "tools/list", json!({}))
            .status()
            .as_u16(),
        401,
        "the session the application held"
    );
    // And a refused grant leaves no successor behind to try next.
    assert_eq!(left(), 0);

    // The person, signed in again, connects again.
    let code = approved_code(&base, &renewed, &client_id);
    assert_eq!(
        code_exchange(&base, &client_id, &code, VERIFIER)
            .status()
            .as_u16(),
        200
    );
}

/// Whoever writes the row — here nobody the engine knows about, a statement
/// straight to the database, as a deployment's own operator role would do
/// through its permissions — the applications connected for it end with the
/// change. The rule is the table's, not any one writer's.
#[test]
fn a_changed_row_ends_its_applications_whoever_changed_it() {
    let s = suite("mcp_oauth_row", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    signed_in(&s, &base, "ada@example.test");
    let left = || -> i64 {
        database(&s)
            .query_one(
                "select (select count(*) from donat.auth_code) \
                      + (select count(*) from donat.auth_refresh_token)",
                &[],
            )
            .expect("count")
            .get(0)
    };
    // Sign in for the row as it stands, connect one application and leave one
    // approval on its way.
    let connect = || {
        let response = client()
            .post(format!("{base}/auth/login"))
            .json(&json!({ "email": "ada@example.test", "password": PASSWORD }))
            .send()
            .expect("the engine responds");
        assert_eq!(response.status().as_u16(), 200);
        let session = cookie_pair(&response, COOKIE).expect("a session");
        let code = approved_code(&base, &session, &client_id);
        assert_eq!(
            code_exchange(&base, &client_id, &code, VERIFIER)
                .status()
                .as_u16(),
            200
        );
        approved_code(&base, &session, &client_id);
        assert_eq!(left(), 2);
    };
    let change = |statement: &str| {
        database(&s)
            .batch_execute(statement)
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    };

    connect();
    // A change that is not about who the person is leaves them alone.
    change("update donat.auth_user set user_alias = 'Ada'");
    change("update donat.auth_user set updated_at = now(), blocked = blocked");
    assert_eq!(left(), 2);
    change("delete from donat.auth_code; delete from donat.auth_refresh_token");

    for (ends_them, puts_it_back) in [
        (
            "update donat.auth_user set tenant_id = 'another'",
            "update donat.auth_user set tenant_id = null",
        ),
        (
            "update donat.auth_user set user_role = 'auditor'",
            "update donat.auth_user set user_role = 'operator'",
        ),
        (
            "update donat.auth_user set sessions_valid_after = clock_timestamp()",
            "select 1",
        ),
        (
            "update donat.auth_user set blocked = true",
            "update donat.auth_user set blocked = false",
        ),
    ] {
        connect();
        change(ends_them);
        assert_eq!(left(), 0, "{ends_them}");
        change(puts_it_back);
    }

    // And a row that is deleted takes them with it.
    connect();
    change("delete from donat.auth_user");
    assert_eq!(left(), 0);
}

/// Signing out forgets one browser's cookie. Signing out everywhere ends the
/// account's sessions wherever they are held — every browser, and every
/// application the person connected — and only the person can do it.
#[test]
fn signing_out_everywhere_ends_every_session_and_every_connected_application() {
    let s = suite("mcp_oauth_everywhere", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let here = signed_in(&s, &base, "ada@example.test");
    let sign_in = || {
        let response = client()
            .post(format!("{base}/auth/login"))
            .json(&json!({ "email": "ada@example.test", "password": PASSWORD }))
            .send()
            .expect("the engine responds");
        assert_eq!(response.status().as_u16(), 200);
        cookie_pair(&response, COOKIE).expect("a session")
    };
    let elsewhere = sign_in();
    let code = approved_code(&base, &here, &client_id);
    let connected = body(code_exchange(&base, &client_id, &code, VERIFIER));
    let access = connected["access_token"].as_str().expect("a token");
    let refresh = connected["refresh_token"]
        .as_str()
        .expect("a refresh token");

    let everywhere = format!("{base}/auth/logout/everywhere");
    let answers = |cookie: &str| -> bool {
        let response = client()
            .post(format!("{base}/v1/graphql"))
            .header(reqwest::header::COOKIE, cookie)
            .json(&json!({ "query": "{ note { id } }" }))
            .send()
            .expect("graphql responds")
            .json::<Json>()
            .expect("a JSON body");
        response.get("errors").is_none()
    };

    // Nobody, and an application holding the person's session, cannot.
    let nobody = client().post(&everywhere).send().expect("responds");
    assert_eq!(nobody.status().as_u16(), 401);
    let application = client()
        .post(&everywhere)
        .bearer_auth(access)
        .send()
        .expect("responds");
    assert_eq!(application.status().as_u16(), 401);
    assert_eq!(body(application)["error"], json!("not_signed_in"));
    // Nor by sending the same token the way a browser sends the person's: it
    // is still the application's, and says so.
    let dressed_as_a_browser = client()
        .post(&everywhere)
        .header(reqwest::header::COOKIE, format!("{COOKIE}={access}"))
        .send()
        .expect("responds");
    assert_eq!(dressed_as_a_browser.status().as_u16(), 401);
    // Nor can a page somewhere else do it with the person's own cookie — a
    // form on a neighbouring site needs nothing but to be opened.
    for elsewhere_says in [
        ("Origin", "https://neighbour.example"),
        ("Sec-Fetch-Site", "same-site"),
        ("Sec-Fetch-Site", "cross-site"),
    ] {
        let forged = client()
            .post(&everywhere)
            .header(reqwest::header::COOKIE, &here)
            .header(elsewhere_says.0, elsewhere_says.1)
            .send()
            .expect("responds");
        assert_eq!(forged.status().as_u16(), 401, "{elsewhere_says:?}");
    }
    assert!(answers(&here) && answers(&elsewhere));
    assert_eq!(
        mcp(&base, Some(access), "tools/list", json!({}))
            .status()
            .as_u16(),
        200
    );

    // The person can.
    let out = client()
        .post(&everywhere)
        .header(reqwest::header::COOKIE, &here)
        .send()
        .expect("responds");
    assert_eq!(out.status().as_u16(), 204);
    assert!(
        out.headers()
            .get(reqwest::header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(
                |cookie| cookie.starts_with(&format!("{COOKIE}=;")) && cookie.contains("Max-Age=0")
            ),
        "this browser's cookie is cleared too"
    );
    assert!(!answers(&here), "this browser");
    assert!(!answers(&elsewhere), "the other browser");
    let challenged = mcp(&base, Some(access), "tools/list", json!({}));
    assert_eq!(challenged.status().as_u16(), 401, "the application");
    let refused = exchange(
        &base,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("client_id", &client_id),
        ],
    );
    assert_eq!(refused.status().as_u16(), 400);
    assert_eq!(body(refused)["error"], json!("invalid_grant"));

    // It ended sessions, not the account.
    assert!(answers(&sign_in()));
}

/// Registering and exchanging are open to anybody, so each is counted per
/// client: one client does not get to fill a table or to guess without end.
#[test]
fn registrations_and_token_requests_are_bounded_per_client() {
    let s = suite("mcp_oauth_bounded", &[]);
    let base = s.base_url();
    let too_many = |response: reqwest::blocking::Response, what: &str| {
        assert_eq!(response.status().as_u16(), 429, "{what}");
        assert!(
            response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|seconds| seconds.parse::<u64>().ok())
                .is_some_and(|seconds| seconds > 0),
            "{what}: says when to come back"
        );
        assert_eq!(
            body(response)["error"],
            json!("too_many_requests"),
            "{what}"
        );
    };

    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    for _ in 1..100 {
        register(&base, &[REDIRECT]);
    }
    too_many(
        client()
            .post(format!("{base}/oauth/register"))
            .json(&json!({ "redirect_uris": [REDIRECT] }))
            .send()
            .expect("register responds"),
        "the hundred-and-first registration",
    );
    let registered: i64 = database(&s)
        .query_one("select count(*) from donat.auth_client", &[])
        .expect("count")
        .get(0);
    assert_eq!(registered, 100);

    for _ in 0..100 {
        assert_eq!(
            code_exchange(&base, &client_id, "not-a-code", VERIFIER)
                .status()
                .as_u16(),
            400
        );
    }
    too_many(
        code_exchange(&base, &client_id, "not-a-code", VERIFIER),
        "the hundred-and-first guess",
    );
}

/// A registration or a sign-in larger than any real one is not read, and an
/// address longer than an address is answered as a wrong one.
#[test]
fn a_sign_in_route_does_not_read_a_body_larger_than_a_sign_in() {
    let s = suite("mcp_oauth_body", &[]);
    let base = s.base_url();
    let large = "a".repeat(64 * 1024);
    for (path, body) in [
        (
            "/oauth/register",
            json!({ "client_name": large, "redirect_uris": [REDIRECT] }),
        ),
        ("/auth/login", json!({ "email": large, "password": "x" })),
    ] {
        let response = client()
            .post(format!("{base}{path}"))
            .json(&body)
            .send()
            .expect("the engine responds");
        assert_eq!(response.status().as_u16(), 413, "{path}");
    }
    // Small enough to be read, and too long to be anybody's address.
    let long = client()
        .post(format!("{base}/auth/login"))
        .json(&json!({ "email": "a".repeat(300), "password": "x" }))
        .send()
        .expect("the engine responds");
    assert_eq!(long.status().as_u16(), 401);
}

/// A refresh token is a note that somebody approved, not a right of its own:
/// it works once, hands over its successor, and redeems nothing once the
/// person is blocked — at which point the session it last issued ends too,
/// and the client is challenged again.
#[test]
fn a_refresh_token_rotates_and_ends_with_the_person() {
    let s = suite("mcp_oauth_refresh", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let session = signed_in(&s, &base, "ada@example.test");
    let code = approved_code(&base, &session, &client_id);
    let first = body(code_exchange(&base, &client_id, &code, VERIFIER));
    let first_refresh = first["refresh_token"]
        .as_str()
        .expect("a refresh token")
        .to_string();

    let refresh = |token: &str, client: &str| {
        exchange(
            &base,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", token),
                ("client_id", client),
            ],
        )
    };

    // Another client cannot use it — and trying spends it.
    let other_client = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let code = approved_code(&base, &session, &client_id);
    let spare = body(code_exchange(&base, &client_id, &code, VERIFIER));
    let spare_refresh = spare["refresh_token"].as_str().expect("a refresh token");
    assert_eq!(refresh(spare_refresh, &other_client).status().as_u16(), 400);
    assert_eq!(refresh(spare_refresh, &client_id).status().as_u16(), 400);

    // Used by its client, it yields a new session and its own successor.
    let second = refresh(&first_refresh, &client_id);
    assert_eq!(second.status().as_u16(), 200);
    let second = body(second);
    let second_access = second["access_token"]
        .as_str()
        .expect("a token")
        .to_string();
    let second_refresh = second["refresh_token"]
        .as_str()
        .expect("a refresh token")
        .to_string();
    assert_ne!(second_refresh, first_refresh);
    assert_eq!(
        refresh(&first_refresh, &client_id).status().as_u16(),
        400,
        "a refresh token works once"
    );
    assert_eq!(
        mcp(&base, Some(&second_access), "tools/list", json!({}))
            .status()
            .as_u16(),
        200
    );
    // Stored hashed: the table holds nothing that is the token.
    let stored: Vec<String> = database(&s)
        .query("select token_hash from donat.auth_refresh_token", &[])
        .expect("reading refresh tokens")
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert!(!stored.is_empty());
    assert!(stored.iter().all(|hash| hash != &second_refresh));

    // The person is blocked. The refresh token redeems nothing, and a client
    // presenting the session it holds is told the token is no longer good.
    database(&s)
        .batch_execute("update donat.auth_user set blocked = true")
        .expect("blocking the user");
    let refused = refresh(&second_refresh, &client_id);
    assert_eq!(refused.status().as_u16(), 400);
    assert_eq!(body(refused)["error"], json!("invalid_grant"));
    // The sessions already issued end too — as soon as this replica looks at
    // the row again, which it does within the few seconds it remembers one
    // for. Waited for as the outcome, not as a length of time.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let challenged = loop {
        let response = mcp(
            &base,
            Some(first["access_token"].as_str().expect("a token")),
            "tools/list",
            json!({}),
        );
        if response.status().as_u16() == 401 {
            break response;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "a blocked person's session is still answered"
        );
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let challenge = challenged
        .headers()
        .get(reqwest::header::WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .expect("a challenge")
        .to_string();
    assert!(challenge.contains("error=\"invalid_token\""), "{challenge}");
}

/// A deployment that serves MCP to the unauthorized role keeps doing so: a
/// client nothing authenticates is answered as that role, not challenged.
#[test]
fn an_endpoint_open_to_the_unauthorized_role_is_not_challenged() {
    let s = suite(
        "mcp_oauth_public",
        &[("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "operator")],
    );
    let base = s.base_url();
    let answered = mcp(&base, None, "tools/list", json!({}));
    assert_eq!(answered.status().as_u16(), 200);
    assert!(
        answered
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .is_none()
    );
}

/// A deployment whose callers are recognised by an authentication hook keeps
/// every answer it had: the hook is entitled to recognise a caller by
/// whatever it likes, so the engine's login beside it challenges nobody the
/// hook might have answered.
#[test]
fn a_deployment_with_an_authentication_hook_is_not_challenged() {
    // No `no_authentication()`: the harness's own hook turns a role header
    // into a session, as a deployment's hook would turn whatever it reads.
    let s = Suite::new("mcp_oauth_hook")
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .start();
    s.install_table(&TableFixture {
        name: "note",
        columns: NOTE_COLUMNS,
        rows: vec![vec![json!(1), json!("visible to the operator")]],
        role: "operator",
        allow_aggregations: false,
        mutations: false,
    });
    let base = s.base_url();
    let request = |headers: &[(&str, &str)]| {
        let mut request = client()
            .post(format!("{base}/mcp"))
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-06-18")
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send().expect("mcp responds")
    };
    let unchallenged = |response: &reqwest::blocking::Response, what: &str| {
        assert!(
            response
                .headers()
                .get(reqwest::header::WWW_AUTHENTICATE)
                .is_none(),
            "{what} is not challenged"
        );
    };

    let recognised = request(&[("X-Donat-Role", "operator")]);
    unchallenged(&recognised, "a caller the hook recognises");
    assert_eq!(recognised.status().as_u16(), 200);
    unchallenged(&request(&[]), "a caller presenting nothing");
    unchallenged(
        &request(&[("Authorization", "Bearer somebody-elses-token")]),
        "a token this engine did not issue",
    );
}

/// A deployment that also verifies another issuer's tokens: a caller bringing
/// one is answered as before, with the response its clients already handle.
/// A caller bringing nothing is told to sign in — a token verifier has no
/// answer for a request that presents no token, and the login is on.
#[test]
fn a_caller_with_another_issuers_token_is_not_challenged() {
    const OUTSIDE_KEY: &str = "conformance-outside-issuer-key-0123456789abcdef";
    let jwt = json!({
        "type": "HS256",
        "key": OUTSIDE_KEY,
        "claims_map": {
            "x-donat-allowed-roles": { "path": "$.roles" },
            "x-donat-default-role": { "path": "$.roles[0]" }
        }
    })
    .to_string();
    let s = suite("mcp_oauth_outside", &[("DONAT_GRAPHQL_JWT_SECRET", &jwt)]);
    let base = s.base_url();
    let sign = |claims: Json| {
        jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(OUTSIDE_KEY.as_bytes()),
        )
        .expect("signing")
    };
    let exp = 4_102_444_800u64; // 2100-01-01

    let good = mcp(
        &base,
        Some(&sign(json!({ "roles": ["operator"], "exp": exp }))),
        "tools/list",
        json!({}),
    );
    assert_eq!(good.status().as_u16(), 200);
    // One the outside issuer's verifier refuses keeps the answer it had:
    // whatever it is, it is not a challenge to sign in here.
    let expired = mcp(
        &base,
        Some(&sign(json!({ "roles": ["operator"], "exp": 1_000 }))),
        "tools/list",
        json!({}),
    );
    assert!(
        expired
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .is_none()
    );
    assert_ne!(expired.status().as_u16(), 401);

    let nothing = mcp(&base, None, "tools/list", json!({}));
    assert_eq!(nothing.status().as_u16(), 401);
    assert!(
        nothing
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .is_some()
    );
}

/// One approval, one connected application: the person sees each of theirs by
/// name, and ending one ends its sessions at once — the token it holds stops
/// working on the next request, not when it would have expired — while the
/// others carry on. Nobody but the person, at their own browser, can list or
/// end them, and only their own.
#[test]
fn a_person_lists_their_applications_and_ending_one_ends_it_at_once() {
    let s = suite("mcp_oauth_applications", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let connect = |name: &str| {
        let response = client()
            .post(format!("{base}/oauth/register"))
            .json(&json!({ "client_name": name, "redirect_uris": [REDIRECT] }))
            .send()
            .expect("register responds");
        let client_id = body(response)["client_id"]
            .as_str()
            .expect("a client id")
            .to_string();
        let code = approved_code(&base, &session, &client_id);
        let tokens = body(code_exchange(&base, &client_id, &code, VERIFIER));
        (client_id, tokens)
    };
    let (cursor_id, cursor) = connect("Cursor");
    let (claude_id, claude) = connect("Claude Code");
    let cursor_access = cursor["access_token"]
        .as_str()
        .expect("a token")
        .to_string();
    let claude_access = claude["access_token"]
        .as_str()
        .expect("a token")
        .to_string();
    let applications = format!("{base}/auth/applications");

    let listed = client()
        .get(&applications)
        .header(reqwest::header::COOKIE, &session)
        .send()
        .expect("responds");
    assert_eq!(listed.status().as_u16(), 200);
    let listed = body(listed);
    let entries = listed["applications"].as_array().expect("a list").clone();
    assert_eq!(entries.len(), 2, "{listed}");
    let names: Vec<&str> = entries
        .iter()
        .map(|entry| entry["client_name"].as_str().expect("a name"))
        .collect();
    assert!(
        names.contains(&"Cursor") && names.contains(&"Claude Code"),
        "{listed}"
    );
    for entry in &entries {
        assert_eq!(
            entry["redirect_address"],
            json!("this computer (port 33418)")
        );
        assert!(
            entry["id"].is_string() && entry["connected_at"].is_string(),
            "{entry}"
        );
    }
    let cursor_grant = entries
        .iter()
        .find(|entry| entry["client_name"] == json!("Cursor"))
        .expect("Cursor")["id"]
        .as_str()
        .expect("an id")
        .to_string();

    // An application holding the person's session lists nothing and ends
    // nothing — as a bearer, or dressed as a cookie.
    for (name, value) in [
        ("authorization", format!("Bearer {cursor_access}")),
        ("cookie", format!("{COOKIE}={cursor_access}")),
    ] {
        let refused = client()
            .get(&applications)
            .header(name, &value)
            .send()
            .expect("responds");
        assert_eq!(refused.status().as_u16(), 401, "{name}");
        let refused = client()
            .delete(format!("{applications}/{cursor_grant}"))
            .header(name, &value)
            .send()
            .expect("responds");
        assert_eq!(refused.status().as_u16(), 401, "{name}");
    }
    // Another person ends nothing of hers.
    let other = signed_in(&s, &base, "bob@example.test");
    let foreign = client()
        .delete(format!("{applications}/{cursor_grant}"))
        .header(reqwest::header::COOKIE, &other)
        .send()
        .expect("responds");
    assert_eq!(foreign.status().as_u16(), 404);

    // She ends Cursor.
    let ended = client()
        .delete(format!("{applications}/{cursor_grant}"))
        .header(reqwest::header::COOKIE, &session)
        .send()
        .expect("responds");
    assert_eq!(ended.status().as_u16(), 204);
    let challenged = mcp(&base, Some(&cursor_access), "tools/list", json!({}));
    assert_eq!(
        challenged.status().as_u16(),
        401,
        "Cursor's session ended at once"
    );
    let refreshed = exchange(
        &base,
        &[
            ("grant_type", "refresh_token"),
            (
                "refresh_token",
                cursor["refresh_token"].as_str().expect("a refresh token"),
            ),
            ("client_id", &cursor_id),
        ],
    );
    assert_eq!(refreshed.status().as_u16(), 400);
    assert_eq!(body(refreshed)["error"], json!("invalid_grant"));
    // Claude Code carries on.
    assert_eq!(
        mcp(&base, Some(&claude_access), "tools/list", json!({}))
            .status()
            .as_u16(),
        200
    );
    let left = body(
        client()
            .get(&applications)
            .header(reqwest::header::COOKIE, &session)
            .send()
            .expect("responds"),
    );
    assert_eq!(
        left["applications"].as_array().map(Vec::len),
        Some(1),
        "{left}"
    );
    assert_eq!(left["applications"][0]["client_name"], json!("Claude Code"));
    let _ = claude_id;
}

/// An application signs itself out (RFC 7009): it hands back its refresh token
/// or its access token, and the whole connection ends — every rotation of the
/// refresh token, and the sessions already issued. An unknown token is answered
/// the same as a good one, so revocation tells nobody what is valid; only an
/// unknown client is refused.
#[test]
fn an_application_revokes_its_own_connection() {
    let s = suite("mcp_oauth_revoke", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let other_client = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let revoke = |token: &str, client_id: &str| {
        client()
            .post(format!("{base}/oauth/revoke"))
            .form(&[("token", token), ("client_id", client_id)])
            .send()
            .expect("revoke responds")
    };
    let connect = || {
        let code = approved_code(&base, &session, &client_id);
        body(code_exchange(&base, &client_id, &code, VERIFIER))
    };

    // By its refresh token, after a rotation: the rotation is the same
    // connection, and it ends with the one handed back.
    let first = connect();
    let rotated = body(exchange(
        &base,
        &[
            ("grant_type", "refresh_token"),
            (
                "refresh_token",
                first["refresh_token"].as_str().expect("a refresh token"),
            ),
            ("client_id", &client_id),
        ],
    ));
    // Somebody else's client cannot end it, and is told nothing either way.
    let foreign = revoke(
        rotated["refresh_token"].as_str().expect("a token"),
        &other_client,
    );
    assert_eq!(foreign.status().as_u16(), 200);
    assert_eq!(
        mcp(
            &base,
            rotated["access_token"].as_str(),
            "tools/list",
            json!({})
        )
        .status()
        .as_u16(),
        200
    );
    let revoked = revoke(
        rotated["refresh_token"].as_str().expect("a token"),
        &client_id,
    );
    assert_eq!(revoked.status().as_u16(), 200);
    for access in [&first["access_token"], &rotated["access_token"]] {
        assert_eq!(
            mcp(&base, access.as_str(), "tools/list", json!({}))
                .status()
                .as_u16(),
            401
        );
    }
    let renewed = exchange(
        &base,
        &[
            ("grant_type", "refresh_token"),
            (
                "refresh_token",
                rotated["refresh_token"].as_str().expect("a token"),
            ),
            ("client_id", &client_id),
        ],
    );
    assert_eq!(renewed.status().as_u16(), 400);

    // By its access token.
    let second = connect();
    assert_eq!(
        revoke(
            second["access_token"].as_str().expect("a token"),
            &client_id
        )
        .status()
        .as_u16(),
        200
    );
    assert_eq!(
        mcp(
            &base,
            second["access_token"].as_str(),
            "tools/list",
            json!({})
        )
        .status()
        .as_u16(),
        401
    );

    // Nothing that is a token, and nobody who is a client.
    assert_eq!(revoke("not-a-token", &client_id).status().as_u16(), 200);
    let unknown = revoke("not-a-token", "0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11");
    assert_eq!(unknown.status().as_u16(), 401);
    assert_eq!(body(unknown)["error"], json!("invalid_client"));

    // The authorization server says where to revoke.
    let server = body(
        client()
            .get(format!("{base}/.well-known/oauth-authorization-server"))
            .send()
            .expect("metadata"),
    );
    assert_eq!(
        server["revocation_endpoint"],
        json!(format!("{PUBLIC_URL}/oauth/revoke"))
    );
}

/// A refresh token is single-use, and a used one is refused — but it refuses
/// only itself. Two windows of the same client share one stored token: the one
/// that renews second presents what the first already rotated, and recovers
/// from the shared copy. Ending the whole connection over that would sign the
/// person out of every window; only a revocation ends it.
#[test]
fn a_replayed_refresh_token_refuses_only_itself() {
    let s = suite("mcp_oauth_replay", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let code = approved_code(&base, &session, &client_id);
    let first = body(code_exchange(&base, &client_id, &code, VERIFIER));
    let refresh = |token: &str| {
        exchange(
            &base,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", token),
                ("client_id", &client_id),
            ],
        )
    };
    let first_refresh = first["refresh_token"]
        .as_str()
        .expect("a token")
        .to_string();
    let second = body(refresh(&first_refresh));
    let replayed = refresh(&first_refresh);
    assert_eq!(replayed.status().as_u16(), 400);
    assert_eq!(body(replayed)["error"], json!("invalid_grant"));
    // The chain the other window recovers into is alive.
    let third = refresh(second["refresh_token"].as_str().expect("a token"));
    assert_eq!(third.status().as_u16(), 200);
    assert_eq!(
        mcp(
            &base,
            second["access_token"].as_str(),
            "tools/list",
            json!({})
        )
        .status()
        .as_u16(),
        200
    );
}

/// What an application is handed lives an hour by default — a person's browser
/// keeps its day — and renews with its refresh token. A deployment may say
/// otherwise.
#[test]
fn an_applications_session_is_short_unless_a_deployment_says_otherwise() {
    for (env, expected) in [
        (vec![], 60 * 60),
        (
            vec![("DONAT_AUTH_APPLICATION_SESSION_DURATION", "900")],
            900,
        ),
    ] {
        let name = if env.is_empty() {
            "mcp_oauth_short"
        } else {
            "mcp_oauth_short_set"
        };
        let s = suite(name, &env);
        let base = s.base_url();
        let session = signed_in(&s, &base, "ada@example.test");
        let client_id = register(&base, &[REDIRECT])["client_id"]
            .as_str()
            .expect("a client id")
            .to_string();
        let code = approved_code(&base, &session, &client_id);
        let issued = body(code_exchange(&base, &client_id, &code, VERIFIER));
        assert_eq!(issued["expires_in"], json!(expected), "{name}");
        let claims = issued["access_token"]
            .as_str()
            .and_then(|token| token.split('.').nth(1))
            .and_then(|payload| {
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(payload)
                    .ok()
            })
            .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
            .expect("readable claims");
        let lifetime = claims["exp"].as_i64().expect("exp") - claims["iat"].as_i64().expect("iat");
        assert_eq!(lifetime, expected, "{name}: the token says the same");
    }
}

/// The verifier constant really is the secret half of the challenge constant:
/// the cases above are only meaningful if the pair is a pair.
#[test]
fn the_fixture_verifier_and_challenge_are_a_pair() {
    use sha2::{Digest, Sha256};
    assert_eq!(
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(VERIFIER.as_bytes())),
        CHALLENGE
    );
}

// ------------------------------------------------------------ device grant
//
// RFC 8628: a command-line tool or an agent on a machine with no browser shows
// a short code; the person types it into the panel on another device, signed
// in there, and approves. The device polls the token endpoint until they have.

/// Register a client for the device grant only: no address to be answered at.
fn register_device(base: &str, name: &str) -> String {
    let response = client()
        .post(format!("{base}/oauth/register"))
        .json(&json!({ "client_name": name, "grant_types": [DEVICE_GRANT, "refresh_token"] }))
        .send()
        .expect("register responds");
    assert_eq!(response.status().as_u16(), 201, "registered");
    let registered = body(response);
    assert_eq!(
        registered["grant_types"],
        json!([DEVICE_GRANT, "refresh_token"])
    );
    assert_eq!(registered["redirect_uris"], json!([]));
    assert_eq!(registered["response_types"], json!([]));
    registered["client_id"]
        .as_str()
        .expect("a client id")
        .to_string()
}

fn start_device(base: &str, form: &[(&str, &str)]) -> reqwest::blocking::Response {
    client()
        .post(format!("{base}/oauth/device_authorization"))
        .form(form)
        .send()
        .expect("device authorization responds")
}

/// Start a device authorization: the device code and the user code.
fn started_device(base: &str, client_id: &str) -> (String, String) {
    let response = start_device(base, &[("client_id", client_id)]);
    assert_eq!(response.status().as_u16(), 200, "started");
    let started = body(response);
    (
        started["device_code"]
            .as_str()
            .expect("a device code")
            .to_string(),
        started["user_code"]
            .as_str()
            .expect("a user code")
            .to_string(),
    )
}

fn poll(base: &str, client_id: &str, device_code: &str) -> reqwest::blocking::Response {
    exchange(
        base,
        &[
            ("grant_type", DEVICE_GRANT),
            ("device_code", device_code),
            ("client_id", client_id),
        ],
    )
}

/// The OAuth error a poll is answered with, asserting it is a `400`.
fn poll_refused(base: &str, client_id: &str, device_code: &str) -> String {
    let response = poll(base, client_id, device_code);
    assert_eq!(response.status().as_u16(), 400);
    body(response)["error"]
        .as_str()
        .expect("an OAuth error")
        .to_string()
}

/// Pretend the device waited its interval since its last poll.
fn waited(s: &Running) {
    database(s)
        .execute(
            "update donat.auth_device_code set last_polled_at = now() - interval '1 hour'",
            &[],
        )
        .expect("move the last poll back");
}

/// What the device page asks about a code it was given.
fn describe_device(base: &str, user_code: &str) -> reqwest::blocking::Response {
    client()
        .get(format!("{base}/oauth/device"))
        .query(&[("user_code", user_code)])
        .send()
        .expect("device responds")
}

/// The person's answer on the device page, posted from it with whatever
/// `headers` the request carries.
fn device_decide(
    base: &str,
    headers: &[(&str, &str)],
    user_code: &str,
    approve: bool,
) -> reqwest::blocking::Response {
    let mut request = client()
        .post(format!("{base}/oauth/device"))
        .json(&json!({ "user_code": user_code, "approve": approve }));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.send().expect("device responds")
}

/// What the device page sends: the person's cookie, from this origin.
fn from_the_device_page(session: &str) -> Vec<(&str, &str)> {
    vec![
        ("cookie", session),
        ("origin", PUBLIC_URL),
        ("sec-fetch-site", "same-origin"),
    ]
}

fn device_status(s: &Running) -> Vec<String> {
    database(s)
        .query("select status from donat.auth_device_code", &[])
        .expect("read device codes")
        .iter()
        .map(|row| row.get(0))
        .collect()
}

/// The whole path of a device with no browser: it is given two codes, polls,
/// is told to wait and then to slow down, the person approves on another
/// device, and the next poll is a session of theirs — once.
#[test]
fn a_device_without_a_browser_is_connected_by_a_person_signed_in_elsewhere() {
    use sha2::{Digest, Sha256};
    let s = suite("mcp_oauth_device", &[]);
    let base = s.base_url();
    let client_id = register_device(&base, "Conformance CLI");

    // 1. The device asks to be connected, and is given a code to poll with
    //    and a short one for the person to type.
    let response = start_device(&base, &[("client_id", &client_id)]);
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        response
            .headers()
            .get(reqwest::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let started = body(response);
    let device_code = started["device_code"]
        .as_str()
        .expect("a device code")
        .to_string();
    let user_code = started["user_code"]
        .as_str()
        .expect("a user code")
        .to_string();
    assert!(device_code.len() >= 43, "{started}");
    assert!(
        user_code.len() == 9
            && user_code.chars().enumerate().all(|(index, c)| {
                if index == 4 {
                    c == '-'
                } else {
                    "ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(c)
                }
            }),
        "{user_code}"
    );
    assert_eq!(
        started,
        json!({
            "device_code": device_code,
            "user_code": user_code,
            "verification_uri": format!("{PUBLIC_URL}/device"),
            "verification_uri_complete": format!("{PUBLIC_URL}/device?user_code={user_code}"),
            "expires_in": 600,
            "interval": 5
        })
    );
    // The device code is kept only as its SHA-256.
    let stored: Vec<String> = database(&s)
        .query("select device_code_hash from donat.auth_device_code", &[])
        .expect("read device codes")
        .iter()
        .map(|row| row.get(0))
        .collect();
    let hashed: String = Sha256::digest(device_code.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(stored, vec![hashed]);

    // 2. Nobody has answered yet: wait. Asked again at once: slow down, and
    //    the interval it must keep grows by five seconds.
    assert_eq!(
        poll_refused(&base, &client_id, &device_code),
        "authorization_pending"
    );
    assert_eq!(poll_refused(&base, &client_id, &device_code), "slow_down");
    let interval: i32 = database(&s)
        .query_one("select interval_seconds from donat.auth_device_code", &[])
        .expect("read the interval")
        .get(0);
    assert_eq!(interval, 10);

    // 3. The device page is told who is asking, for the code as a person
    //    might type it — lower case, without the dash.
    let typed = user_code.replace('-', "").to_lowercase();
    let described = describe_device(&base, &typed);
    assert_eq!(described.status().as_u16(), 200);
    assert_eq!(
        body(described),
        json!({ "client_name": "Conformance CLI", "user_code": user_code })
    );

    // 4. The person, signed in on another device, approves.
    let session = signed_in(&s, &base, "ada@example.test");
    let approved = device_decide(&base, &from_the_device_page(&session), &typed, true);
    assert_eq!(approved.status().as_u16(), 200);
    assert_eq!(body(approved), json!({ "status": "approved" }));
    // A code that was answered is not shown again.
    let spent = describe_device(&base, &user_code);
    assert_eq!(spent.status().as_u16(), 404);
    assert_eq!(body(spent)["error"], json!("invalid_user_code"));

    // 5. The next poll — after the interval — is a session of the person's.
    waited(&s);
    let issued = poll(&base, &client_id, &device_code);
    assert_eq!(issued.status().as_u16(), 200);
    let issued = body(issued);
    assert_eq!(issued["token_type"], json!("Bearer"));
    assert_eq!(issued["expires_in"], json!(60 * 60));
    let access_token = issued["access_token"]
        .as_str()
        .expect("a token")
        .to_string();
    let listed = mcp(&base, Some(&access_token), "tools/list", json!({}));
    assert_eq!(listed.status().as_u16(), 200);
    assert!(body(listed)["result"]["tools"].is_array());

    // 6. A device code works once.
    waited(&s);
    assert_eq!(
        poll_refused(&base, &client_id, &device_code),
        "invalid_grant"
    );
    assert!(device_status(&s).is_empty(), "the code is gone");

    // 7. It renews like any connected application.
    let refreshed = exchange(
        &base,
        &[
            ("grant_type", "refresh_token"),
            (
                "refresh_token",
                issued["refresh_token"].as_str().expect("a refresh token"),
            ),
            ("client_id", &client_id),
        ],
    );
    assert_eq!(refreshed.status().as_u16(), 200);

    // 8. The person sees it among their applications, said the way it was
    //    connected: there is no address it was answered at.
    let applications = body(
        client()
            .get(format!("{base}/auth/applications"))
            .header(reqwest::header::COOKIE, &session)
            .send()
            .expect("responds"),
    );
    let entries = applications["applications"]
        .as_array()
        .expect("a list")
        .clone();
    assert_eq!(entries.len(), 1, "{applications}");
    assert_eq!(entries[0]["client_name"], json!("Conformance CLI"));
    assert_eq!(
        entries[0]["redirect_address"],
        json!("a device (signed in with a code)")
    );
}

/// A person who says no: the device is told so once, and then the code is
/// nothing at all.
#[test]
fn a_device_the_person_refused_is_told_so_once() {
    let s = suite("mcp_oauth_device_deny", &[]);
    let base = s.base_url();
    let client_id = register_device(&base, "Conformance CLI");
    let (device_code, user_code) = started_device(&base, &client_id);
    let session = signed_in(&s, &base, "ada@example.test");

    let denied = device_decide(&base, &from_the_device_page(&session), &user_code, false);
    assert_eq!(denied.status().as_u16(), 200);
    assert_eq!(body(denied), json!({ "status": "denied" }));
    // Answered once: neither approved after nor shown again.
    assert_eq!(
        device_decide(&base, &from_the_device_page(&session), &user_code, true)
            .status()
            .as_u16(),
        404
    );

    assert_eq!(
        poll_refused(&base, &client_id, &device_code),
        "access_denied"
    );
    waited(&s);
    assert_eq!(
        poll_refused(&base, &client_id, &device_code),
        "invalid_grant"
    );
    let grants: i64 = database(&s)
        .query_one("select count(*) from donat.auth_grant", &[])
        .expect("count")
        .get(0);
    assert_eq!(grants, 0, "nothing was connected");
}

/// A code nobody answered in time expires: the page does not show it, the
/// person cannot approve it, and the device is told it expired — once.
#[test]
fn a_device_code_nobody_answered_expires() {
    let s = suite("mcp_oauth_device_expiry", &[]);
    let base = s.base_url();
    let client_id = register_device(&base, "Conformance CLI");
    let (device_code, user_code) = started_device(&base, &client_id);
    let session = signed_in(&s, &base, "ada@example.test");
    database(&s)
        .execute(
            "update donat.auth_device_code set expires_at = now() - interval '1 second'",
            &[],
        )
        .expect("expire the code");

    let shown = describe_device(&base, &user_code);
    assert_eq!(shown.status().as_u16(), 404);
    assert_eq!(body(shown)["error"], json!("invalid_user_code"));
    let approved = device_decide(&base, &from_the_device_page(&session), &user_code, true);
    assert_eq!(approved.status().as_u16(), 404);
    assert_eq!(body(approved)["error"], json!("invalid_user_code"));

    assert_eq!(
        poll_refused(&base, &client_id, &device_code),
        "expired_token"
    );
    assert_eq!(
        poll_refused(&base, &client_id, &device_code),
        "invalid_grant"
    );
}

/// The approval is the person at their own browser, as for every other
/// connection: the session an application holds — as a bearer or dressed as
/// a cookie — approves nothing, and neither does a page on another site.
#[test]
fn the_session_an_application_holds_cannot_approve_a_device() {
    let s = suite("mcp_oauth_device_chain", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let connected_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let code = approved_code(&base, &session, &connected_id);
    let connected = body(code_exchange(&base, &connected_id, &code, VERIFIER));
    let access = connected["access_token"]
        .as_str()
        .expect("a token")
        .to_string();
    let bearer = format!("Bearer {access}");
    let as_a_cookie = format!("{COOKIE}={access}");

    let device_id = register_device(&base, "Conformance CLI");
    let (device_code, user_code) = started_device(&base, &device_id);
    for headers in [
        vec![],
        vec![("authorization", bearer.as_str())],
        vec![("cookie", as_a_cookie.as_str())],
        vec![
            ("cookie", as_a_cookie.as_str()),
            ("origin", PUBLIC_URL),
            ("sec-fetch-site", "same-origin"),
        ],
        // The person's own session, from a page somewhere else.
        vec![
            ("cookie", session.as_str()),
            ("origin", "https://evil.example"),
        ],
        // The person's own session, with a bearer beside it.
        vec![
            ("cookie", session.as_str()),
            ("authorization", bearer.as_str()),
        ],
    ] {
        let refused = device_decide(&base, &headers, &user_code, true);
        assert_eq!(refused.status().as_u16(), 401, "{headers:?}");
        assert_eq!(body(refused)["error"], json!("login_required"));
    }
    assert_eq!(device_status(&s), vec!["pending".to_string()]);
    assert_eq!(
        poll_refused(&base, &device_id, &device_code),
        "authorization_pending"
    );
}

/// A client uses the grant it registered for and no other; a client nobody
/// registered uses neither; and a code is the client's that asked for it.
#[test]
fn a_client_uses_only_the_grant_it_registered_for() {
    let s = suite("mcp_oauth_device_grants", &[]);
    let base = s.base_url();
    let device_id = register_device(&base, "Conformance CLI");
    let browser_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();

    // A device-only client has no address, so it cannot be sent through the
    // consent screen at all.
    let query = authorization_query(&device_id, "client-state");
    let refused = client()
        .get(format!("{base}/oauth/authorize?{query}"))
        .send()
        .expect("authorize responds");
    assert_eq!(refused.status().as_u16(), 400);
    let described = client()
        .get(format!("{base}/oauth/client?{query}"))
        .send()
        .expect("client responds");
    assert_eq!(described.status().as_u16(), 400);
    assert_eq!(body(described)["error"], json!("invalid_client"));

    // A client that registered for the code flow cannot start a device flow.
    let refused = start_device(&base, &[("client_id", &browser_id)]);
    assert_eq!(refused.status().as_u16(), 400);
    assert_eq!(body(refused)["error"], json!("unauthorized_client"));
    // A client nobody registered is not a client.
    for unknown in ["0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11", "not-a-client", ""] {
        let refused = start_device(&base, &[("client_id", unknown)]);
        assert_eq!(refused.status().as_u16(), 401, "{unknown}");
        assert_eq!(body(refused)["error"], json!("invalid_client"));
    }
    // A token for something that is not this deployment is not asked for here.
    let refused = start_device(
        &base,
        &[
            ("client_id", &device_id),
            ("resource", "https://other.example.com/mcp"),
        ],
    );
    assert_eq!(refused.status().as_u16(), 400);
    assert_eq!(body(refused)["error"], json!("invalid_target"));
    assert_eq!(
        start_device(
            &base,
            &[
                ("client_id", &device_id),
                ("resource", &format!("{PUBLIC_URL}/mcp")),
            ],
        )
        .status()
        .as_u16(),
        200
    );

    // A device code is the client's that was given it, and an unknown one is
    // nothing; neither spends the real one.
    let (device_code, _) = started_device(&base, &device_id);
    assert_eq!(
        poll_refused(&base, &browser_id, &device_code),
        "invalid_grant"
    );
    assert_eq!(
        poll_refused(&base, &device_id, "not-a-device-code"),
        "invalid_grant"
    );
    assert_eq!(
        poll_refused(&base, &device_id, &device_code),
        "authorization_pending"
    );

    // What a registration may ask for.
    for refused in [
        json!({ "grant_types": [] }),
        json!({ "grant_types": ["implicit"] }),
        json!({ "grant_types": ["refresh_token"] }),
        json!({ "grant_types": ["client_credentials", DEVICE_GRANT] }),
    ] {
        let response = client()
            .post(format!("{base}/oauth/register"))
            .json(&refused)
            .send()
            .expect("register responds");
        assert_eq!(response.status().as_u16(), 400, "{refused}");
        assert_eq!(
            body(response)["error"],
            json!("invalid_client_metadata"),
            "{refused}"
        );
    }
    for refused in [
        // Asking for the code flow still needs an address to be answered at.
        json!({ "grant_types": ["authorization_code", DEVICE_GRANT] }),
        // An address a device-only client names is held to the same rules.
        json!({ "grant_types": [DEVICE_GRANT], "redirect_uris": ["javascript:alert(1)"] }),
    ] {
        let response = client()
            .post(format!("{base}/oauth/register"))
            .json(&refused)
            .send()
            .expect("register responds");
        assert_eq!(response.status().as_u16(), 400, "{refused}");
        assert_eq!(
            body(response)["error"],
            json!("invalid_redirect_uri"),
            "{refused}"
        );
    }
}

/// A user code is short enough to type, so guessing one is bounded per client
/// address; so is starting device flows.
#[test]
fn guessing_a_user_code_is_bounded_per_client() {
    let s = suite("mcp_oauth_device_bounded", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let too_many = |response: reqwest::blocking::Response, what: &str| {
        assert_eq!(response.status().as_u16(), 429, "{what}");
        assert!(
            response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|seconds| seconds.parse::<u64>().ok())
                .is_some_and(|seconds| seconds > 0),
            "{what}: says when to come back"
        );
        assert_eq!(
            body(response)["error"],
            json!("too_many_requests"),
            "{what}"
        );
    };

    let client_id = register_device(&base, "Conformance CLI");
    let (_, user_code) = started_device(&base, &client_id);
    for attempt in 0..100 {
        let guess = format!("WXYZ-{attempt:04}");
        let response = if attempt % 2 == 0 {
            describe_device(&base, &guess)
        } else {
            device_decide(&base, &from_the_device_page(&session), &guess, true)
        };
        assert_eq!(response.status().as_u16(), 404, "{guess}");
    }
    too_many(
        describe_device(&base, &user_code),
        "the hundred-and-first look",
    );
    too_many(
        device_decide(&base, &from_the_device_page(&session), &user_code, true),
        "the hundred-and-second guess",
    );
    assert_eq!(device_status(&s), vec!["pending".to_string()]);

    // Starting: thirty a minute from one address — one was spent above.
    for _ in 1..30 {
        started_device(&base, &client_id);
    }
    too_many(
        start_device(&base, &[("client_id", &client_id)]),
        "the thirty-first start",
    );
}

/// A device the person approved but has not collected its session yet is an
/// approval on its way, like a code: it ends when the person's sessions do,
/// and it is held against the row again when it is collected.
#[test]
fn an_approved_device_ends_with_its_persons_sessions() {
    let s = suite("mcp_oauth_device_row", &[]);
    let base = s.base_url();
    let client_id = register_device(&base, "Conformance CLI");
    let session = signed_in(&s, &base, "ada@example.test");

    // The row changes between the approval and the poll: the trigger takes
    // the approval with it, and a code still waiting is left alone.
    let (approved_code, approved_user_code) = started_device(&base, &client_id);
    let (_, waiting_user_code) = started_device(&base, &client_id);
    assert_eq!(
        device_decide(
            &base,
            &from_the_device_page(&session),
            &approved_user_code,
            true
        )
        .status()
        .as_u16(),
        200
    );
    database(&s)
        .batch_execute("update donat.auth_user set sessions_valid_after = clock_timestamp()")
        .expect("end the person's sessions");
    assert_eq!(device_status(&s), vec!["pending".to_string()]);
    assert_eq!(
        poll_refused(&base, &client_id, &approved_code),
        "invalid_grant"
    );
    assert_eq!(
        describe_device(&base, &waiting_user_code).status().as_u16(),
        200
    );

    // An approval that reached the table some other way, from a session
    // older than the row's: collected, it yields nothing.
    let session = signed_in(&s, &base, "bob@example.test");
    let (device_code, user_code) = started_device(&base, &client_id);
    assert_eq!(
        device_decide(&base, &from_the_device_page(&session), &user_code, true)
            .status()
            .as_u16(),
        200
    );
    database(&s)
        .batch_execute(
            "update donat.auth_device_code set session_issued_at = 0 where status = 'approved'",
        )
        .expect("age the approval");
    assert_eq!(
        poll_refused(&base, &client_id, &device_code),
        "invalid_grant"
    );
    let grants: i64 = database(&s)
        .query_one("select count(*) from donat.auth_grant", &[])
        .expect("count")
        .get(0);
    assert_eq!(grants, 0, "nothing was connected");
}

// ------------------------------------------------- which clients may connect

/// Where the Claude web client is answered, as the deployments below name it.
const CLAUDE: &str = "https://claude.ai/api/mcp/auth_callback";
/// A list naming the two clients these cases connect — and no device.
const ALLOWED: &str = "http://localhost:33418/, https://claude.ai/api/mcp/";

/// A registration's refusal: its status, its OAuth error and what it says.
fn registration_refused(base: &str, registration: Json) -> (u16, Json) {
    let response = client()
        .post(format!("{base}/oauth/register"))
        .json(&registration)
        .send()
        .expect("register responds");
    (response.status().as_u16(), body(response))
}

/// An authorization request for `client_id` answered at `redirect_uri`.
fn authorization_query_at(client_id: &str, redirect_uri: &str) -> String {
    format!(
        "response_type=code&client_id={client_id}&redirect_uri={}&code_challenge={CHALLENGE}\
         &code_challenge_method=S256&state=client-state",
        redirect_uri.replace(':', "%3A").replace('/', "%2F")
    )
}

/// Every place an authorization request is checked, for a client the list
/// does not name: each refuses it in place — no redirect, anywhere.
fn assert_not_admitted(base: &str, session: &str, client_id: &str, redirect_uri: &str) {
    let query = authorization_query_at(client_id, redirect_uri);
    let authorize = client()
        .get(format!("{base}/oauth/authorize?{query}"))
        .send()
        .expect("authorize responds");
    assert_eq!(authorize.status().as_u16(), 400, "{redirect_uri}");
    assert!(
        authorize.headers().get(reqwest::header::LOCATION).is_none(),
        "refused in place"
    );
    let described = client()
        .get(format!("{base}/oauth/client?{query}"))
        .send()
        .expect("client responds");
    assert_eq!(described.status().as_u16(), 400);
    assert_eq!(body(described)["error"], json!("unauthorized_client"));
    let approved = client()
        .post(format!("{base}/oauth/authorize"))
        .header(reqwest::header::COOKIE, session)
        .json(&json!({
            "response_type": "code",
            "client_id": client_id,
            "redirect_uri": redirect_uri,
            "code_challenge": CHALLENGE,
            "code_challenge_method": "S256",
            "state": "client-state",
            "approve": true
        }))
        .send()
        .expect("authorize responds");
    assert_eq!(approved.status().as_u16(), 400);
    assert_eq!(body(approved)["error"], json!("unauthorized_client"));
}

/// A deployment that names the applications it admits connects those, the
/// whole way, and refuses every other registration — including an address
/// that merely begins with a named host's name.
#[test]
fn only_the_applications_a_deployment_names_may_connect() {
    let s = suite(
        "mcp_oauth_allowed_clients",
        &[("DONAT_AUTH_ALLOWED_CLIENTS", ALLOWED)],
    );
    let base = s.base_url();

    // A named application registers and connects as ever.
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let session = signed_in(&s, &base, "ada@example.test");
    let code = approved_code(&base, &session, &client_id);
    let tokens = code_exchange(&base, &client_id, &code, VERIFIER);
    assert_eq!(tokens.status().as_u16(), 200);
    let access = body(tokens)["access_token"]
        .as_str()
        .expect("a session")
        .to_string();
    assert_eq!(
        mcp(&base, Some(&access), "tools/list", json!({}))
            .status()
            .as_u16(),
        200
    );
    assert_eq!(register(&base, &[CLAUDE])["redirect_uris"], json!([CLAUDE]));

    // Anybody else is refused at the door.
    for redirect_uris in [
        json!(["https://elsewhere.example/callback"]),
        json!(["https://claude.ai.evil.example/api/mcp/auth_callback"]),
        json!(["https://claude.ai/somewhere-else/callback"]),
        json!(["http://127.0.0.1:33418/callback"]),
        // One address the list does not name is enough.
        json!([REDIRECT, "https://elsewhere.example/callback"]),
    ] {
        let (status, refused) =
            registration_refused(&base, json!({ "redirect_uris": redirect_uris }));
        assert_eq!(status, 400, "{redirect_uris}");
        assert_eq!(refused["error"], json!("invalid_redirect_uri"), "{refused}");
        assert!(
            refused["error_description"]
                .as_str()
                .is_some_and(|said| said.contains("admits only named applications")),
            "{refused}"
        );
    }
    // A device is answered at no address, so nothing names it but `device`,
    // which this list does not say.
    let (status, refused) = registration_refused(
        &base,
        json!({ "grant_types": [DEVICE_GRANT, "refresh_token"] }),
    );
    assert_eq!(status, 400);
    assert_eq!(refused["error"], json!("invalid_redirect_uri"));
    // A named application that also registers for the device grant connects
    // through the browser, and is not handed device codes.
    let both = registration_refused(
        &base,
        json!({
            "redirect_uris": [REDIRECT],
            "grant_types": ["authorization_code", DEVICE_GRANT, "refresh_token"]
        }),
    );
    assert_eq!(both.0, 201, "{}", both.1);
    let started = start_device(
        &base,
        &[("client_id", both.1["client_id"].as_str().expect("an id"))],
    );
    assert_eq!(started.status().as_u16(), 400);
    assert_eq!(body(started)["error"], json!("unauthorized_client"));
    let clients: i64 = database(&s)
        .query_one("select count(*) from donat.auth_client", &[])
        .expect("count")
        .get(0);
    assert_eq!(clients, 3, "only the named applications were recorded");
}

/// The list is checked when a client is used, not only when it registers: a
/// client recorded while registration was open — or under a list since
/// changed — is refused once the deployment names who it admits.
#[test]
fn a_client_registered_before_the_list_is_refused_once_it_is_set() {
    let mut s = suite("mcp_oauth_allowed_later", &[]);
    let base = s.base_url();
    let named = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let elsewhere = "https://elsewhere.example/callback";
    let stranger = register(&base, &[elsewhere])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let device = register_device(&base, "Conformance CLI");
    let session = signed_in(&s, &base, "ada@example.test");

    s.set_engine_env_for_restart("DONAT_AUTH_ALLOWED_CLIENTS", ALLOWED);
    s.restart_with(|_| {});
    let base = s.base_url();

    assert_not_admitted(&base, &session, &stranger, elsewhere);
    let started = start_device(&base, &[("client_id", &device)]);
    assert_eq!(started.status().as_u16(), 400);
    assert_eq!(body(started)["error"], json!("unauthorized_client"));
    // The named one is still sent to the consent screen, and approved.
    let authorize = client()
        .get(format!(
            "{base}/oauth/authorize?{}",
            authorization_query(&named, "client-state")
        ))
        .send()
        .expect("authorize responds");
    assert_eq!(authorize.status().as_u16(), 302);
    assert!(location(&authorize).starts_with("/connect?"));
    let code = approved_code(&base, &session, &named);
    assert_eq!(
        code_exchange(&base, &named, &code, VERIFIER)
            .status()
            .as_u16(),
        200
    );

    // A list that names devices connects them again.
    s.set_engine_env_for_restart("DONAT_AUTH_ALLOWED_CLIENTS", &format!("{ALLOWED}, device"));
    s.restart_with(|_| {});
    let base = s.base_url();
    assert_eq!(
        start_device(&base, &[("client_id", &device)])
            .status()
            .as_u16(),
        200
    );
    assert_eq!(register_device(&base, "Another CLI").len(), 36);
    assert_not_admitted(&base, &session, &stranger, elsewhere);
}

// ------------------------------------------------------------- the journal

/// The journal's rows of `kind`, once there are `count` of them.
fn journaled(s: &Running, kind: &str, count: usize) -> Vec<Json> {
    donat_conformance::journal::journaled(s.db_url(), kind, count)
}

/// A connection leaves a row when it starts and when it ends, saying which
/// application and whose account — and none for the refreshes in between,
/// which are the ordinary life of a connected application.
#[test]
fn the_journal_records_what_happens_to_a_connection() {
    let s = suite("mcp_oauth_journal", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let ada: String = database(&s)
        .query_one("select user_id from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let connect = || {
        let code = approved_code(&base, &session, &client_id);
        body(code_exchange(&base, &client_id, &code, VERIFIER))
    };

    // Connected, then renewed twice: one row.
    let first = connect();
    let mut refresh = first["refresh_token"]
        .as_str()
        .expect("a refresh token")
        .to_string();
    for _ in 0..2 {
        let renewed = exchange(
            &base,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
                ("client_id", &client_id),
            ],
        );
        assert_eq!(renewed.status().as_u16(), 200);
        refresh = body(renewed)["refresh_token"]
            .as_str()
            .expect("a refresh token")
            .to_string();
    }
    let connected = journaled(&s, "application_connected", 1);
    assert_eq!(connected[0]["user_id"], json!(ada));
    assert_eq!(connected[0]["client_id"], json!(client_id));

    // The person ends it from their account.
    let grant: String = database(&s)
        .query_one("select grant_id::text from donat.auth_grant", &[])
        .expect("the connection")
        .get(0);
    let ended = client()
        .delete(format!("{base}/auth/applications/{grant}"))
        .header(reqwest::header::COOKIE, &session)
        .send()
        .expect("responds");
    assert_eq!(ended.status().as_u16(), 204);
    let ended = journaled(&s, "application_ended", 1);
    assert_eq!(ended[0]["user_id"], json!(ada));
    assert_eq!(ended[0]["client_id"], json!(client_id));

    // Connected again, and the application signs itself out.
    let second = connect();
    let revoked = client()
        .post(format!("{base}/oauth/revoke"))
        .form(&[
            (
                "token",
                second["refresh_token"].as_str().expect("a refresh token"),
            ),
            ("client_id", &client_id),
        ])
        .send()
        .expect("revoke responds");
    assert_eq!(revoked.status().as_u16(), 200);
    let revoked = journaled(&s, "application_revoked", 1);
    assert_eq!(revoked[0]["user_id"], json!(ada));
    assert_eq!(revoked[0]["client_id"], json!(client_id));
    // A token that ends nothing records nothing.
    assert_eq!(
        client()
            .post(format!("{base}/oauth/revoke"))
            .form(&[("token", "not-a-token"), ("client_id", &client_id)])
            .send()
            .expect("revoke responds")
            .status()
            .as_u16(),
        200
    );

    // A device: approved by the person, connected by its poll; another
    // refused.
    let device = register_device(&base, "Conformance CLI");
    let (device_code, user_code) = started_device(&base, &device);
    assert_eq!(
        device_decide(&base, &from_the_device_page(&session), &user_code, true)
            .status()
            .as_u16(),
        200
    );
    let approved = journaled(&s, "device_approved", 1);
    assert_eq!(approved[0]["user_id"], json!(ada));
    assert_eq!(approved[0]["client_id"], json!(device));
    assert_eq!(poll(&base, &device, &device_code).status().as_u16(), 200);
    let connected = journaled(&s, "application_connected", 3);
    assert_eq!(connected[2]["client_id"], json!(device));
    let (_, refused_code) = started_device(&base, &device);
    assert_eq!(
        device_decide(&base, &from_the_device_page(&session), &refused_code, false)
            .status()
            .as_u16(),
        200
    );
    let denied = journaled(&s, "device_denied", 1);
    assert_eq!(denied[0]["user_id"], json!(ada));
    assert_eq!(denied[0]["client_id"], json!(device));

    // Everything once, and no secret anywhere.
    let journal = donat_conformance::journal::journal(s.db_url());
    let count = |kind: &str| journal.iter().filter(|row| row["kind"] == kind).count();
    assert_eq!(count("application_connected"), 3, "{journal:?}");
    assert_eq!(count("application_ended"), 1);
    assert_eq!(count("application_revoked"), 1);
    let everything = serde_json::to_string(&journal).expect("text");
    for secret in [
        refresh.as_str(),
        first["access_token"].as_str().expect("a token"),
        device_code.as_str(),
        user_code.as_str(),
    ] {
        assert!(!everything.contains(secret), "a secret in {everything}");
    }
}

// ------------------------------------------------------------ review cases

/// Connect a client answered at `redirect_uri` the whole way: approved by the
/// person, the code exchanged. The token endpoint's answer.
fn connected_at(base: &str, session: &str, client_id: &str, redirect_uri: &str) -> Json {
    let code = approved_code_at(base, session, client_id, redirect_uri);
    let response = exchange(
        base,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("code_verifier", VERIFIER),
        ],
    );
    assert_eq!(response.status().as_u16(), 200, "connected");
    body(response)
}

/// Approve a client answered at `redirect_uri`, and return its code.
fn approved_code_at(base: &str, session: &str, client_id: &str, redirect_uri: &str) -> String {
    let response = client()
        .post(format!("{base}/oauth/authorize"))
        .header(reqwest::header::COOKIE, session)
        .json(&json!({
            "response_type": "code",
            "client_id": client_id,
            "redirect_uri": redirect_uri,
            "code_challenge": CHALLENGE,
            "code_challenge_method": "S256",
            "state": "client-state",
            "approve": true
        }))
        .send()
        .expect("authorize responds");
    assert_eq!(response.status().as_u16(), 200, "approved");
    let redirect_to = body(response)["redirect_to"]
        .as_str()
        .expect("where to send the browser")
        .to_string();
    query_of(&redirect_to).get("code").expect("a code").clone()
}

fn refresh(base: &str, client_id: &str, refresh_token: &str) -> reqwest::blocking::Response {
    exchange(
        base,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", client_id),
        ],
    )
}

#[track_caller]
fn assert_unauthorized_client(response: reqwest::blocking::Response, what: &str) {
    assert_eq!(response.status().as_u16(), 400, "{what}");
    assert_eq!(
        body(response)["error"],
        json!("unauthorized_client"),
        "{what}"
    );
}

/// The list of admitted clients is held at the token endpoint too, for every
/// grant, and at the device page: a client recorded while registration was
/// open does not go on renewing, redeeming a code it already holds, or
/// collecting a device approval once the deployment names who it admits.
#[test]
fn a_client_the_list_does_not_admit_is_refused_at_the_token_endpoint_and_the_device_page() {
    let mut s = suite("mcp_oauth_allowed_token", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let elsewhere = "https://elsewhere.example/callback";
    let stranger = register(&base, &[elsewhere])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let named = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let device = register_device(&base, "Conformance CLI");

    // While registration is open, each is connected or on its way.
    let stranger_tokens = connected_at(&base, &session, &stranger, elsewhere);
    let stranger_code = approved_code_at(&base, &session, &stranger, elsewhere);
    let named_tokens = connected_at(&base, &session, &named, REDIRECT);
    let (pending_code, pending_user_code) = started_device(&base, &device);
    let (approved_code, approved_user_code) = started_device(&base, &device);
    assert_eq!(
        device_decide(
            &base,
            &from_the_device_page(&session),
            &approved_user_code,
            true
        )
        .status()
        .as_u16(),
        200
    );

    s.set_engine_env_for_restart("DONAT_AUTH_ALLOWED_CLIENTS", ALLOWED);
    s.restart_with(|_| {});
    let base = s.base_url();

    assert_unauthorized_client(
        refresh(
            &base,
            &stranger,
            stranger_tokens["refresh_token"]
                .as_str()
                .expect("a refresh token"),
        ),
        "a refresh",
    );
    assert_unauthorized_client(
        exchange(
            &base,
            &[
                ("grant_type", "authorization_code"),
                ("code", &stranger_code),
                ("client_id", &stranger),
                ("redirect_uri", elsewhere),
                ("code_verifier", VERIFIER),
            ],
        ),
        "a code approved before the list",
    );
    assert_unauthorized_client(
        poll(&base, &device, &pending_code),
        "a device still waiting",
    );
    assert_unauthorized_client(
        poll(&base, &device, &approved_code),
        "a device approved before the list",
    );
    assert_unauthorized_client(
        describe_device(&base, &pending_user_code),
        "the device page's description",
    );
    assert_unauthorized_client(
        device_decide(
            &base,
            &from_the_device_page(&session),
            &pending_user_code,
            true,
        ),
        "the person's answer to a device",
    );
    let mut statuses = device_status(&s);
    statuses.sort();
    assert_eq!(
        statuses,
        vec!["approved".to_string(), "pending".to_string()],
        "the device page changed nothing"
    );
    let grants: i64 = database(&s)
        .query_one("select count(*) from donat.auth_grant", &[])
        .expect("count")
        .get(0);
    assert_eq!(grants, 2, "nothing new was connected");

    // The named client renews as ever.
    assert_eq!(
        refresh(
            &base,
            &named,
            named_tokens["refresh_token"]
                .as_str()
                .expect("a refresh token"),
        )
        .status()
        .as_u16(),
        200
    );
}

/// A client is handed a refresh token only if it registered for refresh
/// tokens, and redeems one only then. A registration that names no grants is
/// a browser client with refresh tokens, as it always was.
#[test]
fn a_client_that_did_not_register_for_refresh_tokens_gets_none() {
    use sha2::{Digest, Sha256};
    let s = suite("mcp_oauth_grant_types", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let registered = client()
        .post(format!("{base}/oauth/register"))
        .json(&json!({
            "client_name": "Codes only",
            "redirect_uris": [REDIRECT],
            "grant_types": ["authorization_code"]
        }))
        .send()
        .expect("register responds");
    assert_eq!(registered.status().as_u16(), 201);
    let codes_only = body(registered)["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();

    let tokens = connected_at(&base, &session, &codes_only, REDIRECT);
    assert!(tokens["access_token"].is_string(), "{tokens}");
    assert!(
        tokens.get("refresh_token").is_none(),
        "no refresh token for a client that did not ask for them: {tokens}"
    );
    let stored: i64 = database(&s)
        .query_one("select count(*) from donat.auth_refresh_token", &[])
        .expect("count")
        .get(0);
    assert_eq!(stored, 0);

    // One that reached the table some other way redeems nothing.
    let refresh_token = "a-refresh-token-that-reached-the-table-some-other-way";
    let hashed: String = Sha256::digest(refresh_token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    database(&s)
        .execute(
            "insert into donat.auth_refresh_token (token_hash, grant_id) \
             select $1, grant_id from donat.auth_grant",
            &[&hashed],
        )
        .expect("a refresh token");
    assert_unauthorized_client(
        refresh(&base, &codes_only, refresh_token),
        "a refresh by a client that did not register for it",
    );

    // A registration naming no grants still renews.
    let default = register(&base, &[REDIRECT]);
    assert_eq!(
        default["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    let default_id = default["client_id"].as_str().expect("a client id");
    let tokens = connected_at(&base, &session, default_id, REDIRECT);
    assert_eq!(
        refresh(
            &base,
            default_id,
            tokens["refresh_token"].as_str().expect("a refresh token"),
        )
        .status()
        .as_u16(),
        200
    );
}

/// A connection nothing can renew any more — every refresh token it was
/// handed ran out, and it was last used more than thirty days ago — is gone:
/// it is not listed, and its row is swept.
#[test]
fn a_connection_that_can_no_longer_be_renewed_is_gone() {
    let s = suite("mcp_oauth_stale_grants", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let stale_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    connected_at(&base, &session, &stale_id, REDIRECT);
    database(&s)
        .batch_execute(
            "update donat.auth_refresh_token set expires_at = now() - interval '1 day';
             update donat.auth_grant set last_used_at = now() - interval '31 days', \
                                        created_at = now() - interval '61 days';",
        )
        .expect("age the connection");
    // Another, used recently, stays.
    let fresh_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    connected_at(&base, &session, &fresh_id, REDIRECT);

    let listed = body(
        client()
            .get(format!("{base}/auth/applications"))
            .header(reqwest::header::COOKIE, &session)
            .send()
            .expect("responds"),
    );
    let entries = listed["applications"].as_array().expect("a list");
    assert_eq!(entries.len(), 1, "{listed}");
    let left: Vec<String> = database(&s)
        .query("select client_id::text from donat.auth_grant", &[])
        .expect("grants")
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(left, vec![fresh_id], "the stale connection was swept");
}

/// Revocation is bounded per client address like every other OAuth route:
/// it answers `200` to anything, so without a bound it is a free way to make
/// the engine look tokens up.
#[test]
fn revocation_is_bounded_per_client() {
    let s = suite("mcp_oauth_revoke_bounded", &[]);
    let base = s.base_url();
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let revoke = || {
        client()
            .post(format!("{base}/oauth/revoke"))
            .form(&[("token", "not-a-token"), ("client_id", client_id.as_str())])
            .send()
            .expect("revoke responds")
    };
    for _ in 0..100 {
        assert_eq!(revoke().status().as_u16(), 200);
    }
    let refused = revoke();
    assert_eq!(refused.status().as_u16(), 429);
    assert!(
        refused
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|seconds| seconds.parse::<u64>().ok())
            .is_some_and(|seconds| seconds > 0),
        "says when to come back"
    );
    assert_eq!(body(refused)["error"], json!("too_many_requests"));
}

/// A connection ended by its id written in capitals ends at once on the
/// replica that ended it, even when that replica had just checked it.
#[test]
fn a_connection_ended_by_its_id_in_capitals_ends_at_once() {
    let s = suite("mcp_oauth_end_capitals", &[]);
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let client_id = register(&base, &[REDIRECT])["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let tokens = connected_at(&base, &session, &client_id, REDIRECT);
    let access = tokens["access_token"].as_str().expect("a token");
    assert_eq!(
        mcp(&base, Some(access), "tools/list", json!({}))
            .status()
            .as_u16(),
        200,
        "remembered as standing"
    );
    let grant: String = database(&s)
        .query_one("select grant_id::text from donat.auth_grant", &[])
        .expect("the connection")
        .get(0);
    let ended = client()
        .delete(format!("{base}/auth/applications/{}", grant.to_uppercase()))
        .header(reqwest::header::COOKIE, &session)
        .send()
        .expect("responds");
    assert_eq!(ended.status().as_u16(), 204);
    assert_eq!(
        mcp(&base, Some(access), "tools/list", json!({}))
            .status()
            .as_u16(),
        401,
        "ended at once"
    );
}
