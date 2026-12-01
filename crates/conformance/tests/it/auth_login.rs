//! The engine's own login with a password, end to end.
//!
//! A person is a row in `donat.auth_user`. They get there by being invited
//! (`donat auth invite`, then choosing a password at the link) or, where a
//! deployment allows it, by registering. They sign in at `/auth/login` and
//! leave holding a session the engine signed for the one role their row
//! names — verified afterwards like any token, and checked against the row on
//! every request so that it ends when the row says so.
//!
//! These cases run the real binary: the routes over HTTP, and the deploy-time
//! commands as a process against the suite's database.

use std::process::Command;

use donat_conformance::browser::{client, cookie_pair, location, set_cookie};
use donat_conformance::{
    FixtureColumn, FixtureColumnType, Running, Suite, TableFixture, engine_binary,
};
use serde_json::{Value as Json, json};

const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";
const PUBLIC_URL: &str = "http://127.0.0.1:0";
const COOKIE: &str = "donat_session";
const PASSWORD: &str = "correct horse battery staple";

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

fn configured(name: &str, env: &[(&str, &str)]) -> Suite {
    let mut suite = Suite::new(name)
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY);
    for (key, value) in env {
        suite = suite.env(key, value);
    }
    suite
}

fn install(running: &Running) {
    running.install_table(&TableFixture {
        name: "note",
        columns: NOTE_COLUMNS,
        rows: vec![vec![json!(1), json!("visible to the operator")]],
        role: "operator",
        allow_aggregations: false,
        mutations: false,
    });
}

/// A suite whose only way in is the engine's own login.
fn suite(name: &str, env: &[(&str, &str)]) -> Running {
    let running = configured(name, env).no_authentication().start();
    install(&running);
    running
}

fn database(suite: &Running) -> postgres::Client {
    postgres::Client::connect(suite.db_url(), postgres::NoTls).expect("connect to suite db")
}

/// Run `donat auth …` against the suite's database, the way an operator
/// would, and return what it printed.
fn donat_auth(suite: &Running, args: &[&str], stdin: Option<&str>) -> String {
    match try_donat_auth(suite, args, stdin) {
        Ok(printed) => printed,
        Err(complaint) => panic!("donat auth {args:?} failed: {complaint}"),
    }
}

/// The same, for a command that is expected to refuse: what it printed, or
/// what it complained about.
fn try_donat_auth(suite: &Running, args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new(engine_binary())
        .arg("auth")
        .args(args)
        .env("DONAT_DATABASE_URL", suite.db_url())
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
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

/// Invite `email` under `role` and return the invitation's id.
fn invite(suite: &Running, email: &str, role: &str) -> String {
    let printed = donat_auth(suite, &["invite", "--email", email, "--role", role], None);
    let link = printed
        .lines()
        .find_map(|line| line.strip_prefix("invitation: "))
        .unwrap_or_else(|| panic!("an invitation link in {printed:?}"));
    let (prefix, id) = link.rsplit_once('/').expect("a link");
    assert_eq!(prefix, format!("{PUBLIC_URL}/invitation"));
    id.to_string()
}

fn post(base: &str, path: &str, body: &Json) -> reqwest::blocking::Response {
    client()
        .post(format!("{base}{path}"))
        .json(body)
        .send()
        .expect("the engine responds")
}

fn login(base: &str, email: &str, password: &str) -> reqwest::blocking::Response {
    post(
        base,
        "/auth/login",
        &json!({ "email": email, "password": password }),
    )
}

/// Invite somebody, accept the invitation with [`PASSWORD`], and return the
/// session cookie the acceptance set.
fn invited_and_signed_in(suite: &Running, base: &str, email: &str, role: &str) -> String {
    let id = invite(suite, email, role);
    let accepted = post(
        base,
        &format!("/auth/invitation/{id}"),
        &json!({ "password": PASSWORD }),
    );
    assert_eq!(
        accepted.status().as_u16(),
        200,
        "the invitation is accepted"
    );
    cookie_pair(&accepted, COOKIE).expect("accepting signs the person in")
}

fn graphql(base: &str, cookie: Option<&str>, bearer: Option<&str>, role: Option<&str>) -> Json {
    let mut request = client()
        .post(format!("{base}/v1/graphql"))
        .json(&json!({ "query": "{ note { id body } }" }));
    if let Some(cookie) = cookie {
        request = request.header(reqwest::header::COOKIE, cookie);
    }
    if let Some(bearer) = bearer {
        request = request.bearer_auth(bearer);
    }
    if let Some(role) = role {
        request = request.header("X-Donat-Role", role);
    }
    request
        .send()
        .expect("graphql responds")
        .json::<Json>()
        .expect("a JSON body")
}

fn answered(response: &Json) -> bool {
    response["data"]["note"][0]["id"] == json!(1)
}

fn error_code(response: &Json) -> &str {
    response["errors"][0]["extensions"]["code"]
        .as_str()
        .unwrap_or("")
}

fn body(response: reqwest::blocking::Response) -> Json {
    response.json::<Json>().expect("a JSON body")
}

/// The whole path of an invited person: an operator invites them from the
/// command line, they choose a password at the link, and from then on they
/// sign in with it.
#[test]
fn an_invited_person_chooses_a_password_and_signs_in_with_it() {
    let s = suite("auth_invitation", &[]);
    let base = s.base_url();
    let id = invite(&s, "Ada@Example.Test", "operator");

    // The link shows whose it is, and nothing else about them.
    let shown = client()
        .get(format!("{base}/auth/invitation/{id}"))
        .send()
        .expect("the engine responds");
    assert_eq!(shown.status().as_u16(), 200);
    assert_eq!(
        body(shown),
        json!({
            "email": "ada@example.test",
            "name": null,
            "purpose": "invitation",
            "password_min_length": 8
        })
    );

    // A password the policy refuses does not spend the invitation.
    let weak = post(
        &base,
        &format!("/auth/invitation/{id}"),
        &json!({ "password": "short" }),
    );
    assert_eq!(weak.status().as_u16(), 400);
    assert_eq!(body(weak)["error"], json!("weak_password"));

    let accepted = post(
        &base,
        &format!("/auth/invitation/{id}"),
        &json!({ "password": PASSWORD, "name": "Ada Lovelace" }),
    );
    assert_eq!(accepted.status().as_u16(), 200);
    let cookie = set_cookie(&accepted, COOKIE).expect("a session");
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("SameSite=Lax"), "{cookie}");
    let session = cookie_pair(&accepted, COOKIE).expect("a session");
    let accepted = body(accepted);
    assert_eq!(accepted["authenticated"], json!(true));
    assert_eq!(accepted["role"], json!("operator"));
    assert_eq!(accepted["user"]["email"], json!("ada@example.test"));
    assert_eq!(accepted["user"]["name"], json!("Ada Lovelace"));
    assert!(answered(&graphql(&base, Some(&session), None, None)));

    // The link worked once.
    let again = post(
        &base,
        &format!("/auth/invitation/{id}"),
        &json!({ "password": "another long password" }),
    );
    assert_eq!(again.status().as_u16(), 404);
    assert_eq!(
        client()
            .get(format!("{base}/auth/invitation/{id}"))
            .send()
            .expect("the engine responds")
            .status()
            .as_u16(),
        404
    );

    // And the password is the one that was chosen, whatever case the address
    // is typed in.
    let signed_in = login(&base, "ADA@example.test", PASSWORD);
    assert_eq!(signed_in.status().as_u16(), 200);
    let session = cookie_pair(&signed_in, COOKIE).expect("a session");
    assert!(answered(&graphql(&base, Some(&session), None, None)));
    // A session carries one role; another cannot be selected.
    assert_eq!(
        error_code(&graphql(&base, Some(&session), None, Some("auditor"))),
        "access-denied"
    );

    // The stored value is a hash, never the password.
    let stored: String = database(&s)
        .query_one("select password_hash from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    assert!(stored.starts_with("pbkdf2-sha256$"), "{stored}");
    assert!(!stored.contains(PASSWORD));
}

/// An invitation that expired, or never existed, opens nothing.
#[test]
fn an_expired_or_unknown_invitation_opens_nothing() {
    let s = suite("auth_invitation_expired", &[]);
    let base = s.base_url();
    let id = invite(&s, "ada@example.test", "operator");
    database(&s)
        .batch_execute("update donat.auth_invitation set expires_at = now() - interval '1 second'")
        .expect("expiring the invitation");

    for candidate in [
        id.as_str(),
        "0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11",
        "not-a-uuid",
    ] {
        let accepted = post(
            &base,
            &format!("/auth/invitation/{candidate}"),
            &json!({ "password": PASSWORD }),
        );
        assert_eq!(accepted.status().as_u16(), 404, "{candidate}");
        assert!(cookie_pair(&accepted, COOKIE).is_none());
    }
    let has_password: bool = database(&s)
        .query_one("select password_hash is not null from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    assert!(!has_password, "nothing was set");
}

/// A wrong password, an address with no account and an account with no
/// password are refused with the same answer: which of them it was is not the
/// caller's to learn.
#[test]
fn every_failed_login_says_the_same_thing() {
    let s = suite("auth_wrong_password", &[]);
    let base = s.base_url();
    invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    // Invited, and never accepted: a row with no password.
    invite(&s, "grace@example.test", "operator");

    let mut answers = Vec::new();
    for (email, password) in [
        ("ada@example.test", "not the password"),
        ("nobody@example.test", PASSWORD),
        ("grace@example.test", PASSWORD),
    ] {
        let refused = login(&base, email, password);
        assert_eq!(refused.status().as_u16(), 401, "{email}");
        assert!(cookie_pair(&refused, COOKIE).is_none());
        answers.push(body(refused));
    }
    assert_eq!(answers[0]["error"], json!("invalid_credentials"));
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[0], answers[2]);
}

/// Guessing is slowed down — for whoever is guessing. After enough attempts
/// on one address from one client, that client is refused without being
/// looked at, even with the right password; the account's owner, signing in
/// from somewhere else, is not held back by somebody else's guesses.
#[test]
fn repeated_attempts_on_one_address_are_throttled_for_the_client_making_them() {
    // The stand has no proxy; naming a header lets one test client stand in
    // for two.
    let s = suite(
        "auth_throttle",
        &[("DONAT_AUTH_CLIENT_IP_HEADER", "x-test-client")],
    );
    let base = s.base_url();
    invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    let attempt = |client_address: &str, email: &str, password: &str| {
        client()
            .post(format!("{base}/auth/login"))
            .header("x-test-client", client_address)
            .json(&json!({ "email": email, "password": password }))
            .send()
            .expect("the engine responds")
    };

    // Typed with other spellings, it is still one address being guessed.
    for (index, spelling) in [
        "ada@example.test",
        " ada@example.test ",
        "ADA@example.test",
        "Ada@Example.Test",
        "ada@example.test",
        "ada@example.test",
        "ada@example.test",
        "ada@example.test",
        "ada@example.test",
        "ada@example.test",
    ]
    .into_iter()
    .enumerate()
    {
        let refused = attempt("203.0.113.9", spelling, "wrong");
        assert_eq!(refused.status().as_u16(), 401, "attempt {index}");
    }
    let throttled = attempt("203.0.113.9", "ada@example.test", PASSWORD);
    assert_eq!(throttled.status().as_u16(), 429);
    assert!(
        throttled
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .is_some()
    );
    assert!(cookie_pair(&throttled, COOKIE).is_none());
    assert_eq!(body(throttled)["error"], json!("too_many_attempts"));

    // The owner, from their own address, signs in.
    let owner = attempt("198.51.100.4", "ada@example.test", PASSWORD);
    assert_eq!(owner.status().as_u16(), 200);
    // And the guessing client can still reach somebody else's account.
    invited_and_signed_in(&s, &base, "grace@example.test", "operator");
    assert_eq!(
        attempt("203.0.113.9", "grace@example.test", PASSWORD)
            .status()
            .as_u16(),
        200
    );
}

/// Where a deployment opens registration, anybody may register into the one
/// role it names — once per address, with a password the policy accepts.
#[test]
fn registration_creates_one_account_per_address_in_the_declared_role() {
    let s = suite(
        "auth_signup",
        &[
            ("DONAT_AUTH_SIGNUP_ROLE", "operator"),
            ("DONAT_AUTH_PASSWORD_MIN_LENGTH", "12"),
        ],
    );
    let base = s.base_url();

    let offered = body(
        client()
            .get(format!("{base}/auth/providers"))
            .send()
            .expect("providers respond"),
    );
    assert_eq!(
        offered,
        json!({
            "password": true,
            "signup": true,
            "recovery": false,
            "password_min_length": 12,
            "sso": []
        })
    );

    for (email, password, status, error) in [
        ("not-an-address", PASSWORD, 400, "invalid_email"),
        ("ada@example.test", "elevenchars", 400, "weak_password"),
    ] {
        let refused = post(
            &base,
            "/auth/signup",
            &json!({ "email": email, "password": password }),
        );
        assert_eq!(refused.status().as_u16(), status, "{email}");
        assert_eq!(body(refused)["error"], json!(error));
    }

    let registered = post(
        &base,
        "/auth/signup",
        &json!({ "email": " Ada@Example.Test ", "password": PASSWORD, "name": "Ada" }),
    );
    assert_eq!(registered.status().as_u16(), 200);
    let session = cookie_pair(&registered, COOKIE).expect("registering signs the person in");
    assert!(answered(&graphql(&base, Some(&session), None, None)));

    let row = database(&s)
        .query_one(
            "select user_email, email_verified, user_alias, user_role, sso_user_id \
             from donat.auth_user",
            &[],
        )
        .expect("one row");
    assert_eq!(row.get::<_, String>(0), "ada@example.test");
    assert!(
        !row.get::<_, bool>(1),
        "nobody verified an address somebody typed"
    );
    assert_eq!(row.get::<_, Option<String>>(2).as_deref(), Some("Ada"));
    assert_eq!(row.get::<_, String>(3), "operator");
    assert_eq!(row.get::<_, Option<String>>(4), None);

    let again = post(
        &base,
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": "a different long password" }),
    );
    assert_eq!(again.status().as_u16(), 409);
    assert_eq!(body(again)["error"], json!("email_taken"));
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        200,
        "the first registration's password still stands"
    );
}

