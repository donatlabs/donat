//! Access keys: a session for a program that acts without a browser.
//!
//! A script, a CI job or an agent running unattended cannot sign in at a
//! page. It is handed a key instead — and a key is not a second kind of
//! credential: it is a session the engine signed, verified by the same code as
//! every session, for the one row it names and the role that row held, with
//! one more claim (`key_id`) naming the row in `donat.auth_key` that keeps it
//! alive. So it ends when that row is revoked or expires, when its person's
//! row changes, and when its role stops being one the metadata declares.
//!
//! Like a session handed to an application, a key is not the person at their
//! browser: it cannot issue keys, approve an application, or sign anybody out
//! of everything.
//!
//! A person issues keys for themselves at `/auth/keys`. An operator issues one
//! for a service account at deploy time, with `donat auth key` — there is no
//! HTTP surface that issues a key for somebody else.

use base64::Engine as _;
use donat_conformance::browser::{client, cookie_pair};
use donat_conformance::{
    FixtureColumn, FixtureColumnType, Running, Suite, TableFixture, engine_binary,
};
use serde_json::{Value as Json, json};

const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";
const PUBLIC_URL: &str = "http://127.0.0.1:0";
const COOKIE: &str = "donat_session";
const PASSWORD: &str = "correct horse battery staple";
const REDIRECT: &str = "http://localhost:33418/callback";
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

