//! The engine's own login.
//!
//! The engine keeps its users in `donat.auth_user`, lets them in by password
//! (`/auth/login`, `/auth/signup`, `/auth/invitation/{id}`) or through single
//! sign-on ([`sso`]), and issues a session **it signs** for the one role the
//! row resolves to.
//!
//! That session is not a second way in. It is a JWT, verified by
//! [`crate::jwt`] under a configuration derived from the signing key
//! ([`AuthConfig::verifier`]) — the same code that verifies a token any other
//! issuer signed. A role is still established by a verified token or an
//! authentication hook and by nothing else; the engine has only become an
//! issuer it knows. See `knowledgebase/api-surfaces/decisions/014-*`.
//!
//! What this does not have, on purpose: a built-in role, a role that bypasses
//! a permission, a secret a request can present, or a management API. The
//! roles somebody can end up with are the ones the deployment's metadata
//! declares, and who may read or change `donat.auth_user` is an ordinary
//! per-role permission on a table.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

pub mod claims;
pub mod cli;
pub mod clients;
pub mod config;
pub mod device;
pub mod flow;
pub mod journal;
pub mod keys;
pub mod oauth;
pub mod password;
pub mod session;
pub mod sso;
pub mod throttle;
pub mod users;

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value as Json, json};

pub use config::{AuthConfig, AuthConfigError};

use crate::jwt::{JwtConfig, JwtError};
use crate::state::SharedState;
use users::User;

const LOG: &str = "donat::auth";

/// The login, as a running deployment holds it.
pub struct Auth {
    pub config: AuthConfig,
    /// Verifies the sessions this deployment issues.
    verifier: JwtConfig,
    throttle: throttle::Throttle,
    standings: session::Standings,
    pub(crate) grants: session::Grants,
    /// Whether each access key recently checked still stands, remembered the
    /// way a connection's standing is.
    pub(crate) keys: session::Grants,
}

impl Auth {
    pub fn new(config: AuthConfig) -> Result<Self, crate::jwt::JwtConfigError> {
        Ok(Auth {
            verifier: JwtConfig::from_env_value(&config.verifier())?,
            config,
            throttle: throttle::Throttle::default(),
            standings: session::Standings::default(),
            grants: session::Grants::default(),
            keys: session::Grants::default(),
        })
    }
}

impl Auth {
    /// Whether a refusal on `route` that no signed-in person caused may be
    /// journaled now: a bounded number per client network and window, as a
    /// refused sign-in for the credentials is. Anybody can cause such a
    /// refusal as often as they like, and the journal must not grow with them.
    pub(crate) fn may_journal_anonymous(&self, route: &str, network: &str) -> bool {
        self.throttle
            .attempt(
                &[(
                    &format!("{route}-journal:{network}"),
                    throttle::JOURNAL_LIMIT,
                )],
                now_seconds(),
            )
            .is_ok()
    }

    /// This replica just changed `user_id`'s row through another surface (a
    /// SCIM provider's GraphQL update): what it remembered about the row goes,
    /// so a changed role or a block is seen on the person's next request.
    pub(crate) fn row_changed(&self, user_id: &str) {
        self.standings.forget(user_id);
    }
}

pub(crate) fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ------------------------------------------------------- resolving a session

/// The session a request carries, when it carries one this engine issued.
#[derive(Debug)]
pub struct OwnSession {
    pub role: String,
    pub vars: std::collections::HashMap<String, String>,
    pub user_id: String,
    /// When the session was issued, in Unix seconds.
    pub issued_at: i64,
    /// The application the session was handed to, or `None` for one a person
    /// signed in for themselves.
    pub client: Option<String>,
    /// The access key this session is ([`keys`]), or `None` for any other.
    pub key: Option<String>,
    /// The session may do nothing but change its password. Only
    /// [`resolve_for_password_change`] ever answers with one.
    pub password_change: bool,
}

/// The token a request presents: a bearer when there is one, else the session
/// cookie. An explicit header outranks a cookie the browser attached by
/// itself.
fn presented_token(headers: &HeaderMap, cookie: &str) -> Option<String> {
    if let Some(bearer) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    {
        return Some(bearer.to_string());
    }
    flow::request_cookie(headers, cookie).filter(|token| !token.is_empty())
}

/// The address an attempt is counted against.
///
/// The peer this engine sees, unless the deployment says a proxy in front of
/// it writes the client's address to a header — then the last address in
/// that header, the one the nearest proxy appended. Without that setting,
/// behind a proxy, every client is one address and shares one count.
pub(crate) fn client_address(config: &AuthConfig, headers: &HeaderMap, peer: SocketAddr) -> String {
    config
        .client_ip_header
        .as_deref()
        // The last line of the header, and the last address on it: a proxy
        // may extend the header it received or add a line of its own, and
        // either way what it wrote comes last. An earlier line, or an earlier
        // address, is whatever the client chose to send.
        .and_then(|name| headers.get_all(name).iter().next_back())
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit(',').next())
        .map(str::trim)
        .filter(|address| !address.is_empty() && address.len() <= 64)
        .map(str::to_string)
        .unwrap_or_else(|| peer.ip().to_string())
}

/// The network a client address belongs to, as the brakes that must not be
/// sidestepped by changing addresses count it.
///
/// An IPv6 client is handed a whole /64 and picks any address in it, so its
/// network is that /64; an IPv4 client — and an IPv4 address written the IPv6
/// way — is its address. Anything that is not an address (a proxy header
/// gone wrong) is counted as it was written.
pub(crate) fn client_network(address: &str) -> String {
    match address.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => v4.to_string(),
        Ok(std::net::IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let [a, b, c, d, ..] = v6.segments();
                format!("{}/64", std::net::Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
            }
        },
        Err(_) => address.to_string(),
    }
}

/// An id from a request path as the engine writes it — the form a session's
/// claim carries and a replica remembers it under — or the path as it came,
/// when it is no id at all (and so names nothing).
pub(crate) fn canonical_id(raw: &str) -> String {
    raw.parse::<uuid::Uuid>()
        .map(|id| id.to_string())
        .unwrap_or_else(|_| raw.to_string())
}

/// Whether the session asking for something still stands against its row as
/// just read: not blocked, the same role, and issued no earlier than the
/// row's sessions were last ended.
///
/// The session was already checked when the request was resolved — but
/// against what this replica remembered, which can be a few seconds old. What
/// it asks for here outlives that memory (a key, a new key), so it is checked
/// again against the row it is about to be written for.
pub(crate) fn asking_session_stands(own: &OwnSession, user: &User) -> bool {
    !user.blocked
        && user.user_role.as_deref() == Some(own.role.as_str())
        && own.issued_at >= user.sessions_valid_from
}

fn too_many(retry_after: u64, message: &str) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [
            (header::RETRY_AFTER, retry_after.to_string()),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        axum::Json(json!({ "error": "too_many_attempts", "message": message })),
    )
        .into_response()
}

fn session_ended() -> JwtError {
    JwtError {
        code: "invalid-jwt",
        message: "Could not verify JWT: SessionEnded".to_string(),
    }
}

/// Resolve a request's session if it presents a token this deployment issued.
///
/// `None` means the request is not this module's to answer — it carries no
/// token, or one from another issuer — and the caller goes on to whatever
/// else the deployment configured. `Some(Err(_))` means it *is* ours and is
/// refused: a forged, expired or ended session never falls through to become
/// an anonymous one.
///
/// A session that may do nothing but change its password is refused here
/// like an ended one: whatever asks this — GraphQL, MCP, a subscription, the
/// routes only a person may use — is something it may not do.
pub async fn resolve(
    state: &crate::state::AppState,
    headers: &HeaderMap,
    requested_role: Option<&str>,
    backend_request: bool,
) -> Option<Result<OwnSession, JwtError>> {
    resolve_session(state, headers, requested_role, backend_request, false).await
}