/// Without a declared role to register into, nobody registers.
#[test]
fn registration_is_closed_unless_a_deployment_opens_it() {
    let s = suite("auth_signup_closed", &[]);
    let refused = post(
        &s.base_url(),
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": PASSWORD }),
    );
    assert_eq!(refused.status().as_u16(), 404);
    assert_eq!(body(refused)["error"], json!("signup_disabled"));
    let count: i64 = database(&s)
        .query_one("select count(*) from donat.auth_user", &[])
        .expect("count")
        .get(0);
    assert_eq!(count, 0);
}

/// Changing a password needs the current one, and ends every session issued
/// before the change — including on other devices — while the one that made
/// the change carries on with a new cookie.
#[test]
fn changing_a_password_ends_the_sessions_before_it() {
    let s = suite("auth_change_password", &[]);
    let base = s.base_url();
    let elsewhere = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    let here = cookie_pair(&login(&base, "ada@example.test", PASSWORD), COOKIE).expect("a session");

    let change = |cookie: Option<&str>, current: &str, new: &str| {
        let mut request = client()
            .post(format!("{base}/auth/password"))
            .json(&json!({ "current_password": current, "new_password": new }));
        if let Some(cookie) = cookie {
            request = request.header(reqwest::header::COOKIE, cookie);
        }
        request.send().expect("the engine responds")
    };

    let anonymous = change(None, PASSWORD, "a brand new long password");
    assert_eq!(anonymous.status().as_u16(), 401);
    let wrong = change(Some(&here), "not the password", "a brand new long password");
    assert_eq!(wrong.status().as_u16(), 403);
    assert_eq!(body(wrong)["error"], json!("invalid_credentials"));
    let weak = change(Some(&here), PASSWORD, "short");
    assert_eq!(weak.status().as_u16(), 400);

    let changed = change(Some(&here), PASSWORD, "a brand new long password");
    assert_eq!(changed.status().as_u16(), 200);
    let renewed = cookie_pair(&changed, COOKIE).expect("a new session for the one who changed it");

    assert!(answered(&graphql(&base, Some(&renewed), None, None)));
    for ended in [&here, &elsewhere] {
        let refused = graphql(&base, Some(ended), None, None);
        assert_eq!(error_code(&refused), "invalid-jwt", "{refused}");
    }
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        401
    );
    assert_eq!(
        login(&base, "ada@example.test", "a brand new long password")
            .status()
            .as_u16(),
        200
    );
}

