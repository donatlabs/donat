//! The session this engine issues for a user it signed in.
//!
//! A short-lived HS256 JWT. It names this deployment as its issuer, the user
//! row as its subject, and carries exactly one role — the one the sign-in
//! resolved — in the claims namespace every other token's session variables
//! are read from. Its signature is verified by [`crate::jwt`], configured by
//! [`super::AuthConfig::verifier`], like any other token's.
//!
//! What is particular to a session the engine issued is that the engine also
//! holds the row it was issued for, so it can be ended before it expires:
//! [`still_stands`] compares what the session says with what the row says
//! now.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value as Json, json};

use super::config::AuthConfig;
use super::users::{Standing, User};

/// The claim session variables live under. The same namespace
/// [`crate::jwt`] reads by default, so the verifier needs no mapping.
const CLAIMS_NAMESPACE: &str = "https://donat.io/jwt/claims";

/// The claims of a session for `user` under `role`, issued at `issued_at`.
///
/// `tenancy_variable` is the session variable a deployment's `tenancy.yaml`
/// scopes on; the row's tenant is carried under it when the row has one. A
/// deployment without tenancy passes `None` and the session says nothing
/// about tenants.
pub fn claims(
    config: &AuthConfig,
    user: &User,
    role: &str,
    tenancy_variable: Option<&str>,
    issued_at: u64,
) -> Json {
    claims_for(config, user, role, tenancy_variable, issued_at, None, false)
}

/// The claim that says a session was handed to an application.
///
/// A session a person signed in for and one an application was handed are
/// the same session for every permission — that is the point of them — and
/// differ in exactly one respect: the things only the person may do. Allowing
/// another application, and ending every session of the account, take a
/// session that does not carry this claim. Without it, the token an
/// application holds would do as well as the person's browser the moment it
/// was sent as a cookie.
const CLIENT_CLAIM: &str = "client_id";

/// The claim naming the connection a session handed to an application belongs
/// to: one approval, and every token issued under it. Ending the connection —
/// the application handing its token back, or the person ending it from their
/// account — ends the sessions that carry it on the next request, not when
/// they would have expired.
const GRANT_CLAIM: &str = "grant_id";

/// The claim that says a session may do nothing but change its password.
///
/// Issued at a password sign-in whose password somebody else knows — an
/// operator set it, or it was found in a breach. Such a session is refused
/// like an ended one everywhere except the routes that let the person see who
/// they are and choose a new password ([`super::resolve_for_password_change`]).
/// A single sign-on, and a session handed to an application, never carry it.
const PASSWORD_CHANGE_CLAIM: &str = "password_change";

/// The claim naming the access key a session is: a row in `donat.auth_key`.
///
/// A key is a session for a program that acts without a browser — a script,
/// CI, an agent running unattended. For every permission it is the person's
/// session, as an application's is; and like an application's, it is not the
/// person at their browser: the routes only a person may use take a session
/// without this claim. It also ties the session to its row, so revoking the
/// key, or the key expiring, ends it on the next request.
const KEY_CLAIM: &str = "key_id";

/// An access key's session: which row it is, and when it expires.
#[derive(Debug, Clone, Copy)]
pub struct Key<'a> {
    pub id: &'a str,
    /// Unix seconds: the token's `exp`, equal to the row's `expires_at`.
    pub expires_at: u64,
}

/// A session handed to an application: which one, under which connection, and
/// for how long.
#[derive(Debug, Clone, Copy)]
pub struct Application<'a> {
    pub client: &'a str,
    pub grant: &'a str,
    /// Seconds. Shorter than a browser's day by default: an application renews
    /// with its refresh token, and a token copied out of one is worth an hour.
    pub lifetime: u64,
}