/// [`resolve`], also accepting a session that may do nothing but change its
/// password ([`OwnSession::password_change`]).
///
/// For the few routes such a session is issued to reach: changing the
/// password, and asking who it is. Signing out takes no session at all.
pub(crate) async fn resolve_for_password_change(
    state: &crate::state::AppState,
    headers: &HeaderMap,
) -> Option<Result<OwnSession, JwtError>> {
    resolve_session(state, headers, None, false, true).await
}

async fn resolve_session(
    state: &crate::state::AppState,
    headers: &HeaderMap,
    requested_role: Option<&str>,
    backend_request: bool,
    accept_password_change: bool,
) -> Option<Result<OwnSession, JwtError>> {
    let auth = state.auth.as_ref()?;
    let token = presented_token(headers, &auth.config.cookie)?;
    if !session::issued_here(&auth.config, &token) {
        return None;
    }
    let verified = match auth
        .verifier
        .session(&token, requested_role, backend_request)
    {
        Ok(verified) => verified,
        Err(error) => return Some(Err(error)),
    };
    let Some(issued) = session::Issued::from_verified(&token, &verified.role) else {
        return Some(Err(session_ended()));
    };
    if issued.password_change && !accept_password_change {
        return Some(Err(session_ended()));
    }
    // A session handed to an application names the connection it is checked
    // against; one that names none has nothing to end it and is not honoured.
    if !session::well_formed(&issued) {
        return Some(Err(session_ended()));
    }
    let standing = match auth.standings.recent(&issued.user_id) {
        Some(standing) => standing,
        None => {
            let asked_at = std::time::Instant::now();
            let looked_up = match state.default_pool().await {
                Some(pool) => match pool.get().await {
                    Ok(client) => users::standing(&client, &issued.user_id)
                        .await
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error.to_string()),
                },
                None => Err("no Postgres default source".to_string()),
            };
            match looked_up {
                Ok(standing) => {
                    auth.standings
                        .remember(&issued.user_id, standing.clone(), asked_at);
                    standing
                }
                Err(error) => {
                    // A session that cannot be checked is not honoured: the
                    // alternative is a blocked user getting in whenever the
                    // database blinks.
                    tracing::error!(target: LOG, "a session could not be checked: {error}");
                    return Some(Err(session_ended()));
                }
            }
        }
    };
    if !session::still_stands(&issued, standing.as_ref()) {
        return Some(Err(session_ended()));
    }
    // A session handed to an application ends with its connection.
    if let Some(grant_id) = &issued.grant {
        let stands = match auth.grants.recent(grant_id) {
            Some(stands) => stands,
            None => {
                let asked_at = std::time::Instant::now();
                let looked_up = match state.default_pool().await {
                    Some(pool) => match pool.get().await {
                        Ok(client) => clients::grant_stands(&client, grant_id)
                            .await
                            .map_err(|error| error.to_string()),
                        Err(error) => Err(error.to_string()),
                    },
                    None => Err("no Postgres default source".to_string()),
                };
                match looked_up {
                    Ok(stands) => {
                        auth.grants.remember(grant_id, stands, asked_at);
                        stands
                    }
                    Err(error) => {
                        tracing::error!(target: LOG, "a connection could not be checked: {error}");
                        return Some(Err(session_ended()));
                    }
                }
            }
        };
        if !stands {
            return Some(Err(session_ended()));
        }
    }
    // An access key ends with its row: revoked, past its grace period,
    // expired — or issued for a role the metadata no longer declares.
    if let Some(key_id) = &issued.key {
        let stands = match auth.keys.recent(key_id) {
            Some(stands) => stands,
            None => {
                let asked_at = std::time::Instant::now();
                let looked_up = match state.default_pool().await {
                    Some(pool) => match pool.get().await {
                        Ok(client) => keys::standing(&client, key_id)
                            .await
                            .map_err(|error| error.to_string()),
                        Err(error) => Err(error.to_string()),
                    },
                    None => Err("no Postgres default source".to_string()),
                };
                match looked_up {
                    Ok(standing) => {
                        let declared = declared_roles(state).await;
                        let stands = keys::stands(standing.as_ref(), &issued, &declared);
                        auth.keys.remember(key_id, stands, asked_at);
                        stands
                    }
                    Err(error) => {
                        tracing::error!(target: LOG, "a key could not be checked: {error}");
                        return Some(Err(session_ended()));
                    }
                }
            }
        };
        if !stands {
            return Some(Err(session_ended()));
        }
    }
    Some(Ok(OwnSession {
        role: verified.role,
        vars: verified.vars,
        user_id: issued.user_id,
        issued_at: issued.issued_at,
        client: issued.client,
        key: issued.key,
        password_change: issued.password_change,
    }))
}

/// What a request's session says about the row it was issued for, when the
/// session is one this engine issued — or `None` for a session from an outside
/// issuer, an authentication hook, or no session at all.
///
/// Only for a request whose session [`crate::gql::resolve_session`] has
/// already resolved from these same `headers`: a token that names this
/// deployment as its issuer is verified by [`resolve`] and refused there if it
/// does not verify or no longer stands, so a request that got a session at all
/// and presents such a token was verified by this engine's key. What is read
/// here is that verified token's claims. A call that waits for a person keeps
/// them, so that its approval can ask what every live request asks: whether
/// the row still stands behind the session ([`still_stands`]).
pub(crate) fn issued_session(
    state: &crate::state::AppState,
    headers: &HeaderMap,
    role: &str,
) -> Option<session::Issued> {
    let auth = state.auth.as_ref()?;
    let token = presented_token(headers, &auth.config.cookie)?;
    if !session::issued_here(&auth.config, &token) {
        return None;
    }
    session::Issued::from_verified(&token, role)
}

/// Whether a session this engine issued, as a kept request remembers it,
/// still stands: its rows are read now — not from the few seconds' cache a
/// live request may use — and held to what [`resolve`] holds a live session
/// to. The person's row, always; the connection, for a session handed to an
/// application; the key, for an access key's session.
///
/// A session that cannot be checked does not stand: a deployment that no
/// longer runs the engine's login, or a database that cannot be read, is not
/// a reason to run a call for somebody who may have been locked out.
pub(crate) async fn still_stands(state: &crate::state::AppState, issued: &session::Issued) -> bool {
    if state.auth.is_none() {
        return false;
    }
    let Some(pool) = state.default_pool().await else {
        return false;
    };
    let client = match pool.get().await {
        Ok(client) => client,
        Err(error) => {
            tracing::error!(target: LOG, "a kept session could not be checked: {error}");
            return false;
        }
    };
    match kept_session_stands(state, &client, issued).await {
        Ok(stands) => stands,
        Err(error) => {
            tracing::error!(target: LOG, "a kept session could not be checked: {error}");
            false
        }
    }
}

