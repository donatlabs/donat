//! Single sign-on into the engine's own users, end to end.
//!
//! The engine keeps its users (`donat.auth_user`) and issues its own session:
//! a browser goes to `/sso/login`, comes back from the provider to
//! `/sso/callback`, and leaves holding a token **this engine signed** for a
//! row it resolved or created. From there on nothing is special — the token is
//! verified the way every token is, and the role in it is answered through
//! the same permissions as any other role.
//!
//! These cases drive the whole path against a stub provider, because each
//! part is only worth anything if the last step works: a request answered
//! under the role the sign-in resolved, and refused under one it did not.

use donat_conformance::browser::{client, cookie_pair, location, query_of, set_cookie};
use donat_conformance::{FixtureColumn, FixtureColumnType, Running, Suite, TableFixture, idp_stub};
use serde_json::{Map, Value as Json, json};

/// The key the stub provider signs its own tokens with. Deliberately not the
/// engine's: a session cookie that verifies proves the engine minted it,
/// rather than handing the provider's token back.
const PROVIDER_KEY: &str = "conformance-provider-signing-key-0123456789";

/// The key the engine signs sessions with.
const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";

const PUBLIC_URL: &str = "http://127.0.0.1:0";
const COOKIE: &str = "donat_session";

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

/// A suite with the login on and a table the `operator` role may read. No
/// other authentication is configured: the only way to hold a role here is to
/// sign in.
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

/// The variables of a generic provider pointed at `idp`, plus `extra` — which
/// may set a variable again; the later value is the one the engine sees.
fn generic<'a>(idp: &idp_stub::IdpStub, extra: &[(&'a str, &'a str)]) -> Vec<(&'a str, String)> {
    let mut env = vec![
        (
            "DONAT_SSO_GENERIC_CLIENT_ID",
            "donat-conformance".to_string(),
        ),
        (
            "DONAT_SSO_GENERIC_CLIENT_SECRET",
            "conformance-client-secret".to_string(),
        ),
        (
            "DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT",
            idp.authorization_endpoint(),
        ),
        ("DONAT_SSO_GENERIC_TOKEN_ENDPOINT", idp.token_endpoint()),
        (
            "DONAT_SSO_GENERIC_USERINFO_ENDPOINT",
            idp.userinfo_endpoint(),
        ),
        // Where this suite's provider puts a role. Naming the claim is what
        // makes it one: see `a_role_claim_nobody_named_is_not_a_role`.
        ("DONAT_SSO_GENERIC_USER_ROLE_ATTRIBUTE", "role".to_string()),
    ];
    env.extend(extra.iter().map(|(key, value)| (*key, value.to_string())));
    env
}

fn generic_suite(name: &str, idp: &idp_stub::IdpStub, extra: &[(&str, &str)]) -> Running {
    let env = generic(idp, extra);
    let borrowed: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    suite(name, &borrowed)
}

/// Drive one sign-in up to the callback and return the callback's response.
fn sign_in_with(base: &str, provider: Option<&str>, redirect: &str) -> reqwest::blocking::Response {
    let http = client();
    let provider = provider
        .map(|id| format!("&provider={id}"))
        .unwrap_or_default();
    let login = http
        .get(format!("{base}/sso/login?redirect={redirect}{provider}"))
        .send()
        .expect("login responds");
    assert_eq!(login.status().as_u16(), 302, "login is a redirect");
    let flow = set_cookie(&login, "donat_auth_flow").expect("the run is recorded");
    assert!(flow.contains("HttpOnly"), "{flow}");
    let authorize_url = location(&login);
    let authorize = query_of(&authorize_url);
    assert_eq!(
        authorize.get("code_challenge_method").map(String::as_str),
        Some("S256"),
        "every run is PKCE-protected"
    );
    assert!(authorize.contains_key("state"));

    let provider = http
        .get(&authorize_url)
        .send()
        .expect("the provider answers");
    let returned = query_of(&location(&provider));

    http.get(format!(
        "{base}/sso/callback?code={}&state={}",
        returned.get("code").expect("a code"),
        returned.get("state").expect("a state")
    ))
    .header(
        reqwest::header::COOKIE,
        flow.split(';').next().expect("a cookie value"),
    )
    .send()
    .expect("callback responds")
}

fn sign_in(base: &str, redirect: &str) -> reqwest::blocking::Response {
    sign_in_with(base, None, redirect)
}