/// A session describes a row, and ends when the row stops saying what the
/// session says: blocked, given another role, or gone. It is refused — never
/// quietly answered as an anonymous request.
#[test]
fn a_session_ends_when_its_row_no_longer_agrees_with_it() {
    for (change, name) in [
        (
            "update donat.auth_user set blocked = true",
            "auth_revoke_blocked",
        ),
        (
            "update donat.auth_user set user_role = 'auditor'",
            "auth_revoke_role",
        ),
        ("delete from donat.auth_user", "auth_revoke_deleted"),
    ] {
        // An unauthorized role is configured on purpose: an ended session
        // must not fall through to it.
        let s = suite(name, &[("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "operator")]);
        let base = s.base_url();
        let session = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
        database(&s)
            .batch_execute(change)
            .expect("changing the row");

        let refused = graphql(&base, Some(&session), None, None);
        assert_eq!(error_code(&refused), "invalid-jwt", "{change}: {refused}");
        assert!(
            answered(&graphql(&base, None, None, None)),
            "while a request with no session at all is the unauthorized role's"
        );
    }
}

/// A blocked person cannot sign in, and is told so only after proving the
/// password.
#[test]
fn a_blocked_person_cannot_sign_in() {
    let s = suite("auth_blocked", &[]);
    let base = s.base_url();
    invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    database(&s)
        .batch_execute("update donat.auth_user set blocked = true")
        .expect("blocking");

    let wrong = login(&base, "ada@example.test", "not the password");
    assert_eq!(wrong.status().as_u16(), 401);
    let right = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(right.status().as_u16(), 403);
    assert!(cookie_pair(&right, COOKIE).is_none());
    assert_eq!(body(right)["error"], json!("blocked"));
}

/// A row whose role the metadata does not declare signs nobody in.
#[test]
fn a_role_nothing_declares_signs_nobody_in() {
    let s = suite("auth_undeclared_role", &[]);
    let base = s.base_url();
    let id = invite(&s, "ada@example.test", "made-up-role");
    let accepted = post(
        &base,
        &format!("/auth/invitation/{id}"),
        &json!({ "password": PASSWORD }),
    );
    assert_eq!(accepted.status().as_u16(), 403);
    assert_eq!(body(accepted)["error"], json!("no_role"));
    let refused = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(refused.status().as_u16(), 403);
    assert!(cookie_pair(&refused, COOKIE).is_none());
}

/// `/auth/session` reports a caller back to itself: who it is when the engine
/// signed it in, and that it is nobody when it did not.
#[test]
fn the_engine_reports_a_signed_in_user_back_to_itself() {
    let s = suite(
        "auth_whoami",
        &[("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")],
    );
    let base = s.base_url();
    let session = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    let user_id: String = database(&s)
        .query_one("select user_id from donat.auth_user", &[])
        .expect("the row")
        .get(0);

    let whoami = |cookie: Option<&str>| {
        let mut request = client().get(format!("{base}/auth/session"));
        if let Some(cookie) = cookie {
            request = request.header(reqwest::header::COOKIE, cookie);
        }
        body(request.send().expect("the engine responds"))
    };
    assert_eq!(
        whoami(Some(&session)),
        json!({
            "authenticated": true,
            "role": "operator",
            "roles": ["operator"],
            "user": {
                "id": user_id,
                "email": "ada@example.test",
                "name": null,
                "password": true
            }
        })
    );
    assert_eq!(
        whoami(None),
        json!({ "authenticated": false, "role": "anonymous", "roles": ["anonymous"] })
    );
    assert_eq!(
        whoami(Some("donat_session=not-a-token")),
        json!({ "authenticated": false, "role": "anonymous", "roles": ["anonymous"] }),
        "a cookie that is not a session of anybody's is no session"
    );
}

/// Signing out is the cookie going away, by navigation or by request.
#[test]
fn signing_out_clears_the_session_cookie() {
    let s = suite("auth_logout", &[]);
    let base = s.base_url();
    let navigated = client()
        .get(format!("{base}/auth/logout"))
        .send()
        .expect("logout responds");
    assert_eq!(navigated.status().as_u16(), 302);
    assert_eq!(location(&navigated), "/");
    assert!(set_cookie(&navigated, COOKIE).is_some_and(|c| c.contains("Max-Age=0")));

    let requested = client()
        .post(format!("{base}/auth/logout"))
        .send()
        .expect("logout responds");
    assert_eq!(requested.status().as_u16(), 204);
    assert!(set_cookie(&requested, COOKIE).is_some_and(|c| c.contains("Max-Age=0")));
}

/// The engine's own sessions live beside an outside issuer's tokens: which
/// verifier a token goes to is decided by the issuer it names, and a token
/// that names this deployment without this deployment's signature is refused
/// rather than handed on.
#[test]
fn the_engines_sessions_coexist_with_an_outside_issuers_tokens() {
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
    let s = configured("auth_coexist", &[("DONAT_GRAPHQL_JWT_SECRET", &jwt)]).start();
    install(&s);
    let base = s.base_url();

    let sign = |key: &str, claims: Json| {
        jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(key.as_bytes()),
        )
        .expect("signing")
    };
    let exp = 4_102_444_800u64; // 2100-01-01

    // An outside token, as before.
    let outside = sign(OUTSIDE_KEY, json!({ "roles": ["operator"], "exp": exp }));
    assert!(answered(&graphql(&base, None, Some(&outside), None)));

    // The engine's own session, as a cookie and as a bearer.
    let session = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    assert!(answered(&graphql(&base, Some(&session), None, None)));
    let token = session.split_once('=').expect("name=value").1;
    assert!(answered(&graphql(&base, None, Some(token), None)));

    // A token that names this deployment as its issuer is this deployment's
    // to verify — and one the outside key signed does not pass for it.
    let forged = sign(
        OUTSIDE_KEY,
        json!({
            "iss": PUBLIC_URL,
            "sub": "anybody",
            "iat": 0,
            "exp": exp,
            "roles": ["operator"],
            "https://donat.io/jwt/claims": {
                "x-donat-allowed-roles": ["operator"],
                "x-donat-default-role": "operator",
                "x-donat-user-id": "anybody"
            }
        }),
    );
    let refused = graphql(&base, None, Some(&forged), None);
    assert_eq!(error_code(&refused), "invalid-jwt", "{refused}");
}

/// And beside an authentication hook: a request holding the engine's session
/// is answered by the engine, everything else still goes to the hook.
#[test]
fn the_engines_sessions_coexist_with_an_authentication_hook() {
    // The harness's own hook turns role headers into a session.
    let s = configured("auth_coexist_hook", &[]).start();
    install(&s);
    let base = s.base_url();

    assert!(
        answered(&graphql(&base, None, None, Some("operator"))),
        "the hook still answers a request with no session of ours"
    );
    let session = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    // The hook would grant `auditor` to a request naming it; the session does
    // not hold it, and it is the session that answers.
    assert_eq!(
        error_code(&graphql(&base, Some(&session), None, Some("auditor"))),
        "access-denied"
    );
    assert!(answered(&graphql(&base, Some(&session), None, None)));
}

/// `donat auth set-password` gives an existing person a password without a
/// link — the first operator of a stand, or somebody locked out — and ends
/// the sessions they held.
#[test]
fn an_operator_can_set_a_password_from_the_command_line() {
    let s = suite("auth_cli_set_password", &[]);
    let base = s.base_url();
    let old = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    let printed = donat_auth(
        &s,
        &["set-password", "--email", "ada@example.test"],
        Some("set from the command line\n"),
    );
    assert!(printed.starts_with("user: "), "{printed}");

    assert_eq!(
        login(&base, "ada@example.test", "set from the command line")
            .status()
            .as_u16(),
        200
    );
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        401
    );
    assert_eq!(
        error_code(&graphql(&base, Some(&old), None, None)),
        "invalid-jwt",
        "the sessions before the reset ended"
    );
}

/// One GraphQL operation under a session.
fn operation(base: &str, session: &str, query: &str) -> Json {
    client()
        .post(format!("{base}/v1/graphql"))
        .header(reqwest::header::COOKIE, session)
        .json(&json!({ "query": query }))
        .send()
        .expect("graphql responds")
        .json::<Json>()
        .expect("a JSON body")
}

/// People are a table. The default deployment tracks the engine's two tables
/// of people for an `operator` role, and that is all of user management: the
/// operator lists, invites and blocks through GraphQL, under permissions
/// anybody can read — and what those permissions leave out stays out.
///
/// The metadata under test is the default deployment's own files, so what
/// ships is what is proven.
#[test]
fn an_operator_manages_people_through_the_tables_the_default_deployment_tracks() {
    let s = configured("auth_people_tables", &[])
        .no_authentication()
        .start();
    for declaration in [
        include_str!("../../../../deploy/metadata/databases/default/tables/donat_auth_user.yaml"),
        include_str!(
            "../../../../deploy/metadata/databases/default/tables/donat_auth_invitation.yaml"
        ),
        // A person's `events` relationship reaches the journal, so the
        // journal is tracked beside them, as the deployment ships it.
        include_str!("../../../../deploy/metadata/databases/default/tables/donat_auth_event.yaml"),
    ] {
        let entry = serde_yaml::from_str(declaration).expect("the deployment's table metadata");
        s.edit_metadata(|metadata| {
            metadata
                .sources
                .iter_mut()
                .find(|source| source.name == "default")
                .expect("default source")
                .tables
                .push(entry);
        });
    }
    let base = s.base_url();

    // The first person comes from the command line; nobody could invite them.
    donat_auth(
        &s,
        &[
            "user",
            "--email",
            "operator@example.com",
            "--role",
            "operator",
        ],
        None,
    );
    // Running it again is the same as running it once.
    donat_auth(
        &s,
        &[
            "user",
            "--email",
            "operator@example.com",
            "--role",
            "operator",
        ],
        None,
    );
    donat_auth(
        &s,
        &[
            "set-password",
            "--email",
            "operator@example.com",
            "--no-change-required",
        ],
        Some(&format!("{PASSWORD}\n")),
    );
    let operator = cookie_pair(&login(&base, "operator@example.com", PASSWORD), COOKIE)
        .expect("the operator signs in");

    let listed = operation(
        &base,
        &operator,
        "{ donat_auth_user { user_email user_role blocked } }",
    );
    assert_eq!(
        listed,
        json!({ "data": { "donat_auth_user": [
            { "user_email": "operator@example.com", "user_role": "operator", "blocked": false }
        ] } }),
        "one row, however many times the command ran"
    );
    // The hash is in no permission, so it is not a field at all.
    let hash = operation(&base, &operator, "{ donat_auth_user { password_hash } }");
    assert_eq!(error_code(&hash), "validation-failed", "{hash}");

    // Inviting is two inserts: the person, then the invitation whose id is
    // the link.
    let created = operation(
        &base,
        &operator,
        r#"mutation { insert_donat_auth_user_one(
             object: { user_email: "ada@example.test", user_alias: "Ada", user_role: "operator" }
           ) { user_id } }"#,
    );
    let ada = created["data"]["insert_donat_auth_user_one"]["user_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a user id in {created}"))
        .to_string();
    let invited = operation(
        &base,
        &operator,
        &format!(
            r#"mutation {{ insert_donat_auth_invitation_one(object: {{ user_id: "{ada}" }}) {{ id }} }}"#
        ),
    );
    let invitation = invited["data"]["insert_donat_auth_invitation_one"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("an invitation id in {invited}"))
        .to_string();
    // A password is not something an operator may write for somebody.
    let forced = operation(
        &base,
        &operator,
        r#"mutation { insert_donat_auth_user_one(
             object: { user_email: "eve@example.test", password_hash: "x" }
           ) { user_id } }"#,
    );
    assert_eq!(error_code(&forced), "validation-failed", "{forced}");

    let accepted = post(
        &base,
        &format!("/auth/invitation/{invitation}"),
        &json!({ "password": "ada's own long password" }),
    );
    assert_eq!(
        accepted.status().as_u16(),
        200,
        "the invited person gets in"
    );
    let ada_session = cookie_pair(&accepted, COOKIE).expect("a session");
    assert_eq!(
        operation(&base, &ada_session, "{ donat_auth_user { user_email } }")["data"]
            ["donat_auth_user"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    // Blocking somebody is an update, and it ends the session they hold.
    let blocked = operation(
        &base,
        &operator,
        &format!(
            r#"mutation {{ update_donat_auth_user_by_pk(
                 pk_columns: {{ user_id: "{ada}" }}, _set: {{ blocked: true }}
               ) {{ blocked }} }}"#
        ),
    );
    assert_eq!(
        blocked["data"]["update_donat_auth_user_by_pk"]["blocked"],
        json!(true),
        "{blocked}"
    );
    // The row is re-read once what this replica remembered about it lapses —
    // a few seconds. Signing in again is refused at once.
    let refused = login(&base, "ada@example.test", "ada's own long password");
    assert_eq!(refused.status().as_u16(), 403);
    assert_eq!(body(refused)["error"], json!("blocked"));
}

const STORE: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "status",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