/// [`still_stands`], over one connection to the database.
async fn kept_session_stands(
    state: &crate::state::AppState,
    client: &deadpool_postgres::Client,
    issued: &session::Issued,
) -> Result<bool, users::Error> {
    let standing = users::standing(client, &issued.user_id).await?;
    if !session::still_stands(issued, standing.as_ref()) {
        return Ok(false);
    }
    if let Some(grant_id) = &issued.grant
        && !clients::grant_stands(client, grant_id).await?
    {
        return Ok(false);
    }
    if let Some(key_id) = &issued.key {
        let standing = keys::standing(client, key_id).await?;
        let declared = declared_roles(state).await;
        if !keys::stands(standing.as_ref(), issued, &declared) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The session of a person at their own browser, on a page of this
/// deployment — or `None`.
///
/// For the few things only the person may do: allowing an application to act
/// as them, and ending every session of their account. Three things are
/// asked, and each closes a different way round:
///
/// - **no `Authorization` header** — a bearer is what an application holds;
/// - **a session the person signed in for**, not one an application was
///   handed: the same token sent as a cookie instead is still the
///   application's, and says so in a claim the engine signed;
/// - **from this origin**, as far as the browser says — a page somewhere
///   else, even on a sibling host the cookie reaches, is not this
///   deployment's screen.
///
/// Without the second, an approved application could allow the next one with
/// no person involved, and turn one day's session into a chain of them. An
/// access key is refused the same way, for the same reason: a key that could
/// issue keys would outlive every one of them.
pub(crate) async fn person(
    state: &crate::state::AppState,
    auth: &Auth,
    headers: &HeaderMap,
) -> Option<OwnSession> {
    if headers.contains_key(header::AUTHORIZATION)
        || !oauth::same_origin(&auth.config.public_url, headers)
    {
        return None;
    }
    match resolve(state, headers, None, false).await {
        Some(Ok(own)) if signed_in_for_themselves(&own) => Some(own),
        _ => None,
    }
}

/// Whether a session is one the person signed in for themselves: neither
/// handed to an application nor an access key, each of which says so in a
/// claim this engine signed.
pub(crate) fn signed_in_for_themselves(own: &OwnSession) -> bool {
    own.client.is_none() && own.key.is_none()
}

/// Whether these headers present a session of this deployment's that is no
/// longer honoured — forged, expired, or ended with its row.
///
/// `false` for headers that present nothing of ours: an outside issuer's
/// token and an anonymous request have no row here to disagree with.
pub async fn ended(state: &crate::state::AppState, headers: &HeaderMap) -> bool {
    matches!(resolve(state, headers, None, false).await, Some(Err(_)))
}

/// When the session these headers present expires, if it is one this
/// deployment issued and it verifies.
pub fn session_expiry(state: &crate::state::AppState, headers: &HeaderMap) -> Option<u64> {
    let auth = state.auth.as_ref()?;
    let token = presented_token(headers, &auth.config.cookie)?;
    if !session::issued_here(&auth.config, &token) {
        return None;
    }
    auth.verifier.token_expiry(&token)
}

// ------------------------------------------------------------------ helpers

fn not_configured() -> Response {
    refusal(
        StatusCode::NOT_FOUND,
        "not_configured",
        "the login is not configured on this deployment",
    )
}

/// A refusal, as JSON a login page can act on: a stable `error` code and a
/// sentence for a person.
fn refusal(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(json!({ "error": code, "message": message })),
    )
        .into_response()
}

fn unavailable() -> Response {
    refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        "unavailable",
        "the sign-in could not be completed",
    )
}

pub(crate) async fn database(state: &SharedState) -> Option<deadpool_postgres::Client> {
    let Some(pool) = state.default_pool().await else {
        tracing::error!(target: LOG, "the login needs a Postgres default source to keep users in");
        return None;
    };
    match pool.get().await {
        Ok(client) => Some(client),
        Err(error) => {
            tracing::error!(target: LOG, "no database connection for the login: {error}");
            None
        }
    }
}

/// The role `scim.yaml` names, when it is declared: the identity provider's,
/// which no sign-up or single sign-on may give anybody.
pub(crate) async fn scim_role(state: &crate::state::AppState) -> Option<String> {
    let engine = state.engine_snapshot().await;
    engine.metadata.scim.as_ref().map(|scim| scim.role.clone())
}

/// Every role the metadata serving right now declares: one that holds a
/// permission on a table, a function, a command or an action, or that an
/// inherited role is built from.
pub(crate) async fn declared_roles(
    state: &crate::state::AppState,
) -> std::collections::BTreeSet<String> {
    let engine = state.engine_snapshot().await;
    let mut roles = donat_schema::metadata_roles(&engine.metadata);
    // A role may exist only to call an action.
    roles.extend(
        engine
            .metadata
            .actions
            .iter()
            .flat_map(|action| &action.permissions)
            .map(|permission| permission.role.clone()),
    );
    roles
}

/// When a session for `user` issued now is issued at: now, or the first
/// second the row accepts sessions from if that is later.
///
/// It is later for the one second after the row's sessions were ended — a
/// password was just changed or reset. Without this, somebody signing in
/// inside that second would be handed a session that is already refused.
pub(crate) fn issue_time(user: &User) -> u64 {
    now_seconds().max(u64::try_from(user.sessions_valid_from).unwrap_or(0))
}

/// Mint a session for `user` under `role`: the token itself, handed to an
/// application when `application` says which, and restricted to changing its
/// password when `password_change` says so.
pub(crate) async fn session_token(
    state: &SharedState,
    auth: &Auth,
    user: &User,
    role: &str,
    issued_at: u64,
    application: Option<&session::Application<'_>>,
    password_change: bool,
) -> String {
    let tenancy_variable = tenancy_variable(state).await;
    session::mint_for(
        &auth.config,
        user,
        role,
        tenancy_variable.as_deref(),
        issued_at,
        application,
        password_change,
    )
}

/// The session variable the serving metadata's `tenancy.yaml` scopes on, if
/// it declares tenancy.
async fn tenancy_variable(state: &SharedState) -> Option<String> {
    state
        .engine_snapshot()
        .await
        .metadata
        .tenancy
        .as_ref()
        .map(|tenancy| tenancy.variable_key())
}

/// Mint an access key's session for `user` under `role` ([`keys`]).
pub(crate) async fn key_token(
    state: &SharedState,
    auth: &Auth,
    user: &User,
    role: &str,
    issued_at: u64,
    key: &session::Key<'_>,
) -> String {
    let tenancy_variable = tenancy_variable(state).await;
    session::mint_key(
        &auth.config,
        user,
        role,
        tenancy_variable.as_deref(),
        issued_at,
        key,
    )
}

/// Mint a session for `user` under `role` and build its `Set-Cookie`.
pub(crate) async fn session_cookie(
    state: &SharedState,
    auth: &Auth,
    user: &User,
    role: &str,
    issued_at: u64,
    password_change: bool,
) -> String {
    let token = session_token(state, auth, user, role, issued_at, None, password_change).await;
    flow::session_cookie(
        &auth.config.cookie,
        &token,
        Some(auth.config.session_seconds),
        auth.config.cookie_secure,
    )
}

fn user_json(user: &User) -> Json {
    json!({
        "id": user.user_id,
        "email": user.user_email,
        "name": user.user_alias,
    })
}

/// Sign `user` in under `role`: mint the session and answer with it —
/// restricted to changing the password when `password_change` says so.
async fn sign_in(
    state: &SharedState,
    auth: &Auth,
    user: &User,
    role: &str,
    password_change: bool,
) -> Response {
    // Whatever this replica remembered about the row predates the sign-in.
    auth.standings.forget(&user.user_id);
    let cookie = session_cookie(state, auth, user, role, issue_time(user), password_change).await;
    signed_in(cookie, user, role, password_change)
}

/// The answer to a successful sign-in: the session cookie, and who it is for
/// — and, for a session that may do nothing but change its password, that
/// this is what is asked of them.
fn signed_in(cookie: String, user: &User, role: &str, password_change: bool) -> Response {
    let mut body = json!({
        "authenticated": true,
        "role": role,
        "user": user_json(user),
    });
    if password_change {
        body["password_change_required"] = json!(true);
    }
    (
        StatusCode::OK,
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        axum::Json(body),
    )
        .into_response()
}

fn breached() -> Response {
    refusal(
        StatusCode::BAD_REQUEST,
        "breached_password",
        password::BREACHED_MESSAGE,
    )
}