/// A sign-in that was refused: sent back to the login page with a reason, and
/// holding no session.
fn assert_refused(callback: &reqwest::blocking::Response, reason: &str) {
    assert_eq!(
        callback.status().as_u16(),
        303,
        "a refusal goes back to the login page"
    );
    assert_eq!(location(callback), format!("/login?error={reason}"));
    assert!(cookie_pair(callback, COOKIE).is_none(), "no session");
    assert!(
        set_cookie(callback, "donat_auth_flow").is_some_and(|c| c.contains("Max-Age=0")),
        "the run is cleared"
    );
}

fn session_of(callback: &reqwest::blocking::Response) -> String {
    cookie_pair(callback, COOKIE).expect("the session cookie is set")
}

fn notes_as(base: &str, session: &str, role: &str) -> Json {
    client()
        .post(format!("{base}/v1/graphql"))
        .header(reqwest::header::COOKIE, session)
        .header("X-Donat-Role", role)
        .json(&json!({ "query": "{ note { id body } }" }))
        .send()
        .expect("graphql responds")
        .json::<Json>()
        .expect("a JSON body")
}

fn answered(base: &str, session: &str) -> bool {
    notes_as(base, session, "operator")["data"]["note"][0]["id"] == json!(1)
}

/// Every row of `donat.auth_user`, oldest first, as
/// `(user_id, sso_user_id, user_email, user_alias, user_role)`.
type UserRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn database(suite: &Running) -> postgres::Client {
    postgres::Client::connect(suite.db_url(), postgres::NoTls).expect("connect to suite db")
}

fn users(suite: &Running) -> Vec<UserRow> {
    database(suite)
        .query(
            "select user_id, sso_user_id, user_email, user_alias, user_role \
             from donat.auth_user order by created_at, user_id",
            &[],
        )
        .expect("reading donat.auth_user")
        .into_iter()
        .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)))
        .collect()
}

fn provider_tokens() -> Map<String, Json> {
    let mut claims = Map::new();
    claims.insert("sub".to_string(), json!("provider-subject-1"));
    claims
}

fn claims(value: Json) -> Map<String, Json> {
    value.as_object().expect("an object").clone()
}

/// The whole flow: somebody the engine has never seen signs in, becomes a
/// row, and is answered under the role the provider named for them — through
/// a token the engine signed, not the provider's.
#[test]
fn a_first_sign_in_creates_the_user_and_issues_the_engines_own_session() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "Ada@Example.Test",
        "given_name": "Ada",
        "family_name": "Lovelace",
        "role": "operator"
    }));
    let s = generic_suite("sso_first_sign_in", &idp, &[]);
    let base = s.base_url();

    let callback = sign_in(&base, "/product");
    assert_eq!(callback.status().as_u16(), 302, "the callback redirects");
    assert_eq!(location(&callback), "/product");
    let cookie = set_cookie(&callback, COOKIE).expect("the session cookie is set");
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("SameSite=Lax"), "{cookie}");
    assert!(
        set_cookie(&callback, "donat_auth_flow").is_some_and(|c| c.contains("Max-Age=0")),
        "the finished run is cleared"
    );

    // The exchange proved this browser started the run, and the client
    // authenticated as a confidential one.
    let exchange = idp.exchanges().pop().expect("the code was exchanged");
    assert_eq!(
        exchange.form.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert!(
        exchange
            .form
            .get("code_verifier")
            .is_some_and(|v| !v.is_empty())
    );
    assert_eq!(
        exchange.form.get("redirect_uri").map(String::as_str),
        Some("http://127.0.0.1:0/sso/callback")
    );
    assert!(
        exchange
            .authorization
            .as_deref()
            .is_some_and(|value| value.starts_with("Basic ")),
        "the secret travels in the Authorization header by default"
    );
    assert!(!exchange.form.contains_key("client_secret"));
    // Who the person is was asked of the provider, with the token it issued.
    assert!(
        idp.userinfo_requests()
            .pop()
            .flatten()
            .is_some_and(|value| value.starts_with("Bearer ")),
    );

    // The person is a row now: the provider's subject, a lower-cased address,
    // a name to show, and the role the provider named.
    assert_eq!(
        users(&s),
        vec![(
            "provider-subject-1".to_string(),
            Some("provider-subject-1".to_string()),
            Some("ada@example.test".to_string()),
            Some("Ada Lovelace".to_string()),
            Some("operator".to_string()),
        )]
    );

    // The cookie is the engine's token for that row.
    let session = session_of(&callback);
    let token = session.split_once('=').expect("name=value").1;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
    validation.set_issuer(&[PUBLIC_URL]);
    validation.validate_aud = false;
    let decoded = jsonwebtoken::decode::<Json>(
        token,
        &jsonwebtoken::DecodingKey::from_secret(SESSION_KEY.as_bytes()),
        &validation,
    )
    .expect("the session is signed with the engine's key and names it as issuer");
    assert_eq!(decoded.claims["sub"], json!("provider-subject-1"));
    assert_eq!(decoded.claims["email"], json!("ada@example.test"));

    // And it is a session: answered under the role the sign-in resolved,
    // refused under one it did not.
    assert_eq!(
        notes_as(&base, &session, "operator"),
        json!({ "data": { "note": [{ "id": 1, "body": "visible to the operator" }] } }),
    );
    let refused = notes_as(&base, &session, "auditor");
    assert_eq!(
        refused["errors"][0]["extensions"]["code"],
        json!("access-denied"),
        "a session never holds a role the sign-in did not resolve: {refused}"
    );
    // The same token is a bearer for a caller that is not a browser.
    let as_bearer = client()
        .post(format!("{base}/v1/graphql"))
        .bearer_auth(token)
        .json(&json!({ "query": "{ note { id } }" }))
        .send()
        .expect("graphql responds")
        .json::<Json>()
        .expect("a JSON body");
    assert_eq!(as_bearer["data"]["note"][0]["id"], json!(1));
}