fn suite(name: &str) -> Running {
    let running = Suite::new(name)
        .no_authentication()
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .start();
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

fn sql(suite: &Running, statement: &str) {
    database(suite)
        .batch_execute(statement)
        .unwrap_or_else(|error| panic!("{statement}: {error}"));
}

/// Run `donat auth …` against the suite's database, the way an operator
/// would: what it printed, or what it complained about.
fn try_donat_auth(suite: &Running, args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(engine_binary())
        .arg("auth")
        .args(args)
        .env("DONAT_DATABASE_URL", suite.db_url())
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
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
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

fn donat_auth(suite: &Running, args: &[&str], stdin: Option<&str>) -> String {
    try_donat_auth(suite, args, stdin)
        .unwrap_or_else(|complaint| panic!("donat auth {args:?} failed: {complaint}"))
}

/// Create a person with a password from the command line and sign them in:
/// the session cookie their browser would hold.
fn signed_in(suite: &Running, base: &str, email: &str) -> String {
    donat_auth(
        suite,
        &["user", "--email", email, "--role", "operator"],
        None,
    );
    donat_auth(
        suite,
        &["set-password", "--email", email, "--no-change-required"],
        Some(&format!("{PASSWORD}\n")),
    );
    sign_in(base, email)
}

fn sign_in(base: &str, email: &str) -> String {
    let response = client()
        .post(format!("{base}/auth/login"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .expect("the engine responds");
    assert_eq!(response.status().as_u16(), 200);
    cookie_pair(&response, COOKIE).expect("a session")
}

fn body(response: reqwest::blocking::Response) -> Json {
    response.json::<Json>().expect("a JSON body")
}

/// How a request presents a credential: the person's browser cookie, or a
/// key presented as a program presents it — or dressed as a browser's cookie.
#[derive(Clone, Copy)]
enum As<'a> {
    Cookie(&'a str),
    Bearer(&'a str),
    KeyAsCookie(&'a str),
}

fn with(
    request: reqwest::blocking::RequestBuilder,
    who: As<'_>,
) -> reqwest::blocking::RequestBuilder {
    match who {
        As::Cookie(cookie) => request.header(reqwest::header::COOKIE, cookie),
        As::Bearer(key) => request.bearer_auth(key),
        As::KeyAsCookie(key) => request.header(reqwest::header::COOKIE, format!("{COOKIE}={key}")),
    }
}

fn create_key(base: &str, who: As<'_>, request: &Json) -> reqwest::blocking::Response {
    with(client().post(format!("{base}/auth/keys")), who)
        .json(request)
        .send()
        .expect("the engine responds")
}

/// Create a key and answer `(id, key)`.
fn created(base: &str, cookie: &str, request: &Json) -> (String, String) {
    let response = create_key(base, As::Cookie(cookie), request);
    assert_eq!(response.status().as_u16(), 201, "a key is created");
    assert_eq!(
        response
            .headers()
            .get(reqwest::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let issued = body(response);
    (
        issued["id"].as_str().expect("an id").to_string(),
        issued["key"].as_str().expect("the key").to_string(),
    )
}

fn list_keys(base: &str, who: As<'_>) -> reqwest::blocking::Response {
    with(client().get(format!("{base}/auth/keys")), who)
        .send()
        .expect("the engine responds")
}

fn revoke_key(base: &str, who: As<'_>, id: &str) -> reqwest::blocking::Response {
    with(client().delete(format!("{base}/auth/keys/{id}")), who)
        .send()
        .expect("the engine responds")
}

fn rotate_key(base: &str, who: As<'_>, id: &str, request: &Json) -> reqwest::blocking::Response {
    with(client().post(format!("{base}/auth/keys/{id}/rotate")), who)
        .json(request)
        .send()
        .expect("the engine responds")
}

/// Rotate a key and answer the new `(id, key)`.
fn rotated(base: &str, cookie: &str, id: &str, request: &Json) -> (String, String) {
    let response = rotate_key(base, As::Cookie(cookie), id, request);
    assert_eq!(response.status().as_u16(), 201, "the key is rotated");
    let issued = body(response);
    (
        issued["id"].as_str().expect("an id").to_string(),
        issued["key"].as_str().expect("the key").to_string(),
    )
}

/// GraphQL with a key as the bearer.
fn graphql(base: &str, key: &str) -> Json {
    body(
        client()
            .post(format!("{base}/v1/graphql"))
            .bearer_auth(key)
            .json(&json!({ "query": "{ note { id body } }" }))
            .send()
            .expect("graphql responds"),
    )
}

fn answers(base: &str, key: &str) -> bool {
    graphql(base, key)["data"]["note"][0]["id"] == json!(1)
}

#[track_caller]
fn assert_refused(base: &str, key: &str, what: &str) {
    let refused = graphql(base, key);
    assert_eq!(
        refused["errors"][0]["extensions"]["code"],
        json!("invalid-jwt"),
        "{what}: {refused}"
    );
}

/// Wait for a key to be refused: for a change the serving replica did not
/// make itself — a revocation from the command line — and so learns when it
/// next looks at the row, within the few seconds it remembers one for.
#[track_caller]
fn assert_refused_soon(base: &str, key: &str, what: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let response = graphql(base, key);
        if response["errors"][0]["extensions"]["code"] == json!("invalid-jwt") {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{what}: still answered: {response}"
        );
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// The twin of `assert_refused_soon`: a replica remembers what it learned
/// about a key for a few seconds, so a key given back is answered once that
/// has passed.
#[track_caller]
fn assert_answers_soon(base: &str, key: &str, what: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !answers(base, key) {
        assert!(
            std::time::Instant::now() < deadline,
            "{what}: still refused"
        );
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn mcp(base: &str, key: &str, method: &str, params: Json) -> reqwest::blocking::Response {
    client()
        .post(format!("{base}/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .bearer_auth(key)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .send()
        .expect("mcp responds")
}

/// The payload of a token, read without its signature.
fn payload(token: &str) -> Json {
    let part = token.split('.').nth(1).expect("a JWT");
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part)
        .expect("base64url");
    serde_json::from_slice(&bytes).expect("a JSON payload")
}

fn epoch_of(suite: &Running, column: &str, key_id: &str) -> Option<i64> {
    database(suite)
        .query_one(
            &format!(
                "select floor(extract(epoch from {column}))::bigint \
                 from donat.auth_key where key_id = $1::text::uuid"
            ),
            &[&key_id],
        )
        .expect("the key's row")
        .get(0)
}

fn now() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_secs(),
    )
    .expect("a time")
}

/// A person issues a key for themselves. Its value is shown once, and works
/// as a bearer on GraphQL and on `/mcp` under the person's role. The list
/// shows the key and never its value. The key itself is not the person at
/// their browser — it cannot list, issue, revoke or rotate keys, approve an
/// application or sign out everywhere, however it is presented. Revoked, it
/// is refused on the next request.
#[test]
fn a_person_issues_a_key_that_acts_as_them_and_nothing_more() {
    let s = suite("auth_keys_issue");
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");

    let response = create_key(
        &base,
        As::Cookie(&session),
        &json!({ "name": "nightly export" }),
    );
    assert_eq!(response.status().as_u16(), 201);
    let issued = body(response);
    assert_eq!(issued["name"], json!("nightly export"));
    let id = issued["id"].as_str().expect("an id").to_string();
    let key = issued["key"].as_str().expect("the key").to_string();
    // Ninety days unless the person says otherwise.
    let expires = epoch_of(&s, "expires_at", &id).expect("an expiry");
    assert!(
        (expires - (now() + 90 * 86_400)).abs() < 120,
        "ninety days from now: {expires}"
    );
    assert!(issued["expires_at"].is_string(), "{issued}");

    // A key is a session of the person's: GraphQL and MCP answer it under
    // their one role.
    assert!(answers(&base, &key));
    assert_eq!(
        mcp(
            &base,
            &key,
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "conformance", "version": "0" }
            }),
        )
        .status()
        .as_u16(),
        200
    );
    let rows = body(mcp(
        &base,
        &key,
        "tools/call",
        json!({ "name": "query", "arguments": { "table": "note", "columns": ["id", "body"] } }),
    ));
    assert_eq!(
        rows["result"]["structuredContent"]["rows"],
        json!([{ "id": 1, "body": "visible to the operator" }]),
        "{rows}"
    );

    // The list shows it, when it was last used, and never its value.
    let listed = list_keys(&base, As::Cookie(&session));
    assert_eq!(listed.status().as_u16(), 200);
    let listed = body(listed);
    assert!(!listed.to_string().contains(&key), "{listed}");
    let entries = listed["keys"].as_array().expect("a list");
    assert_eq!(entries.len(), 1, "{listed}");
    let entry = &entries[0];
    assert_eq!(entry["id"], json!(id));
    assert_eq!(entry["name"], json!("nightly export"));
    assert!(entry["created_at"].is_string(), "{entry}");
    assert!(entry["expires_at"].is_string(), "{entry}");
    assert!(entry["last_used_at"].is_string(), "used just now: {entry}");
    assert_eq!(entry["revoke_at"], Json::Null);
    assert!(entry.get("key").is_none(), "{entry}");

    // The key is not the person at their browser — as a bearer, or sent the
    // way a browser sends the person's session.
    let client_id = body(
        client()
            .post(format!("{base}/oauth/register"))
            .json(&json!({ "client_name": "Agent", "redirect_uris": [REDIRECT] }))
            .send()
            .expect("register responds"),
    )["client_id"]
        .as_str()
        .expect("a client id")
        .to_string();
    let approve = |who: As<'_>| {
        with(client().post(format!("{base}/oauth/authorize")), who)
            .json(&json!({
                "response_type": "code",
                "client_id": client_id,
                "redirect_uri": REDIRECT,
                "code_challenge": CHALLENGE,
                "code_challenge_method": "S256",
                "state": "client-state",
                "approve": true
            }))
            .send()
            .expect("authorize responds")
    };
    for who in [As::Bearer(&key), As::KeyAsCookie(&key)] {
        let listing = list_keys(&base, who);
        assert_eq!(listing.status().as_u16(), 401);
        assert_eq!(body(listing)["error"], json!("not_signed_in"));
        assert_eq!(
            create_key(&base, who, &json!({ "name": "another" }))
                .status()
                .as_u16(),
            401
        );
        assert_eq!(revoke_key(&base, who, &id).status().as_u16(), 401);
        assert_eq!(
            rotate_key(&base, who, &id, &json!({})).status().as_u16(),
            401
        );
        assert_eq!(approve(who).status().as_u16(), 401);
        assert_eq!(
            with(client().post(format!("{base}/auth/logout/everywhere")), who)
                .send()
                .expect("responds")
                .status()
                .as_u16(),
            401
        );
        assert_eq!(
            with(client().get(format!("{base}/auth/applications")), who)
                .send()
                .expect("responds")
                .status()
                .as_u16(),
            401
        );
    }
    let codes: i64 = database(&s)
        .query_one("select count(*) from donat.auth_code", &[])
        .expect("count")
        .get(0);
    assert_eq!(codes, 0, "no approval was recorded");
    let keys: i64 = database(&s)
        .query_one("select count(*) from donat.auth_key", &[])
        .expect("count")
        .get(0);
    assert_eq!(keys, 1, "no key was issued by a key");
    // The person's own browser, the same way, still approves.
    assert_eq!(approve(As::Cookie(&session)).status().as_u16(), 200);
    assert!(answers(&base, &key), "nothing above ended the key");

    // Revoked, it is refused on the very next request, on GraphQL and MCP.
    let revoked = revoke_key(&base, As::Cookie(&session), &id);
    assert_eq!(revoked.status().as_u16(), 204);
    assert_refused(&base, &key, "a revoked key");
    let challenged = mcp(&base, &key, "tools/list", json!({}));
    assert_eq!(challenged.status().as_u16(), 401);
    let listed = body(list_keys(&base, As::Cookie(&session)));
    assert!(listed["keys"][0]["revoke_at"].is_string(), "{listed}");
    // Revoking it again finds no live key.
    assert_eq!(
        revoke_key(&base, As::Cookie(&session), &id)
            .status()
            .as_u16(),
        404
    );
}

/// Rotating a key issues a new one under the same name and lifetime, and lets
/// the old one go on working for the grace period asked for — after which it
/// is refused. With no grace period it stops at once.
#[test]
fn a_rotated_key_keeps_working_for_its_grace_period_and_then_stops() {
    let s = suite("auth_keys_rotate");
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let (first_id, first) = created(
        &base,
        &session,
        &json!({ "name": "deploy", "expires_in_days": 10 }),
    );
    assert!(answers(&base, &first));

    let response = rotate_key(
        &base,
        As::Cookie(&session),
        &first_id,
        &json!({ "grace_seconds": 3600 }),
    );
    assert_eq!(response.status().as_u16(), 201);
    let issued = body(response);
    assert_eq!(issued["name"], json!("deploy"));
    let second_id = issued["id"].as_str().expect("an id").to_string();
    let second = issued["key"].as_str().expect("the key").to_string();
    assert_ne!(second_id, first_id);
    assert_ne!(second, first);
    // The new key lives as long as the old one was issued for, from now.
    let lifetime = epoch_of(&s, "expires_at", &second_id).expect("an expiry")
        - epoch_of(&s, "created_at", &second_id).expect("a creation");
    assert_eq!(lifetime, 10 * 86_400);
    // The old one is recorded as going in an hour.
    let goes = epoch_of(&s, "revoke_at", &first_id).expect("a revoke time");
    assert!((goes - (now() + 3600)).abs() < 120, "{goes}");

    // Inside the grace period, both work.
    assert!(
        answers(&base, &first),
        "the old key, inside its grace period"
    );
    assert!(answers(&base, &second), "the new key");

    // Past it, the old one is refused. Rotate again and move that key's
    // revoke time into the past rather than waiting an hour.
    let (third_id, third) = rotated(
        &base,
        &session,
        &second_id,
        &json!({ "grace_seconds": 3600 }),
    );
    sql(
        &s,
        &format!(
            "update donat.auth_key set revoke_at = now() - interval '1 second' \
             where key_id = '{second_id}'"
        ),
    );
    assert_refused(&base, &second, "a rotated key past its grace period");
    assert!(answers(&base, &third));

    // With no grace period, the rotated key stops at once.
    let (_, fourth) = rotated(&base, &session, &third_id, &json!({}));
    assert_refused(&base, &third, "a key rotated with no grace period");
    assert!(answers(&base, &fourth));

    // A key already rotated is not rotated again, and the grace period is
    // bounded at a week.
    let again = rotate_key(&base, As::Cookie(&session), &third_id, &json!({}));
    assert_eq!(again.status().as_u16(), 404);
    assert_eq!(body(again)["error"], json!("key_not_found"));
    let fourth_id = payload(&fourth)["key_id"]
        .as_str()
        .expect("a key id")
        .to_string();
    for grace in [json!(7 * 86_400 + 1), json!(-1)] {
        let refused = rotate_key(
            &base,
            As::Cookie(&session),
            &fourth_id,
            &json!({ "grace_seconds": grace }),
        );
        assert_eq!(refused.status().as_u16(), 400, "grace {grace}");
    }
    assert!(
        answers(&base, &fourth),
        "a refused rotation changed nothing"
    );
}

/// A key ends when its row says it expires, and the token itself expires at
/// the same moment: its `exp` is the row's `expires_at`.
#[test]
fn an_expired_key_is_refused_and_its_token_expires_with_its_row() {
    let s = suite("auth_keys_expiry");
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let (id, key) = created(
        &base,
        &session,
        &json!({ "name": "short", "expires_in_days": 30 }),
    );

    let claims = payload(&key);
    assert_eq!(claims["iss"], json!(PUBLIC_URL));
    assert_eq!(claims["key_id"], json!(id));
    assert!(claims.get("client_id").is_none(), "{claims}");
    let exp = claims["exp"].as_i64().expect("an exp");
    assert_eq!(Some(exp), epoch_of(&s, "expires_at", &id));
    assert!((exp - (now() + 30 * 86_400)).abs() < 120);

    sql(
        &s,
        &format!(
            "update donat.auth_key set created_at = now() - interval '2 seconds', \
                    expires_at = now() - interval '1 second' \
             where key_id = '{id}'"
        ),
    );
    assert_refused(&base, &key, "a key past its expiry");
}

/// A key is a session of its person's, and ends with their row: blocked,
/// given another role, a password changed, every session signed out.
#[test]
fn a_persons_keys_end_when_their_row_changes() {
    let s = suite("auth_keys_row");
    let base = s.base_url();
    let revoked_keys = |email: &str| -> i64 {
        database(&s)
            .query_one(
                "select count(*) from donat.auth_key k join donat.auth_user u using (user_id) \
                 where u.user_email = $1 and k.revoke_at is not null",
                &[&email],
            )
            .expect("count")
            .get(0)
    };

    // Blocked, or given another role: the row's trigger ends the keys.
    for (email, change) in [
        ("blocked@example.test", "blocked = true"),
        ("demoted@example.test", "user_role = 'auditor'"),
    ] {
        let session = signed_in(&s, &base, email);
        let (_, key) = created(&base, &session, &json!({ "name": "ci" }));
        sql(
            &s,
            &format!("update donat.auth_user set {change} where user_email = '{email}'"),
        );
        assert_refused(&base, &key, change);
        assert_eq!(revoked_keys(email), 1, "{change}");
    }

    // A password changed ends every session, keys included.
    let email = "changed@example.test";
    let session = signed_in(&s, &base, email);
    let (_, key) = created(&base, &session, &json!({ "name": "ci" }));
    assert!(answers(&base, &key));
    let changed = client()
        .post(format!("{base}/auth/password"))
        .header(reqwest::header::COOKIE, &session)
        .json(&json!({ "current_password": PASSWORD, "new_password": "a brand new long password" }))
        .send()
        .expect("the engine responds");
    assert_eq!(changed.status().as_u16(), 200);
    assert_refused(&base, &key, "a password changed");
    assert_eq!(revoked_keys(email), 1);

    // Signing out everywhere does too.
    let email = "everywhere@example.test";
    let session = signed_in(&s, &base, email);
    let (_, key) = created(&base, &session, &json!({ "name": "ci" }));
    assert!(answers(&base, &key));
    let everywhere = client()
        .post(format!("{base}/auth/logout/everywhere"))
        .header(reqwest::header::COOKIE, &session)
        .send()
        .expect("the engine responds");
    assert_eq!(everywhere.status().as_u16(), 204);
    assert_refused(&base, &key, "signed out everywhere");
    assert_eq!(revoked_keys(email), 1);

    // And a row deleted takes its keys with it.
    let email = "deleted@example.test";
    let session = signed_in(&s, &base, email);
    let (_, key) = created(&base, &session, &json!({ "name": "ci" }));
    sql(
        &s,
        &format!("delete from donat.auth_user where user_email = '{email}'"),
    );
    assert_refused(&base, &key, "the row deleted");
}

/// A key is its owner's alone: somebody else can neither revoke nor rotate
/// it, and is told it does not exist. A live name is used once per person,
/// the lifetime asked for is bounded, and issuing is throttled per person.
#[test]
fn a_key_is_its_owners_alone_and_what_is_asked_for_is_bounded() {
    let s = suite("auth_keys_owner");
    let base = s.base_url();
    let ada = signed_in(&s, &base, "ada@example.test");
    let bob = signed_in(&s, &base, "bob@example.test");
    let (id, key) = created(&base, &ada, &json!({ "name": "ci" }));

    for refused in [
        revoke_key(&base, As::Cookie(&bob), &id),
        rotate_key(&base, As::Cookie(&bob), &id, &json!({})),
        revoke_key(
            &base,
            As::Cookie(&ada),
            "00000000-0000-4000-8000-000000000000",
        ),
        revoke_key(&base, As::Cookie(&ada), "not-a-key"),
    ] {
        assert_eq!(refused.status().as_u16(), 404);
        assert_eq!(body(refused)["error"], json!("key_not_found"));
    }
    assert!(answers(&base, &key), "nobody else ended it");
    let theirs = body(list_keys(&base, As::Cookie(&bob)));
    assert_eq!(theirs["keys"], json!([]), "{theirs}");

    // Nobody signed in issues nothing.
    let anonymous = client()
        .post(format!("{base}/auth/keys"))
        .json(&json!({ "name": "x" }))
        .send()
        .expect("responds");
    assert_eq!(anonymous.status().as_u16(), 401);
    assert_eq!(body(anonymous)["error"], json!("not_signed_in"));

    // One live key per name, per person; another person has their own names.
    let taken = create_key(&base, As::Cookie(&ada), &json!({ "name": "ci" }));
    assert_eq!(taken.status().as_u16(), 409);
    assert_eq!(body(taken)["error"], json!("key_name_taken"));
    created(&base, &bob, &json!({ "name": "ci" }));
    assert_eq!(
        revoke_key(&base, As::Cookie(&ada), &id).status().as_u16(),
        204
    );
    created(&base, &ada, &json!({ "name": "ci" }));

    // Between a day and a year, and a name that is something.
    for request in [
        json!({ "name": "zero", "expires_in_days": 0 }),
        json!({ "name": "negative", "expires_in_days": -1 }),
        json!({ "name": "too long", "expires_in_days": 366 }),
        json!({ "name": "   " }),
        json!({ "name": "x".repeat(201) }),
    ] {
        let refused = create_key(&base, As::Cookie(&ada), &request);
        assert_eq!(refused.status().as_u16(), 400, "{request}");
    }
    created(
        &base,
        &ada,
        &json!({ "name": "a year", "expires_in_days": 365 }),
    );

    // Issuing is throttled per person.
    let mut statuses = Vec::new();
    for n in 0..20 {
        statuses.push(
            create_key(
                &base,
                As::Cookie(&ada),
                &json!({ "name": format!("bulk {n}") }),
            )
            .status()
            .as_u16(),
        );
    }
    assert!(statuses.contains(&429), "{statuses:?}");
    // Another person is not the one stopped.
    created(&base, &bob, &json!({ "name": "still mine" }));
}

/// A deploy script runs `donat auth key` on every deploy. `--if-missing`
/// issues the key the first time and leaves a live one alone after that;
/// `--replace` revokes the live key of that name and issues a new one.
#[test]
fn a_deploy_script_issues_a_key_once_or_replaces_it() {
    let s = suite("auth_keys_cli_repeat");
    let base = s.base_url();
    donat_auth(
        &s,
        &["user", "--email", "svc@example.test", "--role", "operator"],
        None,
    );
    let key_of = |printed: &str| {
        printed
            .lines()
            .find_map(|line| line.strip_prefix("key: "))
            .map(str::to_string)
    };
    let args = ["key", "--email", "svc@example.test", "--name", "deploy"];
    let first = donat_auth(&s, &[&args[..], &["--if-missing"]].concat(), None);
    let first = key_of(&first).unwrap_or_else(|| panic!("a key in {first:?}"));
    assert!(answers(&base, &first));

    // Again: nothing issued — stdout is empty, so a script capturing it
    // gets no key — and the key in use goes on working.
    let again = donat_auth(&s, &[&args[..], &["--if-missing"]].concat(), None);
    assert_eq!(key_of(&again), None, "{again}");
    assert!(again.trim().is_empty(), "{again}");
    assert!(answers(&base, &first));

    // Replaced: a new key, and the old one refused from now on.
    let replaced = donat_auth(&s, &[&args[..], &["--replace"]].concat(), None);
    let second = key_of(&replaced).unwrap_or_else(|| panic!("a key in {replaced:?}"));
    assert_ne!(second, first);
    assert!(answers(&base, &second));
    assert_refused_soon(&base, &first, "the key `--replace` revoked");
    // With nothing to replace, `--replace` issues one as well.
    let fresh = donat_auth(
        &s,
        &[
            "key",
            "--email",
            "svc@example.test",
            "--name",
            "other",
            "--replace",
        ],
        None,
    );
    assert!(key_of(&fresh).is_some(), "{fresh}");

    // A key that has expired is no live key: `--if-missing` issues anew.
    sql(
        &s,
        "update donat.auth_key set created_at = now() - interval '2 days', \
                expires_at = now() - interval '1 day' \
          where name = 'deploy' and revoke_at is null",
    );
    let renewed = donat_auth(&s, &[&args[..], &["--if-missing"]].concat(), None);
    let third = key_of(&renewed).unwrap_or_else(|| panic!("a key in {renewed:?}"));
    assert!(answers(&base, &third));

    // The two say opposite things about a live key; asking for both is
    // refused before anything is done.
    let both = try_donat_auth(
        &s,
        &[&args[..], &["--if-missing", "--replace"]].concat(),
        None,
    );
    assert!(both.is_err(), "{both:?}");
    assert!(answers(&base, &third));
}

/// An operator issues a key for a service account — a row with a role and no
/// password — from the command line, and revokes it the same way. Nothing
/// over HTTP issues a key for somebody else.
#[test]
fn an_operator_issues_a_key_for_a_service_account_from_the_command_line() {
    let s = suite("auth_keys_cli");
    let base = s.base_url();
    donat_auth(
        &s,
        &["user", "--email", "svc@example.test", "--role", "operator"],
        None,
    );
    let printed = donat_auth(
        &s,
        &["key", "--email", "svc@example.test", "--name", "ci"],
        None,
    );
    let key = printed
        .lines()
        .find_map(|line| line.strip_prefix("key: "))
        .unwrap_or_else(|| panic!("a key in {printed:?}"))
        .to_string();
    assert!(answers(&base, &key));
    let claims = payload(&key);
    let id = claims["key_id"].as_str().expect("a key id").to_string();
    let exp = claims["exp"].as_i64().expect("an exp");
    assert_eq!(Some(exp), epoch_of(&s, "expires_at", &id));
    assert!((exp - (now() + 90 * 86_400)).abs() < 120);

    // One live key of a name; a lifetime inside the bounds; somebody who
    // exists, and has a role.
    for (args, why) in [
        (
            vec!["key", "--email", "svc@example.test", "--name", "ci"],
            "the name is taken",
        ),
        (
            vec![
                "key",
                "--email",
                "svc@example.test",
                "--name",
                "other",
                "--expires-in-days",
                "0",
            ],
            "no lifetime",
        ),
        (
            vec!["key", "--email", "nobody@example.test", "--name", "ci"],
            "nobody has the address",
        ),
    ] {
        assert!(try_donat_auth(&s, &args, None).is_err(), "{why}");
    }
    donat_auth(&s, &["user", "--email", "norole@example.test"], None);
    assert!(
        try_donat_auth(
            &s,
            &["key", "--email", "norole@example.test", "--name", "ci"],
            None
        )
        .is_err(),
        "a row with no role has nothing a key could carry"
    );
    let week = donat_auth(
        &s,
        &[
            "key",
            "--email",
            "svc@example.test",
            "--name",
            "weekly",
            "--expires-in-days",
            "7",
        ],
        None,
    );
    let weekly = week
        .lines()
        .find_map(|line| line.strip_prefix("key: "))
        .expect("a key")
        .to_string();
    assert!((payload(&weekly)["exp"].as_i64().expect("exp") - (now() + 7 * 86_400)).abs() < 120);

    donat_auth(
        &s,
        &["revoke-key", "--email", "svc@example.test", "--name", "ci"],
        None,
    );
    assert_refused_soon(&base, &key, "a key revoked from the command line");
    assert!(answers(&base, &weekly), "only the key named was revoked");
    assert!(
        try_donat_auth(
            &s,
            &["revoke-key", "--email", "svc@example.test", "--name", "ci"],
            None
        )
        .is_err(),
        "there is no live key of that name left"
    );
}

/// A key carries the role its row held; a role the metadata does not declare
/// is refused at use, like any session for it.
/// Changing the password is the person's, like every other change to the
/// account: a key that knows the current password is still not the person,
/// and is refused — sent as a bearer or dressed as a cookie.
#[test]
fn a_key_cannot_change_its_owners_password() {
    let s = suite("auth_keys_password");
    let base = s.base_url();
    let cookie = signed_in(&s, &base, "ada@example.test");
    let (_, key) = created(&base, &cookie, &json!({ "name": "script" }));
    let change = json!({
        "current_password": PASSWORD,
        "new_password": "a brand new long password"
    });
    for (name, value) in [
        ("authorization", format!("Bearer {key}")),
        ("cookie", format!("{COOKIE}={key}")),
    ] {
        let refused = client()
            .post(format!("{base}/auth/password"))
            .header(name, &value)
            .json(&change)
            .send()
            .expect("the engine responds");
        assert_eq!(refused.status().as_u16(), 401, "{name}");
    }
    // The password is unchanged, and the key still works.
    assert!(answers(&base, &key));
    let _ = sign_in(&base, "ada@example.test");
}

#[test]
fn a_key_for_a_role_nothing_declares_is_refused() {
    let s = suite("auth_keys_undeclared");
    let base = s.base_url();
    donat_auth(
        &s,
        &["user", "--email", "ghost@example.test", "--role", "ghost"],
        None,
    );
    let printed = donat_auth(
        &s,
        &["key", "--email", "ghost@example.test", "--name", "ci"],
        None,
    );
    let key = printed
        .lines()
        .find_map(|line| line.strip_prefix("key: "))
        .expect("a key");
    assert_refused(&base, key, "a role nothing declares");
}

/// Issuing, rotating and revoking a key each leave a row naming the key and
/// whose it is — and never the key itself.
#[test]
fn the_journal_records_each_key_issued_rotated_and_revoked() {
    let s = suite("auth_keys_journal");
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let ada: String = database(&s)
        .query_one("select user_id from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    let journaled =
        |kind: &str, count: usize| donat_conformance::journal::journaled(s.db_url(), kind, count);

    let (first_id, first_key) = created(&base, &session, &json!({ "name": "ci" }));
    let issued = journaled("key_issued", 1);
    assert_eq!(issued[0]["user_id"], json!(ada));
    assert_eq!(issued[0]["key_id"], json!(first_id));

    let (second_id, second_key) = rotated(&base, &session, &first_id, &json!({}));
    let rotated = journaled("key_rotated", 1);
    assert_eq!(rotated[0]["user_id"], json!(ada));
    assert_eq!(rotated[0]["key_id"], json!(second_id));
    assert_eq!(rotated[0]["detail"], json!({ "replaces": first_id }));

    assert_eq!(
        revoke_key(&base, As::Cookie(&session), &second_id)
            .status()
            .as_u16(),
        204
    );
    let revoked = journaled("key_revoked", 1);
    assert_eq!(revoked[0]["user_id"], json!(ada));
    assert_eq!(revoked[0]["key_id"], json!(second_id));
    // Revoking what is not live records nothing.
    assert_eq!(
        revoke_key(&base, As::Cookie(&session), &second_id)
            .status()
            .as_u16(),
        404
    );

    let journal = donat_conformance::journal::journal(s.db_url());
    let everything = serde_json::to_string(&journal).expect("text");
    assert!(!everything.contains(&first_key) && !everything.contains(&second_key));
    let keyed: Vec<&str> = journal
        .iter()
        .filter(|row| row["key_id"].is_string())
        .map(|row| row["kind"].as_str().expect("a kind"))
        .collect();
    assert_eq!(keyed, vec!["key_issued", "key_rotated", "key_revoked"]);
}

/// The live keys a person holds: not revoked, or still inside a rotation's
/// grace period.
fn live_keys(suite: &Running) -> Vec<String> {
    database(suite)
        .query(
            "select name from donat.auth_key \
             where revoke_at is null or revoke_at > now() order by name",
            &[],
        )
        .expect("the keys")
        .iter()
        .map(|row| row.get(0))
        .collect()
}

/// A session that has ended issues no key and rotates none, even on a replica
/// that still remembers the person's row from a moment before.
///
/// The scenario is a stolen cookie: the person signs out everywhere, or
/// changes their password, on another replica, and within the few seconds this
/// one remembers their row the thief asks it for a key. The key would carry a
/// fresh issue time and a row written after the change's trigger ran — a key
/// that outlives everything the person just ended.
#[test]
fn a_session_that_has_ended_issues_and_rotates_no_key() {
    let s = suite("auth_keys_ended_session");
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");
    let (id, _) = created(&base, &session, &json!({ "name": "before" }));

    // This replica now remembers the person's row as it stood.
    assert_eq!(
        list_keys(&base, As::Cookie(&session)).status().as_u16(),
        200
    );
    // Somewhere else, every session of the person ends — what a password
    // change or "sign out everywhere" on another replica writes.
    sql(
        &s,
        "update donat.auth_user set sessions_valid_after = clock_timestamp()",
    );
    assert!(live_keys(&s).is_empty(), "the change ended her keys");

    let refused = create_key(&base, As::Cookie(&session), &json!({ "name": "after" }));
    assert_eq!(
        refused.status().as_u16(),
        401,
        "issued from an ended session"
    );
    assert_eq!(body(refused)["error"], json!("not_signed_in"));
    assert!(live_keys(&s).is_empty(), "no key was recorded");

    // A key that reached the table after the trigger ran — what the race
    // above would have left — is not rotated by the ended session either.
    sql(
        &s,
        &format!("update donat.auth_key set revoke_at = null where key_id = '{id}'"),
    );
    let refused = rotate_key(&base, As::Cookie(&session), &id, &json!({}));
    assert_eq!(
        refused.status().as_u16(),
        401,
        "rotated from an ended session"
    );
    assert_eq!(body(refused)["error"], json!("not_signed_in"));
    assert_eq!(live_keys(&s), vec!["before".to_string()], "nothing new");
}

/// A key revoked or rotated by its id written in capitals ends at once on the
/// replica that ended it, like one written as it was issued: what that replica
/// remembers is forgotten under the id the key itself carries.
#[test]
fn a_key_ended_by_its_id_in_capitals_is_refused_at_once() {
    let s = suite("auth_keys_capitals");
    let base = s.base_url();
    let session = signed_in(&s, &base, "ada@example.test");

    let (id, key) = created(&base, &session, &json!({ "name": "revoked" }));
    assert!(answers(&base, &key), "remembered as standing");
    assert_eq!(
        revoke_key(&base, As::Cookie(&session), &id.to_uppercase())
            .status()
            .as_u16(),
        204
    );
    assert_refused(&base, &key, "revoked by its id in capitals");

    let (id, key) = created(&base, &session, &json!({ "name": "rotated" }));
    assert!(answers(&base, &key), "remembered as standing");
    let (_, replacement) = rotated(&base, &session, &id.to_uppercase(), &json!({}));
    assert_refused(&base, &key, "rotated by its id in capitals, with no grace");
    assert!(answers(&base, &replacement));
    let rotated = donat_conformance::journal::journaled(s.db_url(), "key_rotated", 1);
    assert_eq!(
        rotated[0]["detail"],
        json!({ "replaces": id }),
        "the journal names the key as it is"
    );
}

/// An operator stops and removes people from the command line: `block`
/// refuses the person's key and sign-in without deleting anything, `unblock`
/// gives it back, and `delete` (with the address repeated) removes the row
/// and the keys hanging off it.
#[test]
fn an_operator_blocks_unblocks_and_deletes_a_person() {
    let s = suite("auth_keys_cli_people");
    let base = s.base_url();
    let created = donat_auth(
        &s,
        &[
            "user",
            "--email",
            "leaver@example.test",
            "--role",
            "operator",
        ],
        None,
    );
    let key = donat_auth(
        &s,
        &["key", "--email", "leaver@example.test", "--name", "laptop"],
        None,
    )
    .lines()
    .find_map(|line| line.strip_prefix("key: "))
    .map(str::to_string)
    .unwrap_or_else(|| panic!("a key in {created}"));
    assert!(answers(&base, &key));

    donat_auth(&s, &["block", "--email", "leaver@example.test"], None);
    assert_refused_soon(&base, &key, "a blocked person's key");
    // Unblocked, the person may be given access again — but what the block
    // ended stays ended: a key issued before it is not brought back.
    donat_auth(&s, &["unblock", "--email", "Leaver@Example.test"], None);
    assert!(!answers(&base, &key), "a key the block ended came back");
    let key = donat_auth(
        &s,
        &[
            "key",
            "--email",
            "leaver@example.test",
            "--name",
            "laptop",
            "--replace",
        ],
        None,
    )
    .lines()
    .find_map(|line| line.strip_prefix("key: "))
    .map(str::to_string)
    .expect("a new key");
    assert_answers_soon(&base, &key, "a key issued after the unblock");

    let refused = try_donat_auth(
        &s,
        &[
            "delete",
            "--email",
            "leaver@example.test",
            "--confirm",
            "someone@example.test",
        ],
        None,
    )
    .expect_err("a delete without the address repeated");
    assert!(refused.contains("--confirm must repeat"), "{refused}");
    let deleted = donat_auth(
        &s,
        &[
            "delete",
            "--email",
            "leaver@example.test",
            "--confirm",
            "leaver@example.test",
        ],
        None,
    );
    assert!(deleted.starts_with("user: "), "{deleted}");
    let left: i64 = database(&s)
        .query_one(
            "SELECT (SELECT count(*) FROM donat.auth_user WHERE user_email = 'leaver@example.test')
                  + (SELECT count(*) FROM donat.auth_key)",
            &[],
        )
        .expect("count")
        .get(0);
    assert_eq!(left, 0, "the row and its key are gone");
    assert_refused_soon(&base, &key, "a deleted person's key");
    let again = try_donat_auth(&s, &["block", "--email", "leaver@example.test"], None)
        .expect_err("nobody to block");
    assert!(again.contains("nobody has the address"), "{again}");
}