const PRODUCT: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::BigInt,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "tenant_id",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
    FixtureColumn {
        name: "name",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

/// On a deployment that declares tenancy, a person's tenant is their row's,
/// and a session carries it under the variable the declaration names — so the
/// engine's own sessions are scoped exactly as an outside token's would be,
/// with nothing for a request to supply.
#[test]
fn a_session_carries_the_tenant_of_the_persons_row() {
    let s = configured("auth_tenancy", &[]).no_authentication().start();
    s.install_table(&TableFixture {
        name: "store",
        columns: STORE,
        rows: vec![
            vec![json!("alpha"), json!("active")],
            vec![json!("beta"), json!("active")],
        ],
        role: "staff",
        allow_aggregations: false,
        mutations: false,
    });
    s.install_table(&TableFixture {
        name: "product",
        columns: PRODUCT,
        rows: vec![
            vec![json!(1), json!("alpha"), json!("alpha-one")],
            vec![json!(2), json!("beta"), json!("beta-one")],
        ],
        role: "staff",
        allow_aggregations: false,
        mutations: false,
    });
    s.set_tenancy(json!({
        "source": "default",
        "variable": "X-Donat-Tenant-Id",
        "key": "tenant_id",
        "registry": {
            "table": { "schema": "{schema}", "name": "store" },
            "key": "id",
            "status": { "column": "status", "serving": ["active"] }
        },
        "keys": [{ "table": { "schema": "{schema}", "name": "store" }, "key": "id" }]
    }));
    let base = s.base_url();

    let sign_in = |email: &str, tenant: Option<&str>| {
        let mut args = vec!["user", "--email", email, "--role", "staff"];
        if let Some(tenant) = tenant {
            args.extend(["--tenant", tenant]);
        }
        donat_auth(&s, &args, None);
        donat_auth(
            &s,
            &["set-password", "--email", email, "--no-change-required"],
            Some(&format!("{PASSWORD}\n")),
        );
        cookie_pair(&login(&base, email, PASSWORD), COOKIE).expect("a session")
    };
    let names = |session: &str| {
        let response = operation(&base, session, "{ product { name } }");
        response["data"]["product"]
            .as_array()
            .unwrap_or_else(|| panic!("products in {response}"))
            .iter()
            .map(|row| row["name"].as_str().expect("a name").to_string())
            .collect::<Vec<_>>()
    };

    let alpha = sign_in("alpha@example.test", Some("alpha"));
    let beta = sign_in("beta@example.test", Some("beta"));
    assert_eq!(names(&alpha), ["alpha-one"]);
    assert_eq!(names(&beta), ["beta-one"]);

    let whoami = body(
        client()
            .get(format!("{base}/auth/session"))
            .header(reqwest::header::COOKIE, &alpha)
            .send()
            .expect("the engine responds"),
    );
    assert_eq!(whoami["tenant"], json!("alpha"));

    // Somebody in no tenant is signed in and belongs nowhere: a tenanted
    // table refuses them rather than showing everybody's rows.
    let nowhere = sign_in("nowhere@example.test", None);
    let refused = operation(&base, &nowhere, "{ product { name } }");
    assert!(
        refused["errors"].is_array() && refused["data"]["product"].is_null(),
        "no tenant, no rows: {refused}"
    );

    // Moving somebody to another tenant ends the session issued for the old
    // one; it does not quietly keep answering for it.
    database(&s)
        .batch_execute(
            "update donat.auth_user set tenant_id = 'beta' where user_email = 'nowhere@example.test'",
        )
        .expect("assigning a tenant");
    let moved = sign_in("nowhere@example.test", None);
    assert_eq!(names(&moved), ["beta-one"]);
}

/// Accepting an invitation is a reset of who may sign in as the row: the
/// sessions it held end, and every other link still open for it is withdrawn
/// — an older one that leaked cannot be used to choose the password again.
#[test]
fn accepting_an_invitation_ends_the_rows_sessions_and_its_other_invitations() {
    let s = suite("auth_invitation_resets", &[]);
    let base = s.base_url();
    let before = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    assert!(answered(&graphql(&base, Some(&before), None, None)));

    let older = invite(&s, "ada@example.test", "operator");
    let newer = invite(&s, "ada@example.test", "operator");
    let accepted = post(
        &base,
        &format!("/auth/invitation/{newer}"),
        &json!({ "password": "the password chosen again" }),
    );
    assert_eq!(accepted.status().as_u16(), 200);
    let after = cookie_pair(&accepted, COOKIE).expect("a session");

    assert!(answered(&graphql(&base, Some(&after), None, None)));
    assert_eq!(
        error_code(&graphql(&base, Some(&before), None, None)),
        "invalid-jwt",
        "the session under the old password ended"
    );
    let stale = post(
        &base,
        &format!("/auth/invitation/{older}"),
        &json!({ "password": "an attacker's choice of password" }),
    );
    assert_eq!(stale.status().as_u16(), 404, "the older link was withdrawn");
    assert_eq!(
        login(&base, "ada@example.test", "the password chosen again")
            .status()
            .as_u16(),
        200
    );
}

/// Somebody who forgot their password asks for a link, the deployment's own
/// event trigger carries it to them, and choosing a new password at it ends
/// whatever was signed in under the old one. The engine sends nothing: the
/// row it records is the whole message, address included.
#[test]
fn a_forgotten_password_is_replaced_through_a_link_the_deployment_delivers() {
    use std::time::{Duration, Instant};

    let s = configured("auth_recovery", &[("DONAT_AUTH_RECOVERY", "true")])
        .no_authentication()
        .with_event_webhook()
        .start();
    // What a deployment declares to have links delivered: an event trigger on
    // the invitations table, to whatever sends its mail.
    s.add_event_trigger(
        &serde_json::from_value(json!({ "schema": "donat", "name": "auth_invitation" }))
            .expect("a table name"),
        serde_json::from_value(json!({
            "name": "deliver_link",
            "definition": { "enable_manual": false, "insert": { "columns": "*" } },
            "webhook": "{{EVENT_WEBHOOK_HANDLER}}",
            "retry_conf": { "num_retries": 0 },
        }))
        .expect("an event trigger"),
    );
    install(&s);
    let base = s.base_url();
    let stub = s.event_webhook().clone();
    // Every recovery link delivered for `email` so far, oldest first. Waited
    // for: the engine answers before it records, and the trigger delivers
    // after that.
    let delivered = |email: &str, expected: usize| -> Vec<Json> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let links: Vec<Json> = stub
                .received()
                .iter()
                .map(|received| received.body["event"]["data"]["new"].clone())
                .filter(|row| row["purpose"] == json!("recovery") && row["email"] == json!(email))
                .collect();
            if links.len() >= expected {
                return links;
            }
            assert!(
                Instant::now() < deadline,
                "waiting for {expected} recovery links for {email}; got {}",
                links.len()
            );
            std::thread::sleep(Duration::from_millis(150));
        }
    };
    // Everything a caller can see of an answer.
    let ask = |email: &str| -> (u16, Option<String>, String) {
        let response = post(&base, "/auth/recovery", &json!({ "email": email }));
        (
            response.status().as_u16(),
            response
                .headers()
                .get(reqwest::header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string),
            response.text().expect("a body"),
        )
    };
    let accepted_quietly = (204, Some("no-store".to_string()), String::new());
    let links_for = |email: &str| -> i64 {
        database(&s)
            .query_one(
                "select count(*) from donat.auth_invitation \
                 where purpose = 'recovery' and email = $1",
                &[&email],
            )
            .expect("count")
            .get(0)
    };
    let sql = |statement: &str| {
        database(&s)
            .batch_execute(statement)
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    };

    assert_eq!(
        body(
            client()
                .get(format!("{base}/auth/providers"))
                .send()
                .expect("providers")
        )["recovery"],
        json!(true)
    );
    let before = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    invited_and_signed_in(&s, &base, "carol@example.test", "operator");
    // Somebody invited who has not chosen a password yet has an invitation,
    // not a password to recover; and somebody blocked is not sent a way back.
    invite(&s, "new@example.test", "operator");
    invited_and_signed_in(&s, &base, "bob@example.test", "operator");
    sql("update donat.auth_user set blocked = true where user_email = 'bob@example.test'");

    // The answer is the same — status, headers, body — whoever the address
    // is, because which it was is not the caller's to learn.
    for nobody in [
        "nobody@example.test",
        "new@example.test",
        "bob@example.test",
        "not an address",
    ] {
        assert_eq!(ask(nobody), accepted_quietly, "{nobody}");
    }
    // The person, however they spell their address.
    assert_eq!(ask("  Ada@Example.Test "), accepted_quietly);
    let first = delivered("ada@example.test", 1).remove(0);
    let first_id = first["id"].as_str().expect("the link's id").to_string();
    // Hers is the only link there is: the others were answered and nothing
    // was recorded for them.
    let all: i64 = database(&s)
        .query_one(
            "select count(*) from donat.auth_invitation where purpose = 'recovery'",
            &[],
        )
        .expect("count")
        .get(0);
    assert_eq!(all, 1);

    // Asking again at once records nothing: the link already sent is the
    // answer, and a stranger asking does not get to fill her mailbox. Five
    // minutes on, it records another — and does not cancel the first.
    assert_eq!(ask("ada@example.test"), accepted_quietly);
    sql(
        "update donat.auth_invitation set created_at = created_at - interval '6 minutes' \
         where purpose = 'recovery'",
    );
    assert_eq!(ask("ada@example.test"), accepted_quietly);
    let second_id = delivered("ada@example.test", 2)[1]["id"]
        .as_str()
        .expect("the link's id")
        .to_string();
    // Two, not three: the one asked for at once was not recorded. (Its
    // request came before the one that was, and has long been answered.)
    assert_eq!(links_for("ada@example.test"), 2);

    // The link says what it is, and lasts an hour rather than a week.
    for id in [&first_id, &second_id] {
        let shown = body(
            client()
                .get(format!("{base}/auth/invitation/{id}"))
                .send()
                .expect("the engine responds"),
        );
        assert_eq!(shown["email"], json!("ada@example.test"));
        assert_eq!(shown["purpose"], json!("recovery"));
    }
    let minutes: f64 = database(&s)
        .query_one(
            "select (extract(epoch from expires_at - created_at) / 60)::float8 \
             from donat.auth_invitation where id = $1::text::uuid",
            &[&second_id],
        )
        .expect("the link")
        .get(0);
    assert!((59.0..=61.0).contains(&minutes), "{minutes} minutes");

    // Asking did not sign anybody out: a stranger typing an address into a
    // form must not be able to.
    assert!(answered(&graphql(&base, Some(&before), None, None)));

    // Choosing the new password does — at the older link, which still works.
    let accepted = post(
        &base,
        &format!("/auth/invitation/{first_id}"),
        &json!({ "password": "the password chosen again" }),
    );
    assert_eq!(accepted.status().as_u16(), 200);
    let after = cookie_pair(&accepted, COOKIE).expect("a session");
    assert!(answered(&graphql(&base, Some(&after), None, None)));
    assert_eq!(
        error_code(&graphql(&base, Some(&before), None, None)),
        "invalid-jwt"
    );
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        401
    );
    assert_eq!(
        login(&base, "ada@example.test", "the password chosen again")
            .status()
            .as_u16(),
        200
    );
    // The link is spent, and using it withdrew the other.
    for id in [&first_id, &second_id] {
        let again = post(
            &base,
            &format!("/auth/invitation/{id}"),
            &json!({ "password": "a third choice of password" }),
        );
        assert_eq!(again.status().as_u16(), 404);
    }

    // One address is asked about three times a window on one replica, and
    // then the caller is told to wait — an address nobody has exactly like
    // one somebody has.
    let (status, _, _) = ask("ada@example.test");
    assert_eq!(status, 429, "the fourth for an account");
    assert_eq!(ask("nobody@example.test"), accepted_quietly);
    assert_eq!(ask("nobody@example.test"), accepted_quietly);
    let refused = post(
        &base,
        "/auth/recovery",
        &json!({ "email": "nobody@example.test" }),
    );
    assert_eq!(refused.status().as_u16(), 429, "the fourth for nobody");
    assert!(
        refused
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .is_some()
    );

    // And one account is recorded five links a day, whoever asks and
    // whichever replica they ask: the count is the table's. Bob has had five
    // today; the request is answered like any other and records nothing.
    sql(
        "update donat.auth_user set blocked = false where user_email = 'bob@example.test'; \
         insert into donat.auth_invitation (user_id, purpose, created_at, expires_at) \
         select user_id, 'recovery', now() - interval '2 hours', now() - interval '1 hour' \
         from donat.auth_user, generate_series(1, 5) \
         where user_email = 'bob@example.test'",
    );
    assert_eq!(ask("bob@example.test"), accepted_quietly);
    // Carol asks after him, and hers arrives — by which time his request has
    // long been dealt with.
    assert_eq!(ask("carol@example.test"), accepted_quietly);
    let carols = delivered("carol@example.test", 1).remove(0);
    let carols_id = carols["id"].as_str().expect("the link's id").to_string();
    assert_eq!(links_for("bob@example.test"), 5);

    // A link is for the address it was sent to. The table holds that address
    // whatever a statement says, and a row whose own address has changed
    // since is not the link's to set a password on.
    sql("update donat.auth_invitation set email = 'attacker@example.test'");
    assert_eq!(links_for("carol@example.test"), 1);
    sql(
        "update donat.auth_user set user_email = 'someone-else@example.test' \
         where user_email = 'carol@example.test'",
    );
    let moved = post(
        &base,
        &format!("/auth/invitation/{carols_id}"),
        &json!({ "password": "an attacker's choice of password" }),
    );
    assert_eq!(moved.status().as_u16(), 404);
    assert_eq!(
        login(&base, "someone-else@example.test", PASSWORD)
            .status()
            .as_u16(),
        200,
        "the password the row had is still its password"
    );
}