/// Signing in again is the same person, not a second one — and the role the
/// provider gave them lasts exactly as long as the provider goes on giving it.
#[test]
fn a_second_sign_in_resolves_the_same_row_and_a_providers_role_does_not_outlive_it() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "role": "operator"
    }));
    let s = generic_suite("sso_second_sign_in", &idp, &[]);
    let base = s.base_url();
    assert_eq!(sign_in(&base, "/").status().as_u16(), 302);
    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    let rows = users(&s);
    assert_eq!(rows.len(), 1, "one person, one row: {rows:?}");
    assert!(answered(&base, &session_of(&callback)));

    // The provider stops naming a role anybody declares. The role on the row
    // was the provider's, not somebody's assignment here, so it stops
    // applying: with no default, the person is refused.
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "role": "nobody-declared-this"
    }));
    assert_refused(&sign_in(&base, "/"), "no_role");
    assert_eq!(users(&s).len(), 1, "refused, not deleted");

    // A role somebody assigned to the row here is the row's own, and stands
    // whatever the provider says or does not say.
    database(&s)
        .batch_execute("update donat.auth_user set user_role = 'operator', sso_role = null")
        .expect("assigning a role");
    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    assert!(answered(&base, &session_of(&callback)));
}

/// A claim that merely happens to be called `role` grants nothing until a
/// deployment says that is where its provider puts one.
#[test]
fn a_role_claim_nobody_named_is_not_a_role() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({ "sub": "provider-subject-1", "role": "operator" }));
    let s = generic_suite(
        "sso_unnamed_role_claim",
        &idp,
        &[("DONAT_SSO_GENERIC_USER_ROLE_ATTRIBUTE", "")],
    );
    assert_refused(&sign_in(&s.base_url(), "/"), "no_role");
    assert!(users(&s).is_empty());
}

/// An invited person — a row somebody created before they ever signed in — is
/// found by their address, linked to the provider's identity, and keeps the
/// role the row was given.
#[test]
fn a_sign_in_links_an_invited_row_by_email_and_keeps_its_role() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    // The provider names no role at all.
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "email_verified": true
    }));
    let s = generic_suite("sso_invited", &idp, &[]);
    let base = s.base_url();
    database(&s)
        .batch_execute(
            "insert into donat.auth_user (user_id, user_email, user_role) \
             values ('invited-ada', 'ada@example.test', 'operator')",
        )
        .expect("seeding an invited row");

    let callback = sign_in(&base, "/");
    assert_eq!(
        callback.status().as_u16(),
        302,
        "the invited person signs in"
    );
    assert_eq!(
        users(&s),
        vec![(
            "invited-ada".to_string(),
            Some("provider-subject-1".to_string()),
            Some("ada@example.test".to_string()),
            None,
            Some("operator".to_string()),
        )],
        "the invited row is linked, not duplicated"
    );
    assert!(answered(&base, &session_of(&callback)));
}