/// [`claims`], for a session handed to an application when there is one, and
/// restricted to changing its password when `password_change` says so.
pub fn claims_for(
    config: &AuthConfig,
    user: &User,
    role: &str,
    tenancy_variable: Option<&str>,
    issued_at: u64,
    application: Option<&Application<'_>>,
    password_change: bool,
) -> Json {
    let mut variables = json!({
        // One role, so there is nothing to select between and nothing a
        // header could pick that the sign-in did not resolve.
        "x-donat-allowed-roles": [role],
        "x-donat-default-role": role,
        "x-donat-user-id": user.user_id,
    });
    let mut claims = json!({
        "iss": config.public_url,
        "sub": user.user_id,
        "iat": issued_at,
        "exp": issued_at + application.map_or(config.session_seconds, |app| app.lifetime),
    });
    if let Some(tenant) = &user.tenant_id {
        // Said twice: once where permissions read it, and once under a fixed
        // name the liveness check can compare without knowing what a
        // deployment called its variable.
        claims["tenant"] = json!(tenant);
        if let Some(variable) = tenancy_variable {
            variables[variable.to_ascii_lowercase()] = json!(tenant);
        }
    }
    if let Some(email) = &user.user_email {
        claims["email"] = json!(email);
    }
    if let Some(application) = application {
        claims[CLIENT_CLAIM] = json!(application.client);
        claims[GRANT_CLAIM] = json!(application.grant);
    } else if password_change {
        claims[PASSWORD_CHANGE_CLAIM] = json!(true);
    }
    claims[CLAIMS_NAMESPACE] = variables;
    claims
}

/// Sign a session for `user` under `role`.
pub fn mint(
    config: &AuthConfig,
    user: &User,
    role: &str,
    tenancy_variable: Option<&str>,
    issued_at: u64,
) -> String {
    mint_for(config, user, role, tenancy_variable, issued_at, None, false)
}

/// Sign a session for `user` under `role`, handed to an application when
/// there is one, and restricted to changing its password when
/// `password_change` says so.
pub fn mint_for(
    config: &AuthConfig,
    user: &User,
    role: &str,
    tenancy_variable: Option<&str>,
    issued_at: u64,
    application: Option<&Application<'_>>,
    password_change: bool,
) -> String {
    sign(
        config,
        &claims_for(
            config,
            user,
            role,
            tenancy_variable,
            issued_at,
            application,
            password_change,
        ),
    )
}

/// The claims of an access key's session for `user` under `role`: a session
/// like any other, expiring when the key's row does and naming that row.
pub fn key_claims(
    config: &AuthConfig,
    user: &User,
    role: &str,
    tenancy_variable: Option<&str>,
    issued_at: u64,
    key: &Key<'_>,
) -> Json {
    let mut claims = claims(config, user, role, tenancy_variable, issued_at);
    claims["exp"] = json!(key.expires_at);
    claims[KEY_CLAIM] = json!(key.id);
    claims
}

/// Sign an access key's session for `user` under `role`.
pub fn mint_key(
    config: &AuthConfig,
    user: &User,
    role: &str,
    tenancy_variable: Option<&str>,
    issued_at: u64,
    key: &Key<'_>,
) -> String {
    sign(
        config,
        &key_claims(config, user, role, tenancy_variable, issued_at, key),
    )
}

fn sign(config: &AuthConfig, claims: &Json) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        claims,
        &jsonwebtoken::EncodingKey::from_secret(config.session_key()),
    )
    .expect("an HS256 token over a JSON object always encodes")
}

/// The payload of a JWT, read **without checking its signature**.
///
/// For two uses only. A token that arrived directly from a provider's token
/// endpoint over a connection this engine opened, where the transport already
/// says who sent it. And deciding *which verifier* a request's token goes to
/// ([`issued_here`]) — after which it is verified, and nothing read here is
/// believed until it has been.
pub fn unverified_claims(token: &str) -> Option<Json> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    match serde_json::from_slice::<Json>(&bytes).ok()? {
        Json::Object(claims) if !claims.is_empty() => Some(Json::Object(claims)),
        _ => None,
    }
}

/// Whether `token` claims to have been issued by this deployment.
///
/// A routing decision, not a trust decision: a token that says so is handed
/// to this engine's own verifier, which refuses it unless this engine's key
/// signed it. Saying so falsely gets a token refused, not accepted.
pub fn issued_here(config: &AuthConfig, token: &str) -> bool {
    unverified_claims(token)
        .and_then(|claims| claims.get("iss").and_then(Json::as_str).map(str::to_string))
        .is_some_and(|issuer| issuer == config.public_url)
}