/// Whether a password about to be set is one known from a breach, where the
/// deployment screens for them. Fails open: a lookup that fails is not a
/// finding.
async fn found_in_breach(state: &SharedState, policy: &config::PasswordPolicy, new: &str) -> bool {
    match &policy.breach_api {
        Some(api) => password::screen(&state.http, api, new).await == Some(true),
        None => false,
    }
}

fn trimmed_name(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(200).collect())
}

// ------------------------------------------------------------------- routes

/// `GET /auth/providers` — what a login page should offer.
///
/// Public, because it is what somebody sees before they are anybody. It names
/// the ways in and nothing about who uses them.
pub async fn providers(State(state): State<SharedState>) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let sso: Vec<Json> = auth
        .config
        .sso
        .iter()
        .flat_map(|sso| &sso.providers)
        .map(|provider| json!({ "id": provider.id, "name": provider.name }))
        .collect();
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(json!({
            "password": auth.config.password.is_some(),
            "signup": auth.config.signup_role.is_some(),
            "recovery": auth.config.recovery,
            "password_min_length": auth.config.password.as_ref().map(|policy| policy.min_length),
            "sso": sso,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct Credentials {
    email: String,
    password: String,
}

/// `POST /auth/login` — sign in with an email address and a password.
///
/// Every refusal that is about the credentials says the same thing in the
/// same time, whether the address has no account, the account has no
/// password, or the password is wrong: which of those it was is not the
/// caller's to learn.
pub async fn login(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(credentials): axum::Json<Credentials>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    if auth.config.password.is_none() {
        return refusal(
            StatusCode::NOT_FOUND,
            "password_disabled",
            "this deployment does not sign anybody in with a password",
        );
    }
    let wrong = || {
        refusal(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "the email address or the password is wrong",
        )
    };
    let now = now_seconds();
    // The address is counted as it is looked up: lower-cased, without the
    // spaces a form leaves around it. Counting what was typed would give one
    // account as many counters as it has spellings.
    let email = credentials.email.trim().to_lowercase();
    // Nothing longer than an address can be one — and the address is about
    // to be remembered as a key, which a megabyte of text must not be.
    if email.len() > 254 {
        return wrong();
    }
    let client = client_address(&auth.config, &headers, peer);
    let network = client_network(&client);
    let pair_key = format!("login:{email}|{client}");
    let address_key = format!("login-address:{email}");
    let client_key = format!("login-client:{client}");
    if let Err(retry_after) = auth.throttle.attempt(
        &[
            (&pair_key, throttle::LIMIT),
            (&address_key, throttle::ADDRESS_LIMIT),
            (&client_key, throttle::CLIENT_LIMIT),
        ],
        now,
    ) {
        // Journaled once per window for the pair, and at most a few times
        // for the client: refusing a flood must not become a write per try.
        if auth
            .throttle
            .attempt(
                &[
                    (&format!("login-throttled:{email}|{client}"), 1),
                    (&format!("login-throttled-network:{network}"), 10),
                ],
                now,
            )
            .is_ok()
        {
            journal::record(
                &state,
                journal::Event::sign_in_failed(&email, journal::Refusal::Throttled)
                    .address(client.clone()),
            );
        }
        return too_many(retry_after, "too many sign-in attempts; try again later");
    }
    // A refusal said to the caller is said to the journal too: the address
    // typed, whose account it is where it is somebody's, and why. A refusal
    // for the credentials is something anybody can cause for any address, so
    // those are journaled a bounded number of times per client network — a
    // stranger rotating through the addresses of one IPv6 network included.
    // A refusal that follows a proven password is always journaled.
    let journal_key = format!("login-journal:{network}");
    let refused = |reason: journal::Refusal, user_id: Option<&str>| {
        if reason == journal::Refusal::Credentials
            && auth
                .throttle
                .attempt(&[(&journal_key, throttle::JOURNAL_LIMIT)], now)
                .is_err()
        {
            return;
        }
        let mut event = journal::Event::sign_in_failed(&email, reason).address(client.clone());
        event.user_id = user_id.map(str::to_string);
        journal::record(&state, event);
    };

    let Some(client_db) = database(&state).await else {
        return unavailable();
    };
    let found = match users::find_for_password(&client_db, &email).await {
        Ok(found) => found,
        Err(error) => {
            tracing::error!(target: LOG, "the login could not read the user: {error}");
            return unavailable();
        }
    };
    let password = credentials.password;
    let proven = password.clone();
    let Some((found, stored)) = found else {
        // Spend the time a real check would.
        let _ = tokio::task::spawn_blocking(move || password::verify_nothing(&password)).await;
        refused(journal::Refusal::Credentials, None);
        return wrong();
    };
    let checked = stored.clone();
    let matches = tokio::task::spawn_blocking(move || password::verify(&password, &checked))
        .await
        .unwrap_or(false);
    if !matches {
        refused(journal::Refusal::Credentials, Some(&found.user_id));
        return wrong();
    }
    // Checking took a moment, and the row may have changed in it. The
    // session is for the row as it is now — and for nobody, if the password
    // that was just proven has been replaced meanwhile.
    let user = match users::reread_after_verification(&client_db, &found.user_id, &stored).await {
        Ok(Some(user)) => user,
        Ok(None) => {
            // The password just proven was replaced meanwhile.
            refused(journal::Refusal::Credentials, Some(&found.user_id));
            return wrong();
        }
        Err(error) => {
            tracing::error!(target: LOG, "the login could not re-read the user: {error}");
            return unavailable();
        }
    };
    // Whoever proved the password was not guessing: their own count starts
    // over, and this attempt does not count against anybody they share an
    // address or a client with.
    auth.throttle.clear(&pair_key);
    auth.throttle.forgive(&address_key, now);
    auth.throttle.forgive(&client_key, now);
    // Said only to somebody who proved the password: by then it tells them
    // nothing they could not see by trying to use the account.
    if user.blocked {
        // The row was just read as blocked: whatever this replica remembered
        // about it is out of date, and the sessions it holds stop now.
        auth.standings.forget(&user.user_id);
        refused(journal::Refusal::Blocked, Some(&user.user_id));
        return refusal(
            StatusCode::FORBIDDEN,
            "blocked",
            "this account has been blocked",
        );
    }
    let declared = declared_roles(&state).await;
    let Some(role) = user
        .user_role
        .clone()
        .filter(|role| declared.contains(role))
    else {
        refused(journal::Refusal::NoRole, Some(&user.user_id));
        return refusal(
            StatusCode::FORBIDDEN,
            "no_role",
            "this account has no role on this deployment",
        );
    };
    // A password that was fine when it was chosen may turn up in a breach
    // later. Where the deployment screens, the one just proven is screened
    // again once a day; found, it becomes one that must be changed. Nothing
    // here fails the sign-in — a lookup that fails is not a finding, and a
    // finding that cannot be written still restricts this session. A lookup
    // that failed is noted like one that was made: while the service is down,
    // each person waits on it once a day, not at every sign-in.
    let mut password_change = user.password_must_change;
    let mut found_breached = false;
    if let Some(api) = auth
        .config
        .password
        .as_ref()
        .and_then(|policy| policy.breach_api.as_deref())
        && user.breach_recheck_due
    {
        let breached = password::screen(&state.http, api, &proven).await == Some(true);
        if let Err(error) =
            users::record_breach_screening(&client_db, &user.user_id, &stored, breached).await
        {
            tracing::warn!(target: LOG, "a breach screening could not be recorded: {error}");
        }
        password_change |= breached;
        found_breached = breached;
    }
    journal::record(
        &state,
        journal::Event::new(journal::Kind::SignIn)
            .user(&user.user_id)
            .address(client.clone())
            .detail(json!({ "method": "password" })),
    );
    if password_change {
        // Why, as far as this sign-in knows: found in a breach by the
        // screening it just ran, or marked before it — by an operator who
        // typed the password, which is what a mark on the row means unless
        // an earlier sign-in's screening put it there and journaled so then.
        journal::record(
            &state,
            journal::Event::new(journal::Kind::PasswordChangeRequired)
                .user(&user.user_id)
                .address(client)
                .detail(json!({
                    "reason": if found_breached { "breached" } else { "operator_set" }
                })),
        );
    }
    sign_in(&state, auth, &user, &role, password_change).await
}

#[derive(Deserialize)]
pub struct Signup {
    email: String,
    password: String,
    #[serde(default)]
    name: Option<String>,
}

/// `POST /auth/signup` — register, when a deployment lets people register.
pub async fn signup(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(signup): axum::Json<Signup>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    // Registration is open to anybody, so it is counted per client whatever
    // it comes to: one client does not get to fill the table.
    let client_key = format!(
        "signup-client:{}",
        client_address(&auth.config, &headers, peer)
    );
    if let Err(retry_after) = auth
        .throttle
        .attempt(&[(&client_key, throttle::CLIENT_LIMIT)], now_seconds())
    {
        return too_many(
            retry_after,
            "too many registrations from this address; try again later",
        );
    }
    let (Some(role), Some(policy)) = (&auth.config.signup_role, &auth.config.password) else {
        return refusal(
            StatusCode::NOT_FOUND,
            "signup_disabled",
            "this deployment does not let people register themselves",
        );
    };
    let Some(email) = claims::email_address(&signup.email) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "invalid_email",
            "that is not an email address",
        );
    };
    if let Err(reason) = password::acceptable(&signup.password, policy) {
        return refusal(StatusCode::BAD_REQUEST, "weak_password", &reason.message());
    }
    if found_in_breach(&state, policy, &signup.password).await {
        return breached();
    }
    // A role nothing declares would register people into nothing. That is a
    // deployment's mistake, not the person's, and it is said in the log.
    if !declared_roles(&state).await.contains(role) {
        tracing::error!(
            target: LOG,
            "DONAT_AUTH_SIGNUP_ROLE names `{role}`, which the metadata does not declare"
        );
        return unavailable();
    }
    // Anybody may register: they may not become the identity provider.
    if scim_role(&state).await.as_deref() == Some(role.as_str()) {
        tracing::error!(
            target: LOG,
            "DONAT_AUTH_SIGNUP_ROLE names `{role}`, which scim.yaml names: anybody could provision people"
        );
        return unavailable();
    }
    let password = signup.password;
    let Ok(hash) = tokio::task::spawn_blocking(move || password::hash(&password)).await else {
        return unavailable();
    };
    let Some(mut client) = database(&state).await else {
        return unavailable();
    };
    let name = trimmed_name(signup.name.as_deref());
    match users::register(&mut client, &email, name.as_deref(), role, &hash).await {
        Ok(users::Registration::Registered(user)) => {
            sign_in(&state, auth, &user, role, false).await
        }
        Ok(users::Registration::EmailTaken) => refusal(
            StatusCode::CONFLICT,
            "email_taken",
            "an account with this email address already exists",
        ),
        Err(error) => {
            tracing::error!(target: LOG, "a registration could not be recorded: {error}");
            unavailable()
        }
    }
}

#[derive(Deserialize)]
pub struct Recovery {
    email: String,
}

/// `POST /auth/recovery` — ask for a link to choose a new password.
///
/// Says the same thing whatever the address is — an account, no account, an
/// account with no password — because which it was is not the caller's to
/// learn. Where there is an account that signs in with a password, a link is
/// recorded for it: an invitation with `purpose = 'recovery'`, good for an
/// hour, accepted at the same `/auth/invitation/{id}` every invitation is.
///
/// The engine does not send it. The row is the event, and a deployment that
/// turns this on (`DONAT_AUTH_RECOVERY`) is one that declared an event
/// trigger on `donat.auth_invitation` to carry the link to the person.
pub async fn recovery(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(recovery): axum::Json<Recovery>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    if !auth.config.recovery {
        return refusal(
            StatusCode::NOT_FOUND,
            "recovery_disabled",
            "this deployment does not send password recovery links",
        );
    }
    let accepted = || {
        (
            StatusCode::NO_CONTENT,
            [(header::CACHE_CONTROL, "no-store")],
        )
            .into_response()
    };
    let email = recovery.email.trim().to_lowercase();
    if email.len() > 254 {
        return accepted();
    }
    // Counted per address, whoever asks: each one admitted is a message in
    // that person's mailbox. And per client, so one client does not get to
    // ask about every address there is.
    let address_key = format!("recovery-address:{email}");
    let client_key = format!(
        "recovery-client:{}",
        client_address(&auth.config, &headers, peer)
    );
    if let Err(retry_after) = auth.throttle.attempt(
        &[
            (&address_key, throttle::RECOVERY_LIMIT),
            (&client_key, throttle::CLIENT_LIMIT),
        ],
        now_seconds(),
    ) {
        return too_many(retry_after, "too many recovery requests; try again later");
    }
    // Answered before anything is looked up, and recorded afterwards: an
    // answer that waited for the write would take longer for an account than
    // for nobody, and would fail only where there was something to write.
    // Whatever goes wrong from here is the deployment's to read in the log.
    let state = state.clone();
    let address = client_address(&auth.config, &headers, peer);
    tokio::spawn(async move {
        let Some(mut client) = database(&state).await else {
            tracing::error!(target: LOG, "a recovery link could not be recorded: no database");
            return;
        };
        match users::start_recovery(&mut client, &email).await {
            // Journaled here, after the answer was sent and only where a link
            // was recorded: an address nobody has leaves no trace, and the
            // answer takes no longer for one somebody has.
            Ok(Some(user_id)) => {
                let event = journal::Event::new(journal::Kind::RecoveryRequested)
                    .user(&user_id)
                    .address(address);
                if let Err(error) = journal::write(&client, &event).await {
                    tracing::warn!(target: LOG, "a `recovery_requested` event could not be journaled: {error}");
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::error!(target: LOG, "a recovery link could not be recorded: {error}");
            }
        }
    });
    accepted()
}

fn no_such_invitation() -> Response {
    refusal(
        StatusCode::NOT_FOUND,
        "invitation_not_found",
        "this invitation does not exist, was already used, or has expired",
    )
}

/// `GET /auth/invitation/{id}` — who an open invitation is for.
///
/// Answers only for an invitation that can still be accepted, and only with
/// what the person holding the link needs to recognise it as theirs.
pub async fn invitation(State(state): State<SharedState>, Path(id): Path<String>) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Ok(id) = id.parse::<uuid::Uuid>() else {
        return no_such_invitation();
    };
    let Some(client) = database(&state).await else {
        return unavailable();
    };
    match users::invitation(&client, &id).await {
        Ok(Some(invitation)) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, "no-store")],
            axum::Json(json!({
                "email": invitation.user.user_email,
                "name": invitation.user.user_alias,
                "purpose": invitation.purpose,
                "password_min_length": auth.config.password.as_ref().map(|policy| policy.min_length),
            })),
        )
            .into_response(),
        Ok(None) => no_such_invitation(),
        Err(error) => {
            tracing::error!(target: LOG, "an invitation could not be read: {error}");
            unavailable()
        }
    }
}