/// Somebody who registered themselves with an address nobody checked does not
/// get the sign-in of whoever really owns that address: the provider's
/// identity becomes its own row.
#[test]
fn a_sign_in_never_links_a_row_whose_address_nobody_verified() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "role": "operator"
    }));
    let s = generic_suite("sso_unverified_row", &idp, &[]);
    let base = s.base_url();
    database(&s)
        .batch_execute(
            "insert into donat.auth_user (user_id, user_email, email_verified, user_role, password_hash) \
             values ('squatter', 'ada@example.test', false, 'operator', 'not-a-hash')",
        )
        .expect("seeding a self-registered row");

    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    let rows = users(&s);
    assert_eq!(rows.len(), 2, "a second row, not a link: {rows:?}");
    let squatter = rows.iter().find(|row| row.0 == "squatter").expect("kept");
    assert_eq!(squatter.1, None, "the squatter's row is linked to nobody");
    let real = rows
        .iter()
        .find(|row| row.0 == "provider-subject-1")
        .expect("the provider's identity has its own row");
    assert_eq!(
        real.2, None,
        "and it does not carry an address another row already holds"
    );
}

/// An address outside the allowed domains is refused before anything is
/// written: no row, no session.
#[test]
fn an_address_outside_the_allowed_domains_is_refused_and_leaves_no_row() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "mallory@elsewhere.test",
        "role": "operator"
    }));
    let s = generic_suite(
        "sso_domain",
        &idp,
        &[("DONAT_SSO_ALLOWED_EMAIL_DOMAINS", "example.test")],
    );
    let base = s.base_url();

    assert_refused(&sign_in(&base, "/"), "email_not_allowed");
    assert!(users(&s).is_empty(), "nothing was written");

    // With a restriction, saying nothing about the address is not a way in.
    idp.set_userinfo(json!({ "sub": "provider-subject-1", "role": "operator" }));
    assert_refused(&sign_in(&base, "/"), "email_not_allowed");
    assert!(users(&s).is_empty());

    // Nor is an address in the right domain that the provider itself says it
    // has not verified: "only these domains" is about whose address it is.
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "mallory@example.test",
        "email_verified": false,
        "role": "operator"
    }));
    assert_refused(&sign_in(&base, "/"), "email_not_verified");
    assert!(users(&s).is_empty());
}

/// Somebody the provider vouches for but who resolves to no declared role is
/// not signed in as nothing: the sign-in is refused. With a default role
/// configured the same person is let in under it.
#[test]
fn a_sign_in_that_resolves_to_no_role_is_refused_unless_a_default_is_declared() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test"
    }));
    let s = generic_suite("sso_no_role", &idp, &[]);
    assert_refused(&sign_in(&s.base_url(), "/"), "no_role");
    assert!(users(&s).is_empty(), "nobody without a role becomes a row");

    let s = generic_suite(
        "sso_default_role",
        &idp,
        &[("DONAT_SSO_DEFAULT_ROLE", "operator")],
    );
    let base = s.base_url();
    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    assert_eq!(users(&s)[0].4.as_deref(), Some("operator"));
    assert!(answered(&base, &session_of(&callback)));
}

/// The provider's groups are mapped onto this deployment's roles by a
/// declared mapping; the first declared role with a matching group wins.
#[test]
fn a_providers_groups_are_mapped_onto_declared_roles() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "realm": { "groups": ["everyone", "platform-ops"] }
    }));
    let mapping = json!({
        "group_claim": "realm.groups",
        "roles": { "operator": ["platform-ops"], "auditor": ["everyone"] }
    })
    .to_string();
    let s = generic_suite(
        "sso_role_mapping",
        &idp,
        &[("DONAT_SSO_ROLE_MAPPINGS", &mapping)],
    );
    let base = s.base_url();
    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302, "mapped to a role");
    assert_eq!(users(&s)[0].4.as_deref(), Some("operator"));

    // Taken out of the group, they lose what the group gave them: the role on
    // the row was the mapping's, and no mapping matches any more.
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "realm": { "groups": ["somewhere-else"] }
    }));
    assert_refused(&sign_in(&base, "/"), "no_role");
}