/// Recovery is off until a deployment says it delivers the links: an engine
/// that recorded links nobody sends would be promising people mail that
/// never comes.
#[test]
fn recovery_is_closed_unless_a_deployment_turns_it_on() {
    let s = suite("auth_recovery_closed", &[]);
    let base = s.base_url();
    invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    assert_eq!(
        body(
            client()
                .get(format!("{base}/auth/providers"))
                .send()
                .expect("providers")
        )["recovery"],
        json!(false)
    );
    let refused = post(
        &base,
        "/auth/recovery",
        &json!({ "email": "ada@example.test" }),
    );
    assert_eq!(refused.status().as_u16(), 404);
    assert_eq!(body(refused)["error"], json!("recovery_disabled"));
    let links: i64 = database(&s)
        .query_one(
            "select count(*) from donat.auth_invitation where purpose = 'recovery'",
            &[],
        )
        .expect("count")
        .get(0);
    assert_eq!(links, 0);
}

/// The deploy-time commands act on the person an operator means, and an
/// address somebody typed into a registration form is not that: a
/// self-registered account is never handed a role or a tenant by them.
#[test]
fn a_self_registered_account_is_not_adopted_by_the_command_line() {
    let s = suite(
        "auth_cli_unverified",
        &[("DONAT_AUTH_SIGNUP_ROLE", "operator")],
    );
    let base = s.base_url();
    // Somebody registers with an address that is not theirs.
    let registered = post(
        &base,
        "/auth/signup",
        &json!({ "email": "cfo@example.test", "password": PASSWORD }),
    );
    assert_eq!(registered.status().as_u16(), 200);

    for command in ["user", "invite"] {
        let complaint = try_donat_auth(
            &s,
            &[command, "--email", "cfo@example.test", "--role", "auditor"],
            None,
        )
        .expect_err("the command refuses to adopt the row");
        assert!(
            complaint.contains("registered it themselves"),
            "{complaint}"
        );
    }
    let row = database(&s)
        .query_one(
            "select user_role, (select count(*) from donat.auth_invitation) from donat.auth_user",
            &[],
        )
        .expect("one row");
    assert_eq!(
        row.get::<_, String>(0),
        "operator",
        "the role was not changed"
    );
    assert_eq!(row.get::<_, i64>(1), 0, "and no link to it was made");
}

/// One password per address. An invitation for a second row that carries an
/// address somebody already signs in with says so, instead of failing.
#[test]
fn an_invitation_for_an_address_already_in_use_says_so() {
    let s = suite("auth_invitation_address_in_use", &[]);
    let base = s.base_url();
    invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    database(&s)
        .batch_execute(
            "insert into donat.auth_user (user_id, user_email, user_role) \
               values ('second-ada', 'ada@example.test', 'operator'); \
             insert into donat.auth_invitation (id, user_id) \
               values ('0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11', 'second-ada')",
        )
        .expect("a second row with the same address");
    let refused = post(
        &base,
        "/auth/invitation/0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11",
        &json!({ "password": "a password for the second row" }),
    );
    assert_eq!(refused.status().as_u16(), 409);
    assert_eq!(body(refused)["error"], json!("email_taken"));
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        200,
        "the account that had the address still has it"
    );
}

/// A subscription is answered as the session it was started with, for as
/// long as that session stands. Blocking somebody closes the stream they have
/// open, rather than leaving it the one place an ended session still reads.
#[test]
fn an_open_subscription_ends_with_its_session() {
    use tungstenite::Message;
    use tungstenite::client::IntoClientRequest;

    let s = suite("auth_subscription", &[]);
    let base = s.base_url();
    let session = invited_and_signed_in(&s, &base, "ada@example.test", "operator");
    let token = session.split_once('=').expect("name=value").1.to_string();

    let mut request = format!("{}/v1/graphql", s.ws_base())
        .into_client_request()
        .expect("ws request");
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        "graphql-ws".parse().expect("protocol header"),
    );
    let (mut socket, _) = tungstenite::connect(request).expect("ws connect");
    // A bound on every read, so a stream that is never closed fails this case
    // instead of hanging it. Far longer than the few seconds a block takes to
    // reach an open stream.
    match socket.get_ref() {
        tungstenite::stream::MaybeTlsStream::Plain(tcp) => tcp
            .set_read_timeout(Some(std::time::Duration::from_secs(60)))
            .expect("set_read_timeout"),
        _ => panic!("expected a plain tcp stream"),
    }
    socket
        .send(Message::text(
            json!({
                "type": "connection_init",
                "payload": { "headers": { "Authorization": format!("Bearer {token}") } }
            })
            .to_string(),
        ))
        .expect("init");
    socket
        .send(Message::text(
            json!({
                "type": "start",
                "id": "notes",
                "payload": { "query": "subscription { note { id } }" }
            })
            .to_string(),
        ))
        .expect("start");

    // Read until the first data frame: the stream is live, as the operator.
    loop {
        let frame: Json = match socket.read().expect("a frame") {
            Message::Text(text) => serde_json::from_str(text.as_str()).expect("JSON"),
            _ => continue,
        };
        if frame["type"] == json!("data") {
            assert_eq!(frame["payload"]["data"]["note"][0]["id"], json!(1));
            break;
        }
    }

    database(&s)
        .batch_execute("update donat.auth_user set blocked = true")
        .expect("blocking the user");

    // The stream ends by itself: the next thing read is the close, with no
    // further data in between. Waiting on the socket, not on a clock.
    loop {
        match socket.read() {
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                panic!("the subscription of a blocked user was never closed")
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(Message::Text(text)) => {
                let frame: Json = serde_json::from_str(text.as_str()).expect("JSON");
                assert_ne!(
                    frame["type"],
                    json!("data"),
                    "nothing more is sent to an ended session: {frame}"
                );
            }
            Ok(_) => {}
        }
    }
}