#[derive(Deserialize)]
pub struct Acceptance {
    password: String,
    #[serde(default)]
    name: Option<String>,
}

/// `POST /auth/invitation/{id}` — accept an invitation by choosing a password.
pub async fn accept_invitation(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<String>,
    axum::Json(acceptance): axum::Json<Acceptance>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Some(policy) = &auth.config.password else {
        return refusal(
            StatusCode::NOT_FOUND,
            "password_disabled",
            "this deployment does not sign anybody in with a password",
        );
    };
    // An invitation's id is a secret somebody could try to guess, and
    // accepting one costs a password hash. Both are bounded per client.
    let client_key = format!(
        "invitation-client:{}",
        client_address(&auth.config, &headers, peer)
    );
    let now = now_seconds();
    if let Err(retry_after) = auth
        .throttle
        .attempt(&[(&client_key, throttle::CLIENT_LIMIT)], now)
    {
        return too_many(retry_after, "too many attempts; try again later");
    }
    let Ok(id) = id.parse::<uuid::Uuid>() else {
        return no_such_invitation();
    };
    if let Err(reason) = password::acceptable(&acceptance.password, policy) {
        return refusal(StatusCode::BAD_REQUEST, "weak_password", &reason.message());
    }
    let Some(mut client) = database(&state).await else {
        return unavailable();
    };
    // Looked up before anything is hashed: a request naming an invitation
    // that does not exist is answered without the work a real one costs.
    let purpose = match users::invitation(&client, &id).await {
        Ok(Some(invitation)) => invitation.purpose,
        Ok(None) => return no_such_invitation(),
        Err(error) => {
            tracing::error!(target: LOG, "an invitation could not be read: {error}");
            return unavailable();
        }
    };
    // Screened only for an invitation that exists: a guessed id does not get
    // to make this engine ask anybody anything.
    if found_in_breach(&state, policy, &acceptance.password).await {
        return breached();
    }
    let password = acceptance.password;
    let Ok(hash) = tokio::task::spawn_blocking(move || password::hash(&password)).await else {
        return unavailable();
    };
    let name = trimmed_name(acceptance.name.as_deref());
    let user = match users::accept_invitation(&mut client, &id, &hash, name.as_deref()).await {
        Ok(users::Acceptance::Accepted(user)) => user,
        // Spent or expired between the look and the write.
        Ok(users::Acceptance::NotOpen) => return no_such_invitation(),
        Ok(users::Acceptance::EmailTaken) => {
            return refusal(
                StatusCode::CONFLICT,
                "email_taken",
                "another account already signs in with this email address",
            );
        }
        Err(error) => {
            tracing::error!(target: LOG, "an invitation could not be accepted: {error}");
            return unavailable();
        }
    };
    auth.throttle.forgive(&client_key, now);
    journal::record(
        &state,
        journal::Event::new(journal::Kind::InvitationAccepted)
            .user(&user.user_id)
            .address(client_address(&auth.config, &headers, peer))
            .detail(json!({ "purpose": purpose })),
    );
    let declared = declared_roles(&state).await;
    match user
        .user_role
        .clone()
        .filter(|role| declared.contains(role))
    {
        Some(role) => sign_in(&state, auth, &user, &role, false).await,
        // The password is set and the invitation is spent; the account simply
        // has nothing it may do yet. That is said, without a session.
        None => {
            auth.standings.forget(&user.user_id);
            refusal(
                StatusCode::FORBIDDEN,
                "no_role",
                "the password is set, but this account has no role on this deployment yet",
            )
        }
    }
}