/// A provider that puts roles in its access token rather than in userinfo is
/// read there: the token came back from the token endpoint, like userinfo.
#[test]
fn a_role_carried_in_the_access_token_is_read_from_it() {
    let idp = idp_stub::spawn(
        PROVIDER_KEY,
        claims(json!({ "sub": "provider-subject-1", "role": ["operator"] })),
    );
    idp.set_userinfo(json!({ "sub": "provider-subject-1", "email": "ada@example.test" }));
    let s = generic_suite("sso_access_token_role", &idp, &[]);
    let base = s.base_url();
    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    assert_eq!(users(&s)[0].4.as_deref(), Some("operator"));
    assert!(answered(&base, &session_of(&callback)));
}

/// A provider with no readable userinfo endpoint still says who signed in, in
/// the id token of the same exchange.
#[test]
fn an_id_token_answers_when_userinfo_does_not() {
    let idp = idp_stub::spawn_with_id_token(
        PROVIDER_KEY,
        provider_tokens(),
        claims(json!({
            "sub": "provider-subject-1",
            "email": "ada@example.test",
            "role": "operator"
        })),
    );
    // No userinfo was set: the stub answers 404 there.
    let s = generic_suite("sso_id_token", &idp, &[]);
    let callback = sign_in(&s.base_url(), "/");
    assert_eq!(callback.status().as_u16(), 302);
    assert_eq!(
        users(&s)[0].2.as_deref(),
        Some("ada@example.test"),
        "identified from the id token"
    );
}

/// With a required group, only its members sign in at all.
#[test]
fn only_members_of_the_required_group_sign_in() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    let mapping = json!({ "group_claim": "groups", "roles": {} }).to_string();
    let s = generic_suite(
        "sso_required_group",
        &idp,
        &[
            ("DONAT_SSO_ROLE_MAPPINGS", &mapping),
            ("DONAT_SSO_REQUIRED_GROUP", "staff"),
        ],
    );
    let base = s.base_url();

    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "role": "operator",
        "groups": ["contractors"]
    }));
    assert_refused(&sign_in(&base, "/"), "not_in_group");
    assert!(users(&s).is_empty());

    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "role": "operator",
        "groups": ["contractors", "staff"]
    }));
    assert_eq!(sign_in(&base, "/").status().as_u16(), 302);
}

/// A blocked row cannot sign in, and is not quietly unblocked or duplicated.
#[test]
fn a_blocked_user_is_refused() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({ "sub": "provider-subject-1", "role": "operator" }));
    let s = generic_suite("sso_blocked", &idp, &[]);
    let base = s.base_url();
    assert_eq!(sign_in(&base, "/").status().as_u16(), 302);
    database(&s)
        .batch_execute("update donat.auth_user set blocked = true")
        .expect("blocking the user");

    assert_refused(&sign_in(&base, "/"), "blocked");
    assert_eq!(users(&s).len(), 1);
}

/// A callback that cannot be tied to a run this browser started mints
/// nothing and writes nothing.
#[test]
fn a_callback_without_the_browsers_own_run_creates_nobody() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({ "sub": "provider-subject-1", "role": "operator" }));
    let s = generic_suite("sso_forged", &idp, &[]);
    let base = s.base_url();

    let forged = client()
        .get(format!(
            "{base}/sso/callback?code={}&state=not-this-browsers",
            idp_stub::CODE
        ))
        .send()
        .expect("callback responds");
    assert_eq!(forged.status().as_u16(), 400);
    assert!(cookie_pair(&forged, COOKIE).is_none(), "no session");

    // Nor does a callback for somebody else's run, arriving in a browser that
    // did start one of its own: the `state` has to be this run's.
    let http = client();
    let login = http
        .get(format!("{base}/sso/login"))
        .send()
        .expect("login responds");
    let flow = set_cookie(&login, "donat_auth_flow").expect("the run is recorded");
    let mismatched = http
        .get(format!(
            "{base}/sso/callback?code={}&state=another-runs-state",
            idp_stub::CODE
        ))
        .header(
            reqwest::header::COOKIE,
            flow.split(';').next().expect("a cookie value"),
        )
        .send()
        .expect("callback responds");
    assert_eq!(mismatched.status().as_u16(), 400);
    assert!(cookie_pair(&mismatched, COOKIE).is_none(), "no session");

    assert!(idp.exchanges().is_empty(), "no code was ever exchanged");
    assert!(users(&s).is_empty());
}