/// What a verified session says about the row it was issued for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issued {
    pub user_id: String,
    pub role: String,
    pub tenant: Option<String>,
    pub issued_at: i64,
    /// The application this session was handed to, or `None` for one a
    /// person signed in for themselves.
    pub client: Option<String>,
    /// The connection an application's session belongs to.
    pub grant: Option<String>,
    /// The access key this session is, or `None` for any other session.
    pub key: Option<String>,
    /// The session may do nothing but change its password.
    pub password_change: bool,
}

impl Issued {
    /// Read from the payload of a token **whose signature was already
    /// verified**, and the role that verification resolved.
    pub fn from_verified(token: &str, role: &str) -> Option<Self> {
        let claims = unverified_claims(token)?;
        Some(Issued {
            user_id: claims.get("sub")?.as_str()?.to_string(),
            role: role.to_string(),
            tenant: claims
                .get("tenant")
                .and_then(Json::as_str)
                .map(str::to_string),
            issued_at: claims.get("iat")?.as_i64()?,
            // Present in any form, it is an application's: a claim that is
            // there and unreadable is not read as absent.
            client: claims.get(CLIENT_CLAIM).map(text_of),
            grant: claims.get(GRANT_CLAIM).map(text_of),
            // The same for a key: present in any form, the session is one.
            key: claims.get(KEY_CLAIM).map(text_of),
            // Present in any form but `false`, the session is restricted: a
            // claim that is there and unreadable is not read as absent.
            password_change: claims
                .get(PASSWORD_CHANGE_CLAIM)
                .is_some_and(|value| value != &Json::Bool(false)),
        })
    }
}

/// A claim as text, whatever shape it arrived in: a claim that is there and
/// unreadable is not read as absent.
fn text_of(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Whether a session still describes its row.
///
/// The row must exist and not be blocked; it must still hold the role and the
/// tenant the session was issued for — a session is not a way to keep a role
/// somebody took away; and the session must not predate the moment the row's
/// sessions were last ended.
pub fn still_stands(issued: &Issued, standing: Option<&Standing>) -> bool {
    let Some(standing) = standing else {
        return false;
    };
    !standing.blocked
        && standing.user_role.as_deref() == Some(issued.role.as_str())
        && standing.tenant_id == issued.tenant
        && issued.issued_at >= standing.sessions_valid_after
}

/// Whether a verified session has a shape this engine issues.
///
/// A session handed to an application names both the application and the
/// connection it was handed under, and is checked against that connection on
/// every request. One that names an application and no connection — the shape
/// sessions had before connections were rows — has nothing to be checked
/// against and is not honoured; nor is a connection without its application,
/// or an access key that also claims to be an application's.
pub fn well_formed(issued: &Issued) -> bool {
    issued.client.is_some() == issued.grant.is_some()
        && !(issued.key.is_some() && issued.client.is_some())
}

/// What this replica recently learned about one kind of row — a person's
/// standing, whether a connection or an access key still stands — keyed by
/// the id the session carries. Reused for [`STANDING_TTL`], and dropped at
/// once for a row this replica changed itself.
///
/// Forgetting has to win over a lookup that was already under way when it
/// happened: such a lookup read the row before the change, and storing its
/// answer afterwards would bring back, for another [`STANDING_TTL`], exactly
/// what was just ended. So each id remembers when it was last forgotten, and
/// an answer is stored only if its lookup began after that
/// ([`Recent::remember`] takes the moment the lookup began).
pub struct Recent<T> {
    inner: Mutex<RecentInner<T>>,
}

struct RecentInner<T> {
    answers: HashMap<String, (Instant, T)>,
    forgotten: HashMap<String, Instant>,
}

impl<T> Default for Recent<T> {
    fn default() -> Self {
        Recent {
            inner: Mutex::new(RecentInner {
                answers: HashMap::new(),
                forgotten: HashMap::new(),
            }),
        }
    }
}

impl<T: Clone> Recent<T> {
    /// A recent answer for `id`, if there is one.
    pub fn recent(&self, id: &str) -> Option<T> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .answers
            .get(id)
            .filter(|(at, _)| at.elapsed() < STANDING_TTL)
            .map(|(_, answer)| answer.clone())
    }

    /// Remember `answer` for `id`, as read by a lookup that began at
    /// `asked_at` — unless `id` was forgotten since then.
    pub fn remember(&self, id: &str, answer: T, asked_at: Instant) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .forgotten
            .get(id)
            .is_some_and(|forgotten_at| *forgotten_at >= asked_at)
        {
            return;
        }
        if inner.answers.len() >= STANDING_CAPACITY {
            inner.answers.clear();
        }
        inner
            .answers
            .insert(id.to_string(), (Instant::now(), answer));
    }

    /// Drop what is remembered about `id`: this replica just changed the row,
    /// and the next request — and no lookup already under way — decides.
    pub fn forget(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.answers.remove(id);
        if inner.forgotten.len() >= STANDING_CAPACITY {
            // Only a lookup slower than this would be let through again.
            inner.forgotten.retain(|_, at| at.elapsed() < FORGOTTEN_TTL);
            if inner.forgotten.len() >= STANDING_CAPACITY {
                inner.forgotten.clear();
            }
        }
        inner.forgotten.insert(id.to_string(), Instant::now());
    }
}