/// An invitation's id is a secret, and guessing one is bounded per client. A
/// guess is answered from a lookup alone — no password is hashed for an
/// invitation that does not exist — so a hundred of them cost the engine a
/// hundred small queries, after which that client waits; somebody holding a
/// real link, elsewhere, is not held back.
#[test]
fn guessing_invitation_ids_is_bounded_for_the_client_guessing() {
    let s = suite(
        "auth_invitation_guessing",
        &[("DONAT_AUTH_CLIENT_IP_HEADER", "x-test-client")],
    );
    let base = s.base_url();
    let real = invite(&s, "ada@example.test", "operator");
    let accept = |client_address: &str, id: &str| {
        client()
            .post(format!("{base}/auth/invitation/{id}"))
            .header("x-test-client", client_address)
            .json(&json!({ "password": PASSWORD }))
            .send()
            .expect("the engine responds")
    };

    for guess in 0..100 {
        let refused = accept(
            "203.0.113.9",
            &format!("00000000-0000-4000-8000-{guess:012}"),
        );
        assert_eq!(refused.status().as_u16(), 404, "guess {guess}");
    }
    let throttled = accept("203.0.113.9", &real);
    assert_eq!(
        throttled.status().as_u16(),
        429,
        "even the right id, once that client has guessed enough"
    );
    assert!(
        throttled
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .is_some()
    );
    let has_password: bool = database(&s)
        .query_one("select password_hash is not null from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    assert!(!has_password, "nothing was set by a refused attempt");

    // The person the link was sent to accepts it from their own address.
    assert_eq!(accept("198.51.100.4", &real).status().as_u16(), 200);
}

// ------------------------------------------- a password somebody else knows

/// `POST /auth/password` with a cookie.
fn change_password(
    base: &str,
    cookie: &str,
    current: &str,
    new: &str,
) -> reqwest::blocking::Response {
    client()
        .post(format!("{base}/auth/password"))
        .header(reqwest::header::COOKIE, cookie)
        .json(&json!({ "current_password": current, "new_password": new }))
        .send()
        .expect("the engine responds")
}

/// `GET /auth/session` with a cookie.
fn whoami(base: &str, cookie: &str) -> Json {
    body(
        client()
            .get(format!("{base}/auth/session"))
            .header(reqwest::header::COOKIE, cookie)
            .send()
            .expect("the engine responds"),
    )
}

/// One MCP request with a session's token as the bearer.
fn mcp_with(base: &str, cookie: &str) -> reqwest::blocking::Response {
    let token = cookie
        .strip_prefix(&format!("{COOKIE}="))
        .expect("a session cookie");
    client()
        .post(format!("{base}/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .bearer_auth(token)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .send()
        .expect("mcp responds")
}

/// A password an operator typed is one the operator knows. Whoever signs in
/// with it is let in only as far as choosing their own: the session answers
/// who they are and takes a new password, and refuses everything else until
/// then.
#[test]
fn a_password_an_operator_set_must_be_changed_before_anything_else() {
    let s = suite("auth_password_must_change", &[]);
    let base = s.base_url();
    donat_auth(
        &s,
        &["user", "--email", "ada@example.test", "--role", "operator"],
        None,
    );
    donat_auth(
        &s,
        &["set-password", "--email", "ada@example.test"],
        Some("typed by the operator\n"),
    );

    let signed_in = login(&base, "ada@example.test", "typed by the operator");
    assert_eq!(signed_in.status().as_u16(), 200);
    let restricted = cookie_pair(&signed_in, COOKIE).expect("a session, however restricted");
    let signed_in = body(signed_in);
    assert_eq!(signed_in["authenticated"], json!(true));
    assert_eq!(signed_in["password_change_required"], json!(true));

    // Refused where data is, exactly as an ended session is.
    let refused = graphql(&base, Some(&restricted), None, None);
    assert_eq!(error_code(&refused), "invalid-jwt", "{refused}");
    let mcp = mcp_with(&base, &restricted);
    assert_eq!(mcp.status().as_u16(), 401, "not answered as the person");
    assert_eq!(body(mcp)["error"], json!("invalid_token"));

    // It still says who it is, and what is asked of them.
    let who = whoami(&base, &restricted);
    assert_eq!(who["authenticated"], json!(true), "{who}");
    assert_eq!(who["role"], json!("operator"), "{who}");
    assert_eq!(who["password_change_required"], json!(true), "{who}");
    assert_eq!(who["user"]["email"], json!("ada@example.test"), "{who}");

    // And it takes the new password, after which the person is in.
    let changed = change_password(
        &base,
        &restricted,
        "typed by the operator",
        "chosen by ada herself",
    );
    assert_eq!(changed.status().as_u16(), 200);
    let renewed = cookie_pair(&changed, COOKIE).expect("a new session");
    assert!(body(changed).get("password_change_required").is_none());
    assert!(answered(&graphql(&base, Some(&renewed), None, None)));
    assert!(
        whoami(&base, &renewed)
            .get("password_change_required")
            .is_none()
    );
    // The restricted session ended with the change: it no longer says who it
    // is, and it changes nothing. (GraphQL refuses it either way, so asking
    // there would prove nothing.)
    let ended = whoami(&base, &restricted);
    assert_eq!(
        ended["authenticated"],
        json!(false),
        "the old one ended: {ended}"
    );
    assert!(ended.get("password_change_required").is_none(), "{ended}");
    let refused = change_password(
        &base,
        &restricted,
        "chosen by ada herself",
        "a third password entirely",
    );
    assert_eq!(
        refused.status().as_u16(),
        401,
        "the old one changes nothing"
    );
    assert_eq!(body(refused)["error"], json!("not_signed_in"));

    let again = login(&base, "ada@example.test", "chosen by ada herself");
    assert_eq!(again.status().as_u16(), 200);
    let again_session = cookie_pair(&again, COOKIE).expect("a session");
    assert!(body(again).get("password_change_required").is_none());
    assert!(answered(&graphql(&base, Some(&again_session), None, None)));
    let must_change: bool = database(&s)
        .query_one("select password_must_change from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    assert!(!must_change);
}

/// A stand that sets its own operator's password on every start says the
/// operator chose it, and the operator is not asked to change it.
#[test]
fn a_password_set_without_a_required_change_signs_in_fully() {
    let s = suite("auth_password_no_change", &[]);
    let base = s.base_url();
    donat_auth(
        &s,
        &["user", "--email", "ada@example.test", "--role", "operator"],
        None,
    );
    donat_auth(
        &s,
        &[
            "set-password",
            "--email",
            "ada@example.test",
            "--no-change-required",
        ],
        Some(&format!("{PASSWORD}\n")),
    );
    let signed_in = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(signed_in.status().as_u16(), 200);
    let session = cookie_pair(&signed_in, COOKIE).expect("a session");
    assert!(body(signed_in).get("password_change_required").is_none());
    assert!(answered(&graphql(&base, Some(&session), None, None)));
}

/// Composition rules are a deployment's choice, off unless named: where it
/// names them, a password missing a class is refused with what it is
/// missing.
#[test]
fn composition_rules_apply_only_where_a_deployment_names_them() {
    let s = suite(
        "auth_password_composition",
        &[
            ("DONAT_AUTH_SIGNUP_ROLE", "operator"),
            ("DONAT_AUTH_PASSWORD_REQUIRE", "uppercase,digit,special"),
        ],
    );
    let base = s.base_url();
    let refused = post(
        &base,
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": "only lowercase letters" }),
    );
    assert_eq!(refused.status().as_u16(), 400);
    let refused = body(refused);
    assert_eq!(refused["error"], json!("weak_password"));
    assert_eq!(
        refused["message"],
        json!("the password must include an uppercase letter, a number"),
        "a space is a special character; the rest is named"
    );
    let refused = post(
        &base,
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": "onlylowercaseletters" }),
    );
    assert_eq!(
        body(refused)["message"],
        json!("the password must include an uppercase letter, a number, a special character")
    );

    let registered = post(
        &base,
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": "Has 1 of each!" }),
    );
    assert_eq!(registered.status().as_u16(), 200);
}

/// A tiny stand-in for the breached-password range service: answers
/// `GET <path>/<prefix>` with padding lines and, for the one prefix it was
/// given, the suffix of the one breached password. Records every request
/// line it was sent.
struct BreachStub {
    base: String,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

/// SHA-1 of [`PASSWORD`], upper-case hex: the range service is asked for the
/// first five characters and answers with suffixes.
const BREACHED_SHA1: &str = "ABF7AAD6438836DBE526AA231ABDE2D0EEF74D42";

fn breach_stub() -> BreachStub {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("an address");
    let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            // The rest of the head, so the connection closes cleanly.
            let mut head = String::new();
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line == "\r\n" => break,
                    Ok(_) => head.push_str(&line),
                }
            }
            seen.lock()
                .expect("the request log")
                .push(format!("{}\n{head}", request_line.trim_end()));
            let path = request_line.split(' ').nth(1).unwrap_or("");
            let prefix = path.rsplit('/').next().unwrap_or("");
            let mut body = String::from(
                "0018A45C4D1DEF81644B54AB7F969B88D65:0\r\n\
                 00D4F6E8FA6EECAD2A3AA415EEC418D38EC:2\r\n",
            );
            if prefix == &BREACHED_SHA1[..5] {
                // Lower case on purpose: the scan is case-insensitive.
                body.push_str(&format!(
                    "{}:3730471\r\n",
                    BREACHED_SHA1[5..].to_lowercase()
                ));
            }
            body.push_str("011053FD0102E94D6AE2F8B83D76FAF94F6:0\r\n");
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    BreachStub {
        base: format!("http://{address}/range"),
        requests,
    }
}

impl BreachStub {
    fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("the request log").clone()
    }
}

/// Where a deployment turns the screening on, a password found in known
/// breaches is refused wherever one is chosen — and only the first five
/// characters of its hash ever leave the engine.
#[test]
fn a_breached_password_is_refused_where_a_password_is_chosen() {
    let stub = breach_stub();
    let s = suite(
        "auth_password_breached",
        &[
            ("DONAT_AUTH_SIGNUP_ROLE", "operator"),
            ("DONAT_AUTH_PASSWORD_BREACH_CHECK", "true"),
            ("DONAT_AUTH_PASSWORD_BREACH_API", &stub.base),
        ],
    );
    let base = s.base_url();
    let refused = post(
        &base,
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": PASSWORD }),
    );
    assert_eq!(refused.status().as_u16(), 400);
    assert_eq!(
        body(refused),
        json!({
            "error": "breached_password",
            "message": "this password appears in known data breaches and cannot be used; \
                        choose a different one"
        })
    );
    let registered = post(
        &base,
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": "a password nobody leaked" }),
    );
    assert_eq!(registered.status().as_u16(), 200);
    let session = cookie_pair(&registered, COOKIE).expect("a session");

    // Changing to a breached one is refused the same way.
    let changed = change_password(&base, &session, "a password nobody leaked", PASSWORD);
    assert_eq!(changed.status().as_u16(), 400);
    assert_eq!(body(changed)["error"], json!("breached_password"));

    // And so is choosing one at an invitation.
    let id = invite(&s, "grace@example.test", "operator");
    let accepted = post(
        &base,
        &format!("/auth/invitation/{id}"),
        &json!({ "password": PASSWORD }),
    );
    assert_eq!(accepted.status().as_u16(), 400);
    assert_eq!(body(accepted)["error"], json!("breached_password"));

    let requests = stub.requests();
    assert!(!requests.is_empty());
    for request in &requests {
        let line = request.lines().next().unwrap_or("");
        let path = line.split(' ').nth(1).unwrap_or("");
        let prefix = path
            .strip_prefix("/range/")
            .unwrap_or_else(|| panic!("{line}"));
        assert_eq!(prefix.len(), 5, "{line}");
        assert!(prefix.chars().all(|c| c.is_ascii_hexdigit()), "{line}");
        assert!(!request.contains(PASSWORD), "never the password: {request}");
        assert!(
            !request.contains(&BREACHED_SHA1[5..]),
            "never the rest of the hash"
        );
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("add-padding: true"), "{request}");
        assert!(lower.contains("user-agent: donat/"), "{request}");
    }
}

/// A password that was fine when it was chosen and turns up in a breach
/// later is caught at sign-in: the person is let in only to change it.
/// Screening at sign-in happens at most once a day per person.
#[test]
fn a_password_found_breached_at_sign_in_must_be_changed() {
    let stub = breach_stub();
    let s = suite(
        "auth_password_breached_login",
        &[
            ("DONAT_AUTH_PASSWORD_BREACH_CHECK", "true"),
            ("DONAT_AUTH_PASSWORD_BREACH_API", &stub.base),
        ],
    );
    let base = s.base_url();
    // Set where nothing screens it: from the command line, as the person's
    // own.
    donat_auth(
        &s,
        &["user", "--email", "ada@example.test", "--role", "operator"],
        None,
    );
    donat_auth(
        &s,
        &[
            "set-password",
            "--email",
            "ada@example.test",
            "--no-change-required",
        ],
        Some(&format!("{PASSWORD}\n")),
    );

    let signed_in = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(signed_in.status().as_u16(), 200);
    let restricted = cookie_pair(&signed_in, COOKIE).expect("a session");
    assert_eq!(body(signed_in)["password_change_required"], json!(true));
    let refused = graphql(&base, Some(&restricted), None, None);
    assert_eq!(error_code(&refused), "invalid-jwt", "{refused}");
    let row = database(&s)
        .query_one(
            "select password_must_change, last_breach_check_at is not null \
             from donat.auth_user",
            &[],
        )
        .expect("the row");
    assert!(row.get::<_, bool>(0), "the finding is kept on the row");
    assert!(row.get::<_, bool>(1), "and when it was screened");
    let screened = stub.requests().len();
    assert_eq!(screened, 1);

    // Signing in again within the day asks nobody, and is still restricted.
    let again = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(body(again)["password_change_required"], json!(true));
    assert_eq!(stub.requests().len(), screened);

    let changed = change_password(&base, &restricted, PASSWORD, "a password nobody leaked");
    assert_eq!(changed.status().as_u16(), 200);
    let renewed = cookie_pair(&changed, COOKIE).expect("a new session");
    assert!(answered(&graphql(&base, Some(&renewed), None, None)));
    let fresh = login(&base, "ada@example.test", "a password nobody leaked");
    assert!(body(fresh).get("password_change_required").is_none());
}

/// The screening fails open: a range service that cannot be reached refuses
/// nobody's password.
#[test]
fn an_unreachable_breach_service_refuses_nobody() {
    // A port that was free a moment ago and has nothing listening on it.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        listener.local_addr().expect("an address").port()
    };
    let api = format!("http://127.0.0.1:{closed}/range");
    let s = suite(
        "auth_password_breach_unreachable",
        &[
            ("DONAT_AUTH_SIGNUP_ROLE", "operator"),
            ("DONAT_AUTH_PASSWORD_BREACH_CHECK", "true"),
            ("DONAT_AUTH_PASSWORD_BREACH_API", &api),
        ],
    );
    let base = s.base_url();
    let registered = post(
        &base,
        "/auth/signup",
        &json!({ "email": "ada@example.test", "password": PASSWORD }),
    );
    assert_eq!(registered.status().as_u16(), 200);
    let signed_in = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(signed_in.status().as_u16(), 200);
    assert!(body(signed_in).get("password_change_required").is_none());
}