/// A return path is a path on this origin. One that a browser would read as
/// another site — however it is dressed — is replaced by the root.
#[test]
fn a_sign_in_never_returns_the_browser_to_another_site() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({ "sub": "provider-subject-1", "role": "operator" }));
    let s = generic_suite("sso_redirect", &idp, &[]);
    let base = s.base_url();
    for redirect in [
        "//evil.example",
        "https://evil.example",
        // A browser drops a tab while parsing a URL: this is `//evil.example`.
        "/%09/evil.example",
        "/%0a/evil.example",
        "/%5Cevil.example",
    ] {
        let callback = sign_in(&base, redirect);
        assert_eq!(callback.status().as_u16(), 302, "{redirect}");
        assert_eq!(location(&callback), "/", "{redirect}");
    }
    assert_eq!(
        location(&sign_in(&base, "/orders?page=2")),
        "/orders?page=2"
    );
}

/// An address is enough to claim an invitation nobody has taken up. It is not
/// enough to walk into an account somebody already signs in to: that takes
/// the provider saying it verified the address.
#[test]
fn an_account_with_a_password_is_linked_only_by_a_verified_address() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    let s = generic_suite("sso_established_account", &idp, &[]);
    let base = s.base_url();
    database(&s)
        .batch_execute(
            "insert into donat.auth_user (user_id, user_email, user_role, password_hash) \
             values ('the-operator', 'operator@example.test', 'operator', 'a-hash')",
        )
        .expect("seeding an account in use");

    // The provider repeats the address and says nothing about verifying it.
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "operator@example.test",
        "role": "operator"
    }));
    assert_eq!(sign_in(&base, "/").status().as_u16(), 302);
    let rows = users(&s);
    assert_eq!(
        rows.len(),
        2,
        "a row of its own, not the operator's: {rows:?}"
    );
    let operator = rows
        .iter()
        .find(|row| row.0 == "the-operator")
        .expect("kept");
    assert_eq!(operator.1, None, "the account in use is linked to nobody");

    // A different identity, whose address the provider says it verified.
    idp.set_userinfo(json!({
        "sub": "provider-subject-2",
        "email": "operator@example.test",
        "email_verified": true
    }));
    assert_eq!(sign_in(&base, "/").status().as_u16(), 302);
    let rows = users(&s);
    let operator = rows
        .iter()
        .find(|row| row.0 == "the-operator")
        .expect("kept");
    assert_eq!(operator.1.as_deref(), Some("provider-subject-2"));
}

/// An address the provider itself says it has not verified is not written to
/// a row at all, where it would sit in the way of whoever really owns it.
#[test]
fn an_unverified_address_is_not_recorded() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "somebody-elses@example.test",
        "email_verified": false,
        "role": "operator"
    }));
    let s = generic_suite("sso_unverified_address", &idp, &[]);
    assert_eq!(sign_in(&s.base_url(), "/").status().as_u16(), 302);
    assert_eq!(users(&s)[0].2, None);
}

/// Google: fixed claims, no role of its own, and an address it has not
/// verified is not an identity.
#[test]
fn google_signs_in_a_verified_address_and_refuses_an_unverified_one() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    let s = suite(
        "sso_google",
        &[
            ("DONAT_SSO_GOOGLE_CLIENT_ID", "google-client"),
            ("DONAT_SSO_GOOGLE_CLIENT_SECRET", "google-secret"),
            (
                "DONAT_SSO_GOOGLE_AUTHORIZATION_ENDPOINT",
                &idp.authorization_endpoint(),
            ),
            ("DONAT_SSO_GOOGLE_TOKEN_ENDPOINT", &idp.token_endpoint()),
            (
                "DONAT_SSO_GOOGLE_USERINFO_ENDPOINT",
                &idp.userinfo_endpoint(),
            ),
            ("DONAT_SSO_DEFAULT_ROLE", "operator"),
        ],
    );
    let base = s.base_url();

    idp.set_userinfo(json!({
        "sub": "google-subject-1",
        "email": "ada@example.test",
        "email_verified": false,
        "name": "Ada Lovelace"
    }));
    assert_refused(&sign_in(&base, "/"), "email_not_verified");
    assert!(users(&s).is_empty());

    idp.set_userinfo(json!({
        "sub": "google-subject-1",
        "email": "ada@example.test",
        "email_verified": true,
        "name": "Ada Lovelace",
        // Google names no role; a claim that looks like one is not read.
        "role": "auditor"
    }));
    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    assert_eq!(
        users(&s),
        vec![(
            "google-subject-1".to_string(),
            Some("google-subject-1".to_string()),
            Some("ada@example.test".to_string()),
            Some("Ada Lovelace".to_string()),
            Some("operator".to_string()),
        )]
    );
    // Google's credentials travel in the body.
    let exchange = idp.exchanges().pop().expect("the code was exchanged");
    assert_eq!(
        exchange.form.get("client_id").map(String::as_str),
        Some("google-client")
    );
    assert_eq!(
        exchange.form.get("client_secret").map(String::as_str),
        Some("google-secret")
    );
    assert!(answered(&base, &session_of(&callback)));
}