#[derive(Deserialize)]
pub struct PasswordChange {
    current_password: String,
    new_password: String,
}

/// `POST /auth/password` — change the signed-in user's password.
///
/// Acts on the caller and on nobody else: the row is the one the session
/// names, never an id from the request. Every session issued before the
/// change ends with it, and the caller gets a new one.
///
/// It is the one thing a session restricted to changing its password may do
/// besides asking who it is, and the session it answers with is not
/// restricted: the password is the person's own now.
pub async fn change_password(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(change): axum::Json<PasswordChange>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Some(policy) = &auth.config.password else {
        return refusal(
            StatusCode::NOT_FOUND,
            "password_disabled",
            "this deployment does not sign anybody in with a password",
        );
    };
    // A session the person signed in for — the restricted one that must
    // change its password included — and never one an application or a
    // program holds: knowing the current password does not make an access key
    // or a connected application the person.
    let own = match resolve_for_password_change(&state, &headers).await {
        Some(Ok(own)) if own.client.is_none() && own.key.is_none() => own,
        _ => {
            return refusal(
                StatusCode::UNAUTHORIZED,
                "not_signed_in",
                "sign in to change a password",
            );
        }
    };
    let now = now_seconds();
    let key = format!("password-change:{}", own.user_id);
    if let Err(retry_after) = auth.throttle.attempt(&[(&key, throttle::LIMIT)], now) {
        return too_many(retry_after, "too many attempts; try again later");
    }
    if let Err(reason) = password::acceptable(&change.new_password, policy) {
        return refusal(StatusCode::BAD_REQUEST, "weak_password", &reason.message());
    }
    let Some(client) = database(&state).await else {
        return unavailable();
    };
    let (user, stored) = match users::find_by_id(&client, &own.user_id).await {
        Ok(Some((user, Some(stored)))) => (user, stored),
        // Somebody who only ever signed in through a provider has no password
        // to prove, and a session alone is not enough to give them one.
        Ok(Some((_, None))) => {
            return refusal(
                StatusCode::CONFLICT,
                "no_password",
                "this account signs in through a provider and has no password to change",
            );
        }
        Ok(None) => {
            return refusal(
                StatusCode::UNAUTHORIZED,
                "not_signed_in",
                "sign in to change a password",
            );
        }
        Err(error) => {
            tracing::error!(target: LOG, "a password change could not read the user: {error}");
            return unavailable();
        }
    };
    let current = change.current_password;
    let checked = stored.clone();
    let proven = tokio::task::spawn_blocking(move || password::verify(&current, &checked))
        .await
        .unwrap_or(false);
    if !proven {
        return refusal(
            StatusCode::FORBIDDEN,
            "invalid_credentials",
            "the current password is wrong",
        );
    }
    auth.throttle.clear(&key);
    // A change into the same password changes nothing but the mark that says
    // somebody else knows it — which would let the restricted session keep
    // the operator's password as its own — and ends every session for
    // nothing. Asked only of somebody who just proved the current one.
    let candidate = change.new_password.clone();
    let unchanged = tokio::task::spawn_blocking(move || password::verify(&candidate, &stored))
        .await
        .unwrap_or(false);
    if unchanged {
        return refusal(
            StatusCode::BAD_REQUEST,
            "same_password",
            "the new password must differ from the current one",
        );
    }
    if found_in_breach(&state, policy, &change.new_password).await {
        return breached();
    }
    let new_password = change.new_password;
    let Ok(hash) = tokio::task::spawn_blocking(move || password::hash(&new_password)).await else {
        return unavailable();
    };
    let valid_after = match users::set_password(&client, &user.user_id, &hash).await {
        Ok(Some(valid_after)) => valid_after,
        Ok(None) => return unavailable(),
        Err(error) => {
            tracing::error!(target: LOG, "a password change could not be recorded: {error}");
            return unavailable();
        }
    };
    auth.standings.forget(&user.user_id);
    journal::record(
        &state,
        journal::Event::new(journal::Kind::PasswordChanged)
            .user(&user.user_id)
            .address(client_address(&auth.config, &headers, peer)),
    );
    // Issued at the moment the database says sessions are valid from, so this
    // one survives the change whatever the two clocks think of each other.
    let issued_at = now_seconds().max(u64::try_from(valid_after).unwrap_or(0));
    let cookie = session_cookie(&state, auth, &user, &own.role, issued_at, false).await;
    signed_in(cookie, &user, &own.role, false)
}