/// Recent answers to "what does this user's row say".
pub type Standings = Recent<Option<Standing>>;

/// Recent answers to "does this connection — or this access key — still
/// stand".
pub type Grants = Recent<bool>;

/// How long one answer about a row is reused.
///
/// The price of not asking the database on every request is that a block or
/// a role change takes this long to bite, per replica.
const STANDING_TTL: Duration = Duration::from_secs(5);
/// Past this many remembered rows the cache is emptied rather than grown.
const STANDING_CAPACITY: usize = 20_000;
/// How long a forgotten id is held against lookups that began before it was
/// forgotten, once the list of them is full. Far longer than any lookup takes.
const FORGOTTEN_TTL: Duration = Duration::from_secs(60);

#[cfg(test)]
mod tests {
    use super::super::config::test_config;
    use super::*;
    use crate::jwt::JwtConfig;

    fn config(public_url: &str, key: &str) -> AuthConfig {
        test_config(&[
            ("DONAT_AUTH_PUBLIC_URL", public_url),
            ("DONAT_AUTH_SESSION_KEY", key),
            ("DONAT_AUTH_SESSION_DURATION", "1h"),
        ])
    }

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const URL: &str = "https://app.example.com";

    fn user() -> User {
        User {
            user_id: "user-1".to_string(),
            sso_user_id: Some("subject-1".to_string()),
            user_email: Some("ada@example.test".to_string()),
            user_alias: None,
            user_role: Some("operator".to_string()),
            tenant_id: None,
            blocked: false,
            sessions_valid_from: 1,
            sso_role: None,
            password_must_change: false,
            breach_recheck_due: true,
        }
    }

    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_secs()
    }

    #[test]
    fn a_session_names_the_deployment_the_user_and_exactly_one_role() {
        assert_eq!(
            claims(&config(URL, KEY), &user(), "operator", None, 1_000),
            json!({
                "iss": "https://app.example.com",
                "sub": "user-1",
                "iat": 1_000,
                "exp": 4_600,
                "email": "ada@example.test",
                "https://donat.io/jwt/claims": {
                    "x-donat-allowed-roles": ["operator"],
                    "x-donat-default-role": "operator",
                    "x-donat-user-id": "user-1",
                },
            })
        );
    }

    #[test]
    fn a_tenant_is_carried_under_the_variable_the_deployment_scopes_on() {
        let mut tenanted = user();
        tenanted.tenant_id = Some("store-7".to_string());
        let with = claims(
            &config(URL, KEY),
            &tenanted,
            "operator",
            Some("X-Donat-Tenant-Id"),
            1_000,
        );
        assert_eq!(with["tenant"], json!("store-7"));
        assert_eq!(
            with["https://donat.io/jwt/claims"]["x-donat-tenant-id"],
            json!("store-7")
        );
        // A deployment without tenancy has no variable to carry it under, and
        // a user without a tenant has nothing to carry.
        let no_variable = claims(&config(URL, KEY), &tenanted, "operator", None, 1_000);
        assert_eq!(
            no_variable["https://donat.io/jwt/claims"]
                .as_object()
                .expect("variables")
                .len(),
            3
        );
        let no_tenant = claims(
            &config(URL, KEY),
            &user(),
            "operator",
            Some("x-donat-tenant-id"),
            1_000,
        );
        assert!(no_tenant.get("tenant").is_none());
        assert!(
            no_tenant["https://donat.io/jwt/claims"]
                .get("x-donat-tenant-id")
                .is_none()
        );
    }

    /// The property the whole design rests on: what this module signs, the
    /// ordinary token verifier accepts — under the role that was signed and
    /// under no other.
    #[test]
    fn the_ordinary_verifier_accepts_a_minted_session_under_its_role_only() {
        let config = config(URL, KEY);
        let verifier = JwtConfig::from_env_value(&config.verifier()).expect("a usable verifier");
        let mut tenanted = user();
        tenanted.tenant_id = Some("store-7".to_string());
        let token = mint(
            &config,
            &tenanted,
            "operator",
            Some("x-donat-tenant-id"),
            now(),
        );

        let session = verifier.session(&token, None, false).expect("verifies");
        assert_eq!(session.role, "operator");
        assert_eq!(
            session.vars.get("x-donat-user-id").map(String::as_str),
            Some("user-1")
        );
        assert_eq!(
            session.vars.get("x-donat-tenant-id").map(String::as_str),
            Some("store-7")
        );
        assert!(
            verifier.session(&token, Some("auditor"), false).is_err(),
            "a role the session was not issued for cannot be selected"
        );
    }

    #[test]
    fn a_session_signed_with_another_key_or_for_another_deployment_is_refused() {
        let ours = config(URL, KEY);
        let verifier = JwtConfig::from_env_value(&ours.verifier()).expect("a usable verifier");

        let other_key = config(URL, "ffffffffffffffffffffffffffffffff");
        assert!(
            verifier
                .session(
                    &mint(&other_key, &user(), "operator", None, now()),
                    None,
                    false
                )
                .is_err()
        );
        let other_deployment = config("https://other.example.com", KEY);
        assert!(
            verifier
                .session(
                    &mint(&other_deployment, &user(), "operator", None, now()),
                    None,
                    false
                )
                .is_err(),
            "the issuer is checked, so a shared key does not make two deployments one"
        );
    }

    #[test]
    fn an_expired_session_is_refused() {
        let config = config(URL, KEY);
        let verifier = JwtConfig::from_env_value(&config.verifier()).expect("a usable verifier");
        // Issued two hours ago with a one-hour lifetime.
        let token = mint(&config, &user(), "operator", None, now() - 7_200);
        assert!(verifier.session(&token, None, false).is_err());
    }

    #[test]
    fn a_payload_is_read_from_a_token_and_nothing_else() {
        let token = mint(&config(URL, KEY), &user(), "operator", None, 1_000);
        assert_eq!(
            unverified_claims(&token).expect("a payload")["sub"],
            json!("user-1")
        );
        for not_a_token in ["", "opaque-access-token", "a.b.c", "a.e30.c", "a.W10.c"] {
            assert_eq!(unverified_claims(not_a_token), None, "{not_a_token:?}");
        }
    }

    #[test]
    fn a_token_is_routed_here_only_when_it_names_this_deployment() {
        let ours = config(URL, KEY);
        assert!(issued_here(
            &ours,
            &mint(&ours, &user(), "operator", None, 1_000)
        ));
        let elsewhere = config("https://other.example.com", KEY);
        assert!(!issued_here(
            &ours,
            &mint(&elsewhere, &user(), "operator", None, 1_000)
        ));
        assert!(!issued_here(&ours, "opaque-token"));
        assert!(!issued_here(&ours, ""));
    }

    fn issued(role: &str, tenant: Option<&str>, at: i64) -> Issued {
        Issued {
            user_id: "user-1".to_string(),
            role: role.to_string(),
            tenant: tenant.map(str::to_string),
            issued_at: at,
            client: None,
            grant: None,
            key: None,
            password_change: false,
        }
    }

    /// An access key is a session like any other — the ordinary verifier
    /// takes it under its one role — that expires when its row does and
    /// names that row. It is not an application's session.
    #[test]
    fn an_access_key_is_a_session_that_names_its_row_and_expires_with_it() {
        let ours = config(URL, KEY);
        let verifier = JwtConfig::from_env_value(&ours.verifier()).expect("a usable verifier");
        let issued_at = now();
        let expires_at = issued_at + 30 * 86_400;
        let token = mint_key(
            &ours,
            &user(),
            "operator",
            None,
            issued_at,
            &Key {
                id: "4b3f0c7e-1f7a-4f0e-9a51-0c6d1f3d7a22",
                expires_at,
            },
        );
        let payload = unverified_claims(&token).expect("claims");
        assert_eq!(payload["exp"].as_u64(), Some(expires_at));
        assert_eq!(payload["iat"].as_u64(), Some(issued_at));
        assert_eq!(payload["iss"], json!(URL));
        assert!(payload.get("client_id").is_none());
        assert!(payload.get("grant_id").is_none());
        assert!(payload.get("password_change").is_none());
        assert_eq!(
            verifier
                .session(&token, None, false)
                .expect("a verified session")
                .role,
            "operator"
        );
        let read = Issued::from_verified(&token, "operator").expect("a session");
        assert_eq!(
            read.key.as_deref(),
            Some("4b3f0c7e-1f7a-4f0e-9a51-0c6d1f3d7a22")
        );
        assert_eq!(read.client, None);
        assert_eq!(read.issued_at, i64::try_from(issued_at).expect("a time"));

        // Any other session names no key.
        let own = mint(&ours, &user(), "operator", None, now());
        assert_eq!(
            Issued::from_verified(&own, "operator")
                .expect("a session")
                .key,
            None
        );

        // A claim that is there in a shape nobody expected is still there.
        let mut odd = claims(&ours, &user(), "operator", None, now());
        odd["key_id"] = json!({ "id": 7 });
        let odd = sign(&ours, &odd);
        assert!(
            Issued::from_verified(&odd, "operator")
                .expect("a session")
                .key
                .is_some()
        );
        let mut null = claims(&ours, &user(), "operator", None, now());
        null["key_id"] = Json::Null;
        let null = sign(&ours, &null);
        assert!(
            Issued::from_verified(&null, "operator")
                .expect("a session")
                .key
                .is_some(),
            "a null key claim is not read as no key"
        );

        // Signed with another key, or for another deployment, it is refused
        // like any session.
        let other = config("https://other.example.com", KEY);
        let elsewhere = mint_key(
            &other,
            &user(),
            "operator",
            None,
            issued_at,
            &Key {
                id: "4b3f0c7e-1f7a-4f0e-9a51-0c6d1f3d7a22",
                expires_at,
            },
        );
        assert!(verifier.session(&elsewhere, None, false).is_err());
        // And past its expiry, refused by the verifier itself.
        let expired = mint_key(
            &ours,
            &user(),
            "operator",
            None,
            now() - 7_200,
            &Key {
                id: "4b3f0c7e-1f7a-4f0e-9a51-0c6d1f3d7a22",
                expires_at: now() - 3_600,
            },
        );
        assert!(verifier.session(&expired, None, false).is_err());
    }

    /// A session handed to an application says so, in a claim this engine
    /// signed — and one a person signed in for does not. It is the only
    /// difference between them, and it is what the routes only a person may
    /// use read: the same token sent as a cookie is still the application's.
    #[test]
    fn a_session_handed_to_an_application_says_whose_it_is() {
        let config = config(URL, KEY);
        let verifier = JwtConfig::from_env_value(&config.verifier()).expect("a usable verifier");

        let theirs = mint(&config, &user(), "operator", None, now());
        let own = Issued::from_verified(&theirs, "operator").expect("a session");
        assert_eq!(own.client, None);

        let issued_at = now();
        let handed = mint_for(
            &config,
            &user(),
            "operator",
            None,
            issued_at,
            Some(&Application {
                client: "0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11",
                grant: "6f1d2b6e-0c4e-4a51-9b9b-0b6f0c1e2d3a",
                lifetime: 600,
            }),
            false,
        );
        let application = Issued::from_verified(&handed, "operator").expect("a session");
        assert_eq!(
            application.client.as_deref(),
            Some("0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11")
        );
        assert_eq!(
            application.grant.as_deref(),
            Some("6f1d2b6e-0c4e-4a51-9b9b-0b6f0c1e2d3a")
        );
        assert_eq!(own.grant, None);
        // It lives as long as an application's session does, not a browser's.
        assert_eq!(
            unverified_claims(&handed).expect("claims")["exp"].as_u64(),
            Some(issued_at + 600)
        );
        // Otherwise the same session: the same person, the same role, and the
        // ordinary verifier takes it.
        assert_eq!(application.user_id, own.user_id);
        assert_eq!(
            verifier
                .session(&handed, None, false)
                .expect("a verified session")
                .role,
            "operator"
        );

        // A claim that is there in a shape nobody expected is still there.
        let mut odd = claims(&config, &user(), "operator", None, now());
        odd["client_id"] = serde_json::json!(7);
        let odd = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &odd,
            &jsonwebtoken::EncodingKey::from_secret(config.session_key()),
        )
        .expect("a token");
        assert!(
            Issued::from_verified(&odd, "operator")
                .expect("a session")
                .client
                .is_some()
        );
    }

    /// A session restricted to changing its password says so in a claim
    /// this engine signed, and the ordinary verifier still takes it — it is
    /// the liveness check that refuses it wherever it may not be used.
    #[test]
    fn a_session_restricted_to_changing_its_password_says_so() {
        let config = config(URL, KEY);
        let verifier = JwtConfig::from_env_value(&config.verifier()).expect("a usable verifier");
        let restricted = mint_for(&config, &user(), "operator", None, now(), None, true);
        assert_eq!(
            unverified_claims(&restricted).expect("claims")["password_change"],
            json!(true)
        );
        assert!(
            Issued::from_verified(&restricted, "operator")
                .expect("a session")
                .password_change
        );
        assert!(verifier.session(&restricted, None, false).is_ok());
        let full = mint(&config, &user(), "operator", None, now());
        assert!(
            unverified_claims(&full)
                .expect("claims")
                .get("password_change")
                .is_none()
        );
        assert!(
            !Issued::from_verified(&full, "operator")
                .expect("a session")
                .password_change
        );
        // An application's session is never restricted this way: it is
        // issued only through a sign-in that already was not.
        let handed = mint_for(
            &config,
            &user(),
            "operator",
            None,
            now(),
            Some(&Application {
                client: "client",
                grant: "grant",
                lifetime: 600,
            }),
            true,
        );
        assert!(
            unverified_claims(&handed)
                .expect("claims")
                .get("password_change")
                .is_none()
        );
        // A claim in a shape nobody expected still restricts.
        let mut odd = claims(&config, &user(), "operator", None, now());
        odd["password_change"] = json!("yes");
        let odd = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &odd,
            &jsonwebtoken::EncodingKey::from_secret(config.session_key()),
        )
        .expect("a token");
        assert!(
            Issued::from_verified(&odd, "operator")
                .expect("a session")
                .password_change
        );
    }

    fn standing(role: Option<&str>) -> Standing {
        Standing {
            user_role: role.map(str::to_string),
            tenant_id: None,
            blocked: false,
            sessions_valid_after: 0,
        }
    }

    #[test]
    fn what_a_verified_session_says_is_read_back_from_it() {
        let mut tenanted = user();
        tenanted.tenant_id = Some("store-7".to_string());
        let token = mint(&config(URL, KEY), &tenanted, "operator", None, 1_000);
        assert_eq!(
            Issued::from_verified(&token, "operator"),
            Some(issued("operator", Some("store-7"), 1_000))
        );
        assert_eq!(Issued::from_verified("not-a-token", "operator"), None);
    }

    #[test]
    fn a_session_stands_while_its_row_still_says_what_it_says() {
        let session = issued("operator", None, 1_000);
        assert!(still_stands(&session, Some(&standing(Some("operator")))));

        assert!(!still_stands(&session, None), "the row is gone");
        assert!(
            !still_stands(&session, Some(&standing(Some("auditor")))),
            "the role was changed"
        );
        assert!(
            !still_stands(&session, Some(&standing(None))),
            "the role was taken away"
        );
        let blocked = Standing {
            blocked: true,
            ..standing(Some("operator"))
        };
        assert!(!still_stands(&session, Some(&blocked)));
        let moved = Standing {
            tenant_id: Some("store-9".to_string()),
            ..standing(Some("operator"))
        };
        assert!(!still_stands(&session, Some(&moved)), "the tenant changed");
        let ended = Standing {
            sessions_valid_after: 1_001,
            ..standing(Some("operator"))
        };
        assert!(
            !still_stands(&session, Some(&ended)),
            "issued before sessions were ended"
        );
        let same_second = Standing {
            sessions_valid_after: 1_000,
            ..standing(Some("operator"))
        };
        assert!(still_stands(&session, Some(&same_second)));
    }

    #[test]
    fn a_remembered_standing_is_reused_until_it_is_forgotten() {
        let standings = Standings::default();
        assert_eq!(standings.recent("user-1"), None);
        standings.remember("user-1", Some(standing(Some("operator"))), Instant::now());
        assert_eq!(
            standings.recent("user-1"),
            Some(Some(standing(Some("operator"))))
        );
        // A row that is gone is remembered as gone, not as unknown.
        standings.remember("user-2", None, Instant::now());
        assert_eq!(standings.recent("user-2"), Some(None));
        standings.forget("user-1");
        assert_eq!(standings.recent("user-1"), None);
    }

    /// A lookup that began before its row was forgotten read the row before
    /// the change that made this replica forget it: its answer is not stored.
    /// One that began afterwards is.
    #[test]
    fn a_lookup_under_way_when_its_row_was_forgotten_is_not_remembered() {
        let keys = Grants::default();
        let asked_before = Instant::now();
        keys.forget("key-1");
        keys.remember("key-1", true, asked_before);
        assert_eq!(keys.recent("key-1"), None, "the stale answer was dropped");
        let asked_after = Instant::now();
        keys.remember("key-1", false, asked_after);
        assert_eq!(keys.recent("key-1"), Some(false));
        // Another id is not held back by this one's forgetting.
        keys.remember("key-2", true, asked_before);
        assert_eq!(keys.recent("key-2"), Some(true));
    }

    /// A session handed to an application names its connection; one that
    /// names an application and no connection — the shape before connections
    /// were rows — is not one this engine honours, and neither is a key that
    /// claims to be an application's.
    #[test]
    fn only_the_shapes_of_session_this_engine_issues_are_honoured() {
        let mut session = issued("operator", None, 1_000);
        assert!(well_formed(&session), "a person's own session");
        session.client = Some("client".to_string());
        assert!(!well_formed(&session), "an application, and no connection");
        session.grant = Some("grant".to_string());
        assert!(well_formed(&session), "an application's session");
        session.client = None;
        assert!(!well_formed(&session), "a connection, and no application");
        let mut key = issued("operator", None, 1_000);
        key.key = Some("key".to_string());
        assert!(well_formed(&key), "an access key");
        key.client = Some("client".to_string());
        key.grant = Some("grant".to_string());
        assert!(
            !well_formed(&key),
            "a key that claims to be an application's"
        );
    }
}