fn microsoft_env(idp: &idp_stub::IdpStub) -> Vec<(&'static str, String)> {
    vec![
        ("DONAT_SSO_MICROSOFT_CLIENT_ID", "ms-client".to_string()),
        ("DONAT_SSO_MICROSOFT_CLIENT_SECRET", "ms-secret".to_string()),
        (
            "DONAT_SSO_MICROSOFT_AUTHORIZATION_ENDPOINT",
            idp.authorization_endpoint(),
        ),
        ("DONAT_SSO_MICROSOFT_TOKEN_ENDPOINT", idp.token_endpoint()),
        (
            "DONAT_SSO_MICROSOFT_USERINFO_ENDPOINT",
            idp.userinfo_endpoint(),
        ),
        ("DONAT_SSO_MICROSOFT_GRAPH_ENDPOINT", idp.graph_endpoint()),
    ]
}

/// Microsoft: the profile is the directory's, the identifier its object id,
/// and the role an application role carried in the id token.
#[test]
fn microsoft_reads_the_directory_profile_and_the_app_roles() {
    let idp = idp_stub::spawn_with_id_token(
        PROVIDER_KEY,
        provider_tokens(),
        claims(json!({ "sub": "pairwise-subject", "roles": ["unknown-app-role", "operator"] })),
    );
    idp.set_userinfo(json!({
        "id": "0b5c2f0e-object-id",
        "userPrincipalName": "Ada@Corp.Example",
        "displayName": "Ada Lovelace",
        "givenName": "Ada",
        "surname": "Lovelace"
    }));
    let env = microsoft_env(&idp);
    let borrowed: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let s = suite("sso_microsoft", &borrowed);
    let base = s.base_url();

    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    assert_eq!(
        users(&s),
        vec![(
            "0b5c2f0e-object-id".to_string(),
            Some("0b5c2f0e-object-id".to_string()),
            Some("ada@corp.example".to_string()),
            Some("Ada Lovelace".to_string()),
            Some("operator".to_string()),
        )]
    );
    assert!(answered(&base, &session_of(&callback)));
}

/// Microsoft's groups are asked of the directory, across every page it has,
/// and mapped like any provider's. A directory that cannot be read is not "no
/// groups": the sign-in is refused rather than decided on a guess.
#[test]
fn microsoft_groups_come_from_the_directory_or_the_sign_in_is_refused() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "id": "0b5c2f0e-object-id",
        "mail": "ada@corp.example"
    }));
    let mapping = json!({
        "group_claim": "groups",
        "roles": { "operator": ["group-on-the-second-page"] }
    })
    .to_string();
    let mut env = microsoft_env(&idp);
    env.push(("DONAT_SSO_ROLE_MAPPINGS", mapping));
    let borrowed: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let s = suite("sso_microsoft_groups", &borrowed);
    let base = s.base_url();

    // The directory answers 500 until a suite gives it pages.
    assert_refused(&sign_in(&base, "/"), "provider_unavailable");
    assert!(users(&s).is_empty());

    idp.set_group_pages(vec![
        vec!["group-a", "group-b"],
        vec!["group-on-the-second-page"],
    ]);
    let callback = sign_in(&base, "/");
    assert_eq!(callback.status().as_u16(), 302);
    let rows = users(&s);
    assert_eq!(rows[0].4.as_deref(), Some("operator"));
    assert_eq!(
        rows[0].2.as_deref(),
        Some("ada@corp.example"),
        "the address falls back to `mail`"
    );
}