/// `GET /auth/session` — who this request is, as far as the engine is
/// concerned.
///
/// It reports the caller back to itself and nothing else: no data, no
/// metadata, no permission list. That is not an administrative surface — it is
/// the one question a browser cannot otherwise answer, because a deployment
/// that sets `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` answers an unauthenticated
/// request *successfully* as that role. Without this, a panel cannot tell
/// "you are not signed in" from "your role may see nothing", and sits on an
/// empty screen instead of sending the operator to sign in.
///
/// Mounted whether or not this engine serves the login, because the answer is
/// just as true for a deployment whose clients bring their own tokens.
pub async fn whoami(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    // A session that may do nothing but change its password is still
    // somebody: it is answered as who it is, with what is asked of them, so a
    // screen can send them to choose a new password rather than to sign in.
    let restricted = match resolve_for_password_change(&state, &headers).await {
        Some(Ok(own)) if own.password_change => Some(own),
        _ => None,
    };
    let resolved = match &restricted {
        Some(own) => Ok((
            donat_schema::Session {
                role: own.role.clone(),
                vars: own.vars.clone(),
                backend_request: false,
            },
            crate::gql::SessionOrigin::Authenticated,
        )),
        None => crate::gql::resolve_session_with_origin(&state, &headers).await,
    };
    let mut body = match &resolved {
        Ok((session, crate::gql::SessionOrigin::Authenticated)) => json!({
            "authenticated": true,
            "role": session.role,
            // Every role this token grants, so a caller can tell "you are not
            // allowed to act as that" from "something went wrong".
            "roles": granted_roles(session),
        }),
        Ok((session, crate::gql::SessionOrigin::Unauthenticated)) => json!({
            "authenticated": false,
            // Named anyway: this is the role the request WOULD run as, which
            // is what a public surface wants to know.
            "role": session.role,
            "roles": granted_roles(session),
        }),
        Err(_) => json!({ "authenticated": false, "role": Json::Null }),
    };
    if let Ok((session, origin)) = &resolved {
        // Which tenant this session is in, where a deployment has tenants.
        // Present only where it means something: configure nothing and the
        // field is absent, not empty.
        let engine = state.engine_snapshot().await;
        if let Some(tenancy) = engine.metadata.tenancy.as_ref() {
            body["tenant"] = session
                .var(&tenancy.variable_key())
                .filter(|value| !value.is_empty())
                .map(|value| Json::String(value.to_string()))
                .unwrap_or(Json::Null);
        }
        // Who it is, when it is somebody this engine signed in. A token from
        // another issuer names a role and no row here.
        if *origin == crate::gql::SessionOrigin::Authenticated
            && let Some(Ok(own)) = resolve_for_password_change(&state, &headers).await
            && let Some(client) = database(&state).await
            && let Ok(Some((user, password))) = users::find_by_id(&client, &own.user_id).await
        {
            let mut user_body = user_json(&user);
            // Whether there is a password to change, so an account screen
            // offers the form only to somebody it will work for.
            user_body["password"] = json!(password.is_some());
            body["user"] = user_body;
        }
    }
    if restricted.is_some() {
        body["password_change_required"] = json!(true);
    }
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(body),
    )
        .into_response()
}

/// The roles a session's token granted.
///
/// The session variable holds them the way the token did — a JSON array most
/// of the time, and a bare string when a deployment's `claims_map` renders one
/// role rather than a list. Both are answered as a list, because a caller
/// asking "may I act as this?" should not have to know which.
fn granted_roles(session: &donat_schema::Session) -> Vec<String> {
    let raw = session
        .var("x-donat-allowed-roles")
        .or_else(|| session.var("x-hasura-allowed-roles"));
    let Some(raw) = raw else {
        // No list means the session came from somewhere that names one role —
        // an authentication hook, or an unauthenticated default.
        return vec![session.role.clone()]
            .into_iter()
            .filter(|role| !role.is_empty())
            .collect();
    };
    let roles: Vec<String> = match serde_json::from_str::<Json>(raw) {
        Ok(Json::Array(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Json::String(role) => Some(role),
                _ => None,
            })
            .collect(),
        _ => vec![raw.to_string()],
    };
    // An account granted no roles at all produces an empty name here, and
    // "you hold the role ``" is worse than "you hold none".
    roles.into_iter().filter(|role| !role.is_empty()).collect()
}

/// `GET /auth/logout` — drop the session cookie and go back to the start.
pub async fn logout(State(state): State<SharedState>) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, "/".to_string()),
            (
                header::SET_COOKIE,
                flow::clearing_cookie(&auth.config.cookie, auth.config.cookie_secure),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
    )
        .into_response()
}

/// `POST /auth/logout/everywhere` — end every session of the caller's account.
///
/// Signing out forgets a cookie in one browser. This ends the account's
/// sessions wherever they are — other browsers, a token copied out as a
/// bearer, every application the person connected — by moving forward the
/// moment the row's sessions are valid from. It is what somebody with no
/// password to change has instead, and it acts on the caller and nobody
/// else: the row is the one the session names.
///
/// The person at their own browser only ([`person`]): not a bearer, not a
/// session an application was handed, not a page somewhere else. An
/// application does not get to sign its person out of everything, and
/// neither does a form on a neighbouring site.
pub async fn logout_everywhere(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Some(own) = person(&state, auth, &headers).await else {
        return refusal(
            StatusCode::UNAUTHORIZED,
            "not_signed_in",
            "sign in to sign out everywhere",
        );
    };
    let Some(client) = database(&state).await else {
        return unavailable();
    };
    if let Err(error) = users::end_sessions(&client, &own.user_id).await {
        tracing::error!(target: LOG, "sessions could not be ended: {error}");
        return unavailable();
    }
    auth.standings.forget(&own.user_id);
    journal::record(
        &state,
        journal::Event::new(journal::Kind::SignOutEverywhere)
            .user(&own.user_id)
            .address(client_address(&auth.config, &headers, peer)),
    );
    (
        StatusCode::NO_CONTENT,
        [
            (
                header::SET_COOKIE,
                flow::clearing_cookie(&auth.config.cookie, auth.config.cookie_secure),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
    )
        .into_response()
}

/// `GET /auth/applications` — the applications the caller has connected.
///
/// Each is one approval: what the application calls itself, where its answers
/// went, when it was connected and when it last renewed. The person at their
/// own browser only ([`person`]): an application does not get to read which
/// others its person trusts.
pub async fn applications(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Some(own) = person(&state, auth, &headers).await else {
        return refusal(
            StatusCode::UNAUTHORIZED,
            "not_signed_in",
            "sign in to see the applications connected to this account",
        );
    };
    let Some(client) = database(&state).await else {
        return unavailable();
    };
    match clients::connections(&client, &own.user_id).await {
        Ok(connections) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, "no-store")],
            axum::Json(json!({
                "applications": connections
                    .iter()
                    .map(|connection| json!({
                        "id": connection.grant_id,
                        "client_name": connection.client_name,
                        "redirect_address": oauth::answer_address(&connection.redirect_uri),
                        "connected_at": connection.connected_at,
                        "last_used_at": connection.last_used_at,
                    }))
                    .collect::<Vec<_>>(),
            })),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(target: LOG, "connections could not be read: {error}");
            unavailable()
        }
    }
}