// ------------------------------------------------------------- the journal

/// The journal's rows of `kind`, once there are `count` of them.
fn journaled(s: &Running, kind: &str, count: usize) -> Vec<Json> {
    donat_conformance::journal::journaled(s.db_url(), kind, count)
}

/// Every sign-in leaves a row an operator can read later — a refused one
/// with the address that was typed and why, never the password — and so does
/// everything a person does to their own account's sessions.
#[test]
fn the_journal_records_sign_ins_and_refusals_without_a_secret() {
    let s = suite(
        "auth_journal",
        &[
            ("DONAT_AUTH_RECOVERY", "true"),
            ("DONAT_AUTH_CLIENT_IP_HEADER", "x-test-client"),
        ],
    );
    let base = s.base_url();
    donat_auth(
        &s,
        &["user", "--email", "ada@example.test", "--role", "operator"],
        None,
    );
    donat_auth(
        &s,
        &[
            "set-password",
            "--email",
            "ada@example.test",
            "--no-change-required",
        ],
        Some(&format!("{PASSWORD}\n")),
    );
    let ada: String = database(&s)
        .query_one("select user_id from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    let attempt = |client_address: &str, email: &str, password: &str| {
        client()
            .post(format!("{base}/auth/login"))
            .header("x-test-client", client_address)
            .json(&json!({ "email": email, "password": password }))
            .send()
            .expect("the engine responds")
    };

    // Refused for the credentials: an address nobody has, and the wrong
    // password for one somebody does. The address is recorded as typed —
    // trimmed and lower-cased, as it is looked up.
    let guessed = "a guessed password nobody may read";
    assert_eq!(
        attempt("203.0.113.9", " Nobody@Example.Test ", guessed)
            .status()
            .as_u16(),
        401
    );
    assert_eq!(
        attempt("203.0.113.9", "ada@example.test", guessed)
            .status()
            .as_u16(),
        401
    );
    let failed = journaled(&s, "sign_in_failed", 2);
    let by_email = |email: &str| {
        failed
            .iter()
            .find(|row| row["email"] == json!(email))
            .unwrap_or_else(|| panic!("a refusal for {email} in {failed:?}"))
            .clone()
    };
    let nobody = by_email("nobody@example.test");
    assert_eq!(nobody["user_id"], Json::Null, "{nobody}");
    assert_eq!(nobody["address"], json!("203.0.113.9"));
    assert_eq!(nobody["detail"], json!({ "reason": "credentials" }));
    let wrong = by_email("ada@example.test");
    assert_eq!(wrong["user_id"], json!(ada), "whose account was guessed at");
    assert_eq!(wrong["detail"], json!({ "reason": "credentials" }));
    assert_eq!(wrong["address"], json!("203.0.113.9"));

    // Signed in.
    assert_eq!(
        attempt("198.51.100.4", "ada@example.test", PASSWORD)
            .status()
            .as_u16(),
        200
    );
    let signed_in = journaled(&s, "sign_in", 1);
    assert_eq!(signed_in[0]["user_id"], json!(ada));
    assert_eq!(signed_in[0]["email"], Json::Null);
    assert_eq!(signed_in[0]["address"], json!("198.51.100.4"));
    assert_eq!(signed_in[0]["detail"], json!({ "method": "password" }));

    // Blocked, and a role nothing declares: said only after the password
    // was proven, and recorded as such.
    database(&s)
        .batch_execute("update donat.auth_user set blocked = true")
        .expect("blocking");
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        403
    );
    database(&s)
        .batch_execute("update donat.auth_user set blocked = false, user_role = 'made-up-role'")
        .expect("an undeclared role");
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        403
    );
    database(&s)
        .batch_execute("update donat.auth_user set user_role = 'operator'")
        .expect("the role back");
    let failed = journaled(&s, "sign_in_failed", 4);
    // Written off the request's path, so in whichever order they landed.
    let mut reasons: Vec<String> = failed[2..]
        .iter()
        .map(|row| row["detail"]["reason"].to_string())
        .collect();
    reasons.sort();
    assert_eq!(reasons, vec!["\"blocked\"", "\"no_role\""]);
    assert!(failed[2..].iter().all(|row| row["user_id"] == json!(ada)));

    // Throttled: recorded once for the client being held back, not once per
    // request it keeps sending — refusing must not become a write per try.
    for _ in 0..10 {
        assert_eq!(
            attempt("192.0.2.7", "grace@example.test", guessed)
                .status()
                .as_u16(),
            401
        );
    }
    for _ in 0..3 {
        assert_eq!(
            attempt("192.0.2.7", "grace@example.test", guessed)
                .status()
                .as_u16(),
            429
        );
    }
    let failed = journaled(&s, "sign_in_failed", 15);
    let throttled: Vec<&Json> = failed
        .iter()
        .filter(|row| row["detail"] == json!({ "reason": "throttled" }))
        .collect();
    assert_eq!(throttled.len(), 1, "{failed:?}");
    assert_eq!(throttled[0]["email"], json!("grace@example.test"));
    assert_eq!(throttled[0]["address"], json!("192.0.2.7"));

    // A password the operator set must be changed: the restricted sign-in
    // says why, and the change is recorded.
    donat_auth(
        &s,
        &["set-password", "--email", "ada@example.test"],
        Some("typed by the operator\n"),
    );
    let restricted = login(&base, "ada@example.test", "typed by the operator");
    assert_eq!(restricted.status().as_u16(), 200);
    let restricted = cookie_pair(&restricted, COOKIE).expect("a restricted session");
    let required = journaled(&s, "password_change_required", 1);
    assert_eq!(required[0]["user_id"], json!(ada));
    assert_eq!(required[0]["detail"], json!({ "reason": "operator_set" }));
    let changed = change_password(&base, &restricted, "typed by the operator", PASSWORD);
    assert_eq!(changed.status().as_u16(), 200);
    let session = cookie_pair(&changed, COOKIE).expect("a new session");
    let changed = journaled(&s, "password_changed", 1);
    assert_eq!(changed[0]["user_id"], json!(ada));

    // Signing out everywhere.
    let everywhere = client()
        .post(format!("{base}/auth/logout/everywhere"))
        .header(reqwest::header::COOKIE, &session)
        .send()
        .expect("the engine responds");
    assert_eq!(everywhere.status().as_u16(), 204);
    let ended = journaled(&s, "sign_out_everywhere", 1);
    assert_eq!(ended[0]["user_id"], json!(ada));

    // A recovery link asked for an address nobody has records nothing; one
    // recorded for an account does.
    for email in ["nobody@example.test", "ada@example.test"] {
        assert_eq!(
            post(&base, "/auth/recovery", &json!({ "email": email }))
                .status()
                .as_u16(),
            204
        );
    }
    let recovery = journaled(&s, "recovery_requested", 1);
    assert_eq!(recovery.len(), 1, "{recovery:?}");
    assert_eq!(recovery[0]["user_id"], json!(ada));
    assert_eq!(recovery[0]["email"], Json::Null);

    // Accepting an invitation.
    let id = invite(&s, "grace@example.test", "operator");
    let accepted = post(
        &base,
        &format!("/auth/invitation/{id}"),
        &json!({ "password": PASSWORD }),
    );
    assert_eq!(accepted.status().as_u16(), 200);
    let grace: String = database(&s)
        .query_one(
            "select user_id from donat.auth_user where user_email = 'grace@example.test'",
            &[],
        )
        .expect("the row")
        .get(0);
    let accepted = journaled(&s, "invitation_accepted", 1);
    assert_eq!(accepted[0]["user_id"], json!(grace));

    // Nothing anywhere in the journal is a password.
    let journal = donat_conformance::journal::journal(s.db_url());
    let everything = serde_json::to_string(&journal).expect("text");
    for secret in [guessed, PASSWORD, "typed by the operator"] {
        assert!(
            !everything.contains(secret),
            "{secret:?} is in the journal: {everything}"
        );
    }
    let throttled = journal
        .iter()
        .filter(|row| row["detail"] == json!({ "reason": "throttled" }))
        .count();
    assert_eq!(throttled, 1, "still one: {journal:?}");
    let unaddressed: Vec<&Json> = journal
        .iter()
        .filter(|row| row["address"].is_null())
        .collect();
    assert!(
        unaddressed.is_empty(),
        "every event a request caused says where it came from: {unaddressed:?}"
    );
}

// ------------------------------------------------------------ review cases

/// Sign in with a password an operator set: the restricted session that may
/// only change it.
fn restricted_session(s: &Running, base: &str, email: &str, password: &str) -> String {
    donat_auth(s, &["user", "--email", email, "--role", "operator"], None);
    donat_auth(
        s,
        &["set-password", "--email", email],
        Some(&format!("{password}\n")),
    );
    let signed_in = login(base, email, password);
    assert_eq!(signed_in.status().as_u16(), 200);
    let restricted = cookie_pair(&signed_in, COOKIE).expect("a restricted session");
    assert_eq!(body(signed_in)["password_change_required"], json!(true));
    restricted
}