/// With several providers, a sign-in names the one it wants; the login page
/// learns which there are from `/auth/providers`.
#[test]
fn several_providers_are_offered_and_one_is_chosen() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "email_verified": true,
        "role": "operator"
    }));
    let mut env = generic(&idp, &[("DONAT_SSO_GENERIC_DISPLAY_NAME", "Okta")]);
    env.extend([
        ("DONAT_SSO_GOOGLE_CLIENT_ID", "google-client".to_string()),
        (
            "DONAT_SSO_GOOGLE_CLIENT_SECRET",
            "google-secret".to_string(),
        ),
        (
            "DONAT_SSO_GOOGLE_AUTHORIZATION_ENDPOINT",
            idp.authorization_endpoint(),
        ),
        ("DONAT_SSO_GOOGLE_TOKEN_ENDPOINT", idp.token_endpoint()),
        (
            "DONAT_SSO_GOOGLE_USERINFO_ENDPOINT",
            idp.userinfo_endpoint(),
        ),
    ]);
    let borrowed: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let s = suite("sso_several", &borrowed);
    let base = s.base_url();

    let offered = client()
        .get(format!("{base}/auth/providers"))
        .send()
        .expect("providers respond")
        .json::<Json>()
        .expect("JSON");
    assert_eq!(
        offered,
        json!({
            "password": false,
            "signup": false,
            "recovery": false,
            "password_min_length": null,
            "sso": [
                { "id": "google", "name": "Google" },
                { "id": "generic", "name": "Okta" }
            ]
        })
    );

    // Which one is not the engine's to guess.
    let unnamed = client()
        .get(format!("{base}/sso/login"))
        .send()
        .expect("login responds");
    assert_eq!(unnamed.status().as_u16(), 400);
    let unknown = client()
        .get(format!("{base}/sso/login?provider=facebook"))
        .send()
        .expect("login responds");
    assert_eq!(unknown.status().as_u16(), 400);

    let callback = sign_in_with(&base, Some("generic"), "/");
    assert_eq!(callback.status().as_u16(), 302);
    // The generic provider authenticates in the header; had the run been
    // exchanged as Google's, the secret would be in the body.
    let exchange = idp.exchanges().pop().expect("the code was exchanged");
    assert!(exchange.authorization.is_some());
    assert!(!exchange.form.contains_key("client_secret"));

    // The same identifier arriving from the other provider is another
    // person: an identity is a provider and an id, not an id alone. They get
    // a row of their own, under a name of its own, and the first row's link
    // is untouched.
    let callback = sign_in_with(&base, Some("google"), "/");
    assert_refused(&callback, "no_role");
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "grace@example.test",
        "email_verified": true
    }));
    let before = users(&s);
    assert_eq!(
        before.len(),
        1,
        "a refused sign-in wrote nothing: {before:?}"
    );
    database(&s)
        .batch_execute(
            "insert into donat.auth_user (user_id, user_email, user_role) \
             values ('invited-grace', 'grace@example.test', 'operator')",
        )
        .expect("inviting the second person");
    assert_eq!(
        sign_in_with(&base, Some("google"), "/").status().as_u16(),
        302
    );
    let providers: Vec<(String, Option<String>, Option<String>)> = database(&s)
        .query(
            "select user_id, sso_provider, sso_user_id from donat.auth_user order by user_id",
            &[],
        )
        .expect("reading the links")
        .into_iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    assert_eq!(
        providers,
        vec![
            (
                "invited-grace".to_string(),
                Some("google".to_string()),
                Some("provider-subject-1".to_string())
            ),
            (
                "provider-subject-1".to_string(),
                Some("generic".to_string()),
                Some("provider-subject-1".to_string())
            ),
        ],
        "one identifier, two providers, two people"
    );
}

/// A single sign-on leaves a row naming whose account and which provider
/// vouched for them; a refused one is the provider's business and leaves
/// none.
#[test]
fn the_journal_records_a_single_sign_on_and_its_provider() {
    let idp = idp_stub::spawn(PROVIDER_KEY, provider_tokens());
    idp.set_userinfo(json!({
        "sub": "provider-subject-1",
        "email": "ada@example.test",
        "role": "operator"
    }));
    let s = generic_suite("sso_journal", &idp, &[]);
    let base = s.base_url();
    assert_eq!(sign_in(&base, "/").status().as_u16(), 302);
    let signed_in = donat_conformance::journal::journaled(s.db_url(), "sign_in_sso", 1);
    assert_eq!(signed_in[0]["user_id"], json!("provider-subject-1"));
    assert_eq!(signed_in[0]["detail"], json!({ "provider": "generic" }));
    assert!(signed_in[0]["address"].is_string(), "{}", signed_in[0]);
}