/// `DELETE /auth/applications/{id}` — end one connected application.
///
/// Its refresh tokens go, and the sessions it holds are refused from the next
/// request on. The caller's own connections only; another person's id is
/// answered as one that does not exist.
pub async fn end_application(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Some(own) = person(&state, auth, &headers).await else {
        return refusal(
            StatusCode::UNAUTHORIZED,
            "not_signed_in",
            "sign in to end an application's connection",
        );
    };
    let Some(client) = database(&state).await else {
        return unavailable();
    };
    // Forgotten under the id a session's claim carries, however the path
    // spelled it.
    let id = canonical_id(&id);
    match clients::end_connection(&client, &id, &own.user_id).await {
        Ok(Some(client_id)) => {
            auth.grants.forget(&id);
            journal::record(
                &state,
                journal::Event::new(journal::Kind::ApplicationEnded)
                    .user(&own.user_id)
                    .client(&client_id)
                    .address(client_address(&auth.config, &headers, peer)),
            );
            (
                StatusCode::NO_CONTENT,
                [(header::CACHE_CONTROL, "no-store")],
            )
                .into_response()
        }
        Ok(None) => refusal(
            StatusCode::NOT_FOUND,
            "application_not_found",
            "no such application is connected to this account",
        ),
        Err(error) => {
            tracing::error!(target: LOG, "a connection could not be ended: {error}");
            unavailable()
        }
    }
}

/// `POST /auth/logout` — the same, for a page that asks rather than navigates.
pub async fn logout_post(State(state): State<SharedState>) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    (
        StatusCode::NO_CONTENT,
        [
            (
                header::SET_COOKIE,
                flow::clearing_cookie(&auth.config.cookie, auth.config.cookie_secure),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).expect("a header name"),
                value.parse().expect("a header value"),
            );
        }
        headers
    }

    #[test]
    fn a_bearer_outranks_the_cookie_and_the_cookie_is_read_by_name() {
        let both = headers(&[
            ("authorization", "Bearer FROM_HEADER"),
            ("cookie", "other=1; donat_session=FROM_COOKIE"),
        ]);
        assert_eq!(
            presented_token(&both, "donat_session").as_deref(),
            Some("FROM_HEADER")
        );
        let cookie = headers(&[("cookie", "other=1; donat_session=FROM_COOKIE")]);
        assert_eq!(
            presented_token(&cookie, "donat_session").as_deref(),
            Some("FROM_COOKIE")
        );
        // A cleared cookie is no token, and neither is somebody else's cookie
        // or a header that is not a bearer.
        assert_eq!(
            presented_token(&headers(&[("cookie", "donat_session=")]), "donat_session"),
            None
        );
        assert_eq!(
            presented_token(&headers(&[("cookie", "other=1")]), "donat_session"),
            None
        );
        assert_eq!(
            presented_token(
                &headers(&[("authorization", "Basic dXNlcjpwYXNz")]),
                "donat_session"
            ),
            None
        );
    }

    #[test]
    fn the_client_is_the_peer_unless_a_proxy_header_is_named() {
        use super::config::test_config;
        let peer: SocketAddr = "10.0.0.7:4711".parse().expect("an address");
        let forwarded = headers(&[("x-forwarded-for", "203.0.113.9, 198.51.100.4")]);

        // Unnamed, a header a caller can write is not believed.
        let direct = test_config(&[]);
        assert_eq!(client_address(&direct, &forwarded, peer), "10.0.0.7");

        // Named, the address the nearest proxy appended is the client.
        let proxied = test_config(&[("DONAT_AUTH_CLIENT_IP_HEADER", "X-Forwarded-For")]);
        assert_eq!(client_address(&proxied, &forwarded, peer), "198.51.100.4");
        // And a request that somehow arrives without it is still somebody.
        assert_eq!(
            client_address(&proxied, &HeaderMap::new(), peer),
            "10.0.0.7"
        );

        // A proxy that adds a line of its own rather than extending the one
        // it received: the line the client sent is not the one believed.
        let mut two_lines = HeaderMap::new();
        two_lines.append("x-forwarded-for", "6.6.6.6".parse().expect("a value"));
        two_lines.append("x-forwarded-for", "198.51.100.4".parse().expect("a value"));
        assert_eq!(client_address(&proxied, &two_lines, peer), "198.51.100.4");
    }

    fn own(client: Option<&str>, key: Option<&str>) -> OwnSession {
        OwnSession {
            role: "operator".to_string(),
            vars: std::collections::HashMap::new(),
            user_id: "user-1".to_string(),
            issued_at: 1_000,
            client: client.map(str::to_string),
            key: key.map(str::to_string),
            password_change: false,
        }
    }

    /// The routes only a person may use take a session the person signed in
    /// for, and refuse one handed to an application and an access key alike.
    #[test]
    fn only_a_session_signed_in_for_oneself_is_the_person() {
        assert!(signed_in_for_themselves(&own(None, None)));
        assert!(!signed_in_for_themselves(&own(Some("client"), None)));
        assert!(!signed_in_for_themselves(&own(None, Some("key"))));
        assert!(!signed_in_for_themselves(&own(Some("client"), Some("key"))));
    }

    #[test]
    fn an_ipv6_client_is_counted_by_its_slash_64_and_an_ipv4_one_by_its_address() {
        assert_eq!(client_network("2001:db8:1:2::1"), "2001:db8:1:2::/64");
        assert_eq!(
            client_network("2001:db8:1:2:ffff:eeee:dddd:cccc"),
            "2001:db8:1:2::/64",
            "any address of the same /64"
        );
        assert_eq!(client_network("2001:db8:1:3::1"), "2001:db8:1:3::/64");
        assert_eq!(client_network("::1"), "::/64");
        assert_eq!(client_network("198.51.100.7"), "198.51.100.7");
        assert_eq!(
            client_network("::ffff:198.51.100.7"),
            "198.51.100.7",
            "an IPv4 address written the IPv6 way"
        );
        assert_eq!(client_network("not-an-address"), "not-an-address");
    }

    #[test]
    fn an_id_from_a_path_is_written_the_way_a_claim_carries_it() {
        assert_eq!(
            canonical_id("4B3F0C7E-1F7A-4F0E-9A51-0C6D1F3D7A22"),
            "4b3f0c7e-1f7a-4f0e-9a51-0c6d1f3d7a22"
        );
        assert_eq!(
            canonical_id("4b3f0c7e1f7a4f0e9a510c6d1f3d7a22"),
            "4b3f0c7e-1f7a-4f0e-9a51-0c6d1f3d7a22"
        );
        assert_eq!(canonical_id("not-an-id"), "not-an-id");
    }

    fn row(blocked: bool, role: Option<&str>, sessions_valid_from: i64) -> User {
        User {
            user_id: "user-1".to_string(),
            sso_user_id: None,
            user_email: None,
            user_alias: None,
            user_role: role.map(str::to_string),
            tenant_id: None,
            blocked,
            sessions_valid_from,
            sso_role: None,
            password_must_change: false,
            breach_recheck_due: false,
        }
    }

    /// The session asking for a key is checked against the row as just read,
    /// not only against what the replica remembered: one issued before the
    /// row's sessions were ended asks for nothing.
    #[test]
    fn a_session_asks_for_nothing_once_its_row_has_ended_it() {
        let asking = own(None, None);
        assert!(asking_session_stands(
            &asking,
            &row(false, Some("operator"), 1_000)
        ));
        assert!(asking_session_stands(
            &asking,
            &row(false, Some("operator"), 900)
        ));
        assert!(
            !asking_session_stands(&asking, &row(false, Some("operator"), 1_001)),
            "issued before the row's sessions were ended"
        );
        assert!(!asking_session_stands(
            &asking,
            &row(true, Some("operator"), 1_000)
        ));
        assert!(!asking_session_stands(
            &asking,
            &row(false, Some("auditor"), 1_000)
        ));
        assert!(!asking_session_stands(&asking, &row(false, None, 1_000)));
    }

    #[test]
    fn a_name_is_trimmed_bounded_and_absent_when_blank() {
        assert_eq!(trimmed_name(Some("  Ada  ")), Some("Ada".to_string()));
        assert_eq!(trimmed_name(Some("   ")), None);
        assert_eq!(trimmed_name(None), None);
        assert_eq!(
            trimmed_name(Some(&"x".repeat(500))).map(|name| name.len()),
            Some(200)
        );
    }
}