/// A password that must be changed is changed into another one: "changing"
/// it to itself is refused — for the restricted session, which would
/// otherwise clear the mark and keep the password the operator knows, and
/// for anybody else, who would end their sessions for nothing.
#[test]
fn the_new_password_must_differ_from_the_one_it_replaces() {
    let s = suite("auth_password_same", &[]);
    let base = s.base_url();
    let restricted = restricted_session(&s, &base, "ada@example.test", "typed by the operator");

    let refused = change_password(
        &base,
        &restricted,
        "typed by the operator",
        "typed by the operator",
    );
    assert_eq!(refused.status().as_u16(), 400);
    assert_eq!(
        body(refused),
        json!({
            "error": "same_password",
            "message": "the new password must differ from the current one"
        })
    );
    // The mark stays, and so does the restricted session.
    let must_change: bool = database(&s)
        .query_one("select password_must_change from donat.auth_user", &[])
        .expect("the row")
        .get(0);
    assert!(must_change, "still a password somebody else knows");
    assert_eq!(
        whoami(&base, &restricted)["password_change_required"],
        json!(true)
    );

    // A full session is held to the same rule.
    let changed = change_password(&base, &restricted, "typed by the operator", PASSWORD);
    assert_eq!(changed.status().as_u16(), 200);
    let session = cookie_pair(&changed, COOKIE).expect("a full session");
    let refused = change_password(&base, &session, PASSWORD, PASSWORD);
    assert_eq!(refused.status().as_u16(), 400);
    assert_eq!(body(refused)["error"], json!("same_password"));
    assert!(
        answered(&graphql(&base, Some(&session), None, None)),
        "nothing ended"
    );
}

/// A session that may only change its password is refused on every route
/// only the person at their own browser may use — it is not yet the person.
#[test]
fn a_restricted_session_is_refused_where_only_the_person_may_act() {
    let s = suite("auth_password_restricted_routes", &[]);
    let base = s.base_url();
    let restricted = restricted_session(&s, &base, "ada@example.test", "typed by the operator");
    let same_origin = |request: reqwest::blocking::RequestBuilder| {
        request
            .header(reqwest::header::COOKIE, &restricted)
            .header("origin", PUBLIC_URL)
            .header("sec-fetch-site", "same-origin")
            .send()
            .expect("the engine responds")
    };
    for (what, response) in [
        (
            "issuing a key",
            same_origin(
                client()
                    .post(format!("{base}/auth/keys"))
                    .json(&json!({ "name": "script" })),
            ),
        ),
        (
            "listing keys",
            same_origin(client().get(format!("{base}/auth/keys"))),
        ),
        (
            "approving an application",
            same_origin(
                client()
                    .post(format!("{base}/oauth/authorize"))
                    .json(&json!({
                        "response_type": "code",
                        "client_id": "0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11",
                        "redirect_uri": "http://localhost:33418/callback",
                        "code_challenge": "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
                        "code_challenge_method": "S256",
                        "approve": true
                    })),
            ),
        ),
        (
            "approving a device",
            same_origin(
                client()
                    .post(format!("{base}/oauth/device"))
                    .json(&json!({ "user_code": "WDJB-MJHT", "approve": true })),
            ),
        ),
        (
            "signing out everywhere",
            same_origin(client().post(format!("{base}/auth/logout/everywhere"))),
        ),
        (
            "listing applications",
            same_origin(client().get(format!("{base}/auth/applications"))),
        ),
    ] {
        assert_eq!(response.status().as_u16(), 401, "{what}");
    }
    let keys: i64 = database(&s)
        .query_one("select count(*) from donat.auth_key", &[])
        .expect("count")
        .get(0);
    assert_eq!(keys, 0, "no key was issued");
    // And nothing was ended: the restricted session still says who it is.
    assert_eq!(
        whoami(&base, &restricted)["password_change_required"],
        json!(true)
    );
}

/// Refused sign-ins are journaled a bounded number of times per client
/// network, so a stranger guessing at addresses nobody has does not get a
/// write per guess — however many addresses of one IPv6 network they send
/// from. A network next to it, and an IPv4 client, are counted apart.
#[test]
fn refused_sign_ins_are_journaled_a_bounded_number_of_times_per_network() {
    const PER_NETWORK: usize = 20;
    let s = suite(
        "auth_journal_bounded",
        &[("DONAT_AUTH_CLIENT_IP_HEADER", "x-test-client")],
    );
    let base = s.base_url();
    let attempt = |client_address: &str, email: &str| {
        let response = client()
            .post(format!("{base}/auth/login"))
            .header("x-test-client", client_address)
            .json(&json!({ "email": email, "password": "a guess" }))
            .send()
            .expect("the engine responds");
        assert_eq!(response.status().as_u16(), 401, "{client_address} {email}");
    };
    // One /64, a fresh address and a fresh account for every guess: no
    // throttle key repeats, and only the journal's brake is left.
    for index in 0..PER_NETWORK + 5 {
        attempt(
            &format!("2001:db8:1:2::{:x}", index + 1),
            &format!("nobody{index}@example.test"),
        );
    }
    attempt("2001:db8:1:3::1", "neighbour@example.test");
    attempt("198.51.100.7", "four@example.test");
    // Something written after all of them, to wait on.
    donat_auth(
        &s,
        &["user", "--email", "ada@example.test", "--role", "operator"],
        None,
    );
    donat_auth(
        &s,
        &[
            "set-password",
            "--email",
            "ada@example.test",
            "--no-change-required",
        ],
        Some(&format!("{PASSWORD}\n")),
    );
    assert_eq!(
        login(&base, "ada@example.test", PASSWORD).status().as_u16(),
        200
    );
    journaled(&s, "sign_in", 1);
    let failed = journaled(&s, "sign_in_failed", PER_NETWORK + 2);
    let from = |prefix: &str| {
        failed
            .iter()
            .filter(|row| {
                row["address"]
                    .as_str()
                    .is_some_and(|a| a.starts_with(prefix))
            })
            .count()
    };
    assert_eq!(from("2001:db8:1:2::"), PER_NETWORK, "{failed:?}");
    assert_eq!(from("2001:db8:1:3::"), 1, "the network next to it");
    assert_eq!(from("198.51.100.7"), 1, "an IPv4 client");
    assert_eq!(failed.len(), PER_NETWORK + 2, "{failed:?}");
}

/// A breach service that answers with an error at sign-in is noted like one
/// that answered: the next sign-in within the day does not ask it again —
/// so while it is down, every sign-in does not wait on it.
#[test]
fn a_breach_lookup_that_failed_at_sign_in_is_not_repeated_within_the_day() {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("an address");
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line == "\r\n" => break,
                    Ok(_) => {}
                }
            }
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = write!(
                stream,
                "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            );
        }
    });
    let api = format!("http://{address}/range");
    let s = suite(
        "auth_password_breach_failing",
        &[
            ("DONAT_AUTH_PASSWORD_BREACH_CHECK", "true"),
            ("DONAT_AUTH_PASSWORD_BREACH_API", &api),
        ],
    );
    let base = s.base_url();
    donat_auth(
        &s,
        &["user", "--email", "ada@example.test", "--role", "operator"],
        None,
    );
    donat_auth(
        &s,
        &[
            "set-password",
            "--email",
            "ada@example.test",
            "--no-change-required",
        ],
        Some(&format!("{PASSWORD}\n")),
    );

    let first = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(first.status().as_u16(), 200);
    assert!(
        body(first).get("password_change_required").is_none(),
        "fails open"
    );
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
    let noted: bool = database(&s)
        .query_one(
            "select last_breach_check_at is not null from donat.auth_user",
            &[],
        )
        .expect("the row")
        .get(0);
    assert!(noted, "the failed lookup is noted on the row");

    let second = login(&base, "ada@example.test", PASSWORD);
    assert_eq!(second.status().as_u16(), 200);
    assert_eq!(
        asked.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "not asked again within the day"
    );
}

/// One open invitation per person: running `donat auth invite` again while
/// the last link is still good prints that link, so a deploy step that
/// retries mints no second live secret. `--expires-in` bounds a new link's
/// life; the table's seven days stand without it.
#[test]
fn an_invitation_is_handed_out_once_while_it_is_open_and_its_life_can_be_set() {
    let s = suite("auth_invite_once", &[]);

    let first = invite(&s, "ops@example.test", "operator");
    let again = invite(&s, "ops@example.test", "operator");
    assert_eq!(
        first, again,
        "the open link is printed again, not a second one"
    );
    let open: i64 = database(&s)
        .query_one(
            "select count(*) from donat.auth_invitation where accepted_at is null",
            &[],
        )
        .expect("count")
        .get(0);
    assert_eq!(open, 1);

    // A link for somebody else lasts as long as asked, and no longer.
    let printed = donat_auth(
        &s,
        &[
            "invite",
            "--email",
            "pm@example.test",
            "--role",
            "operator",
            "--expires-in",
            "1h",
        ],
        None,
    );
    assert!(printed.contains("invitation: "), "{printed}");
    let within_the_hour: bool = database(&s)
        .query_one(
            "select i.expires_at between now() + interval '59 minutes' and now() + interval '61 minutes' \
             from donat.auth_invitation i join donat.auth_user u on u.user_id = i.user_id \
             where u.user_email = 'pm@example.test'",
            &[],
        )
        .expect("the row")
        .get(0);
    assert!(within_the_hour, "--expires-in 1h is an hour");

    // A life outside the bounds is refused before anything is written.
    for bad in ["91d", "10s", "soon"] {
        let complaint = try_donat_auth(
            &s,
            &[
                "invite",
                "--email",
                "qa@example.test",
                "--role",
                "operator",
                "--expires-in",
                bad,
            ],
            None,
        )
        .expect_err("refused");
        assert!(complaint.contains("--expires-in"), "{bad}: {complaint}");
    }
    let qa: i64 = database(&s)
        .query_one(
            "select count(*) from donat.auth_user where user_email = 'qa@example.test'",
            &[],
        )
        .expect("count")
        .get(0);
    assert_eq!(qa, 0, "a refused invitation creates nobody");
}

/// An open link is handed back only while it would still let the person in:
/// once their address changes, the old link is dead and a new one is made.
#[test]
fn an_invitation_to_an_address_no_longer_theirs_is_not_handed_back() {
    let s = suite("auth_invite_moved", &[]);
    let first = invite(&s, "old@example.test", "operator");
    database(&s)
        .execute(
            "update donat.auth_user set user_email = 'new@example.test' where user_email = 'old@example.test'",
            &[],
        )
        .expect("the address changes");
    let second = invite(&s, "new@example.test", "operator");
    assert_ne!(
        first, second,
        "the link sent to the old address is not printed again"
    );
}
