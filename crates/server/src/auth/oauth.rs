//! The engine as an OAuth 2.1 authorization server, for clients of `/mcp`.
//!
//! An agent's MCP client cannot type a password into a login page and has no
//! session cookie. What it can do is what the MCP authorization specification
//! describes: be told `401` at `/mcp`, discover who issues tokens for it,
//! register itself, send the person to approve it, and exchange the code it
//! gets back for a token. Every step of that is here.
//!
//! The token it ends up with is **a session of the person's** — minted by
//! [`super::session`], verified by [`crate::jwt`], for the one role their row
//! holds, ended when the row is blocked or changed. So this module adds a way
//! to *hand a session to an application*, and no new kind of credential: an
//! approved client can do exactly what the person could do signed in, and
//! nothing a permission does not grant them.
//!
//! What keeps that handover honest:
//!
//! - **The person approves.** Registration is open, as the protocol requires,
//!   so anybody can register a client with any name. A code is issued only by
//!   `POST /oauth/authorize`, which needs the person's own browser session —
//!   a cookie, never a bearer, so an application cannot approve another — and
//!   is reached from a consent screen that shows them who is asking and where
//!   the answer will be sent. `GET /oauth/authorize` never issues anything,
//!   and never sends a browser to a client's address at all: registration is
//!   open, so "an address a client registered" is an address anybody chose.
//! - **A code goes only where the client said it lives.** The redirect address
//!   must be one the client registered, compared exactly.
//! - **A code is useless without the client's secret half.** PKCE (S256) is
//!   mandatory; there are no client secrets, because a client on somebody's
//!   machine cannot keep one.
//! - **Codes and refresh tokens work once**, are stored hashed, and a refresh
//!   re-reads the person's row every time.
//!
//! A client with no browser and no address to be answered at — a command-line
//! tool, an agent on a machine nobody sits at — is connected through the
//! device grant instead (RFC 8628, [`super::device`]): the person types a
//! short code into the panel on a device they are signed in on. Everything
//! after their approval is the same as here.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Form, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::{Auth, LOG, clients, device, flow, journal, throttle};
use crate::state::SharedState;

/// The panel route a person approves a connection on. A path on this origin:
/// the engine validates a request and hands the browser to it, and it posts
/// the person's answer back.
const CONSENT_PATH: &str = "/connect";

/// The most redirect addresses one client may register, and how long each —
/// and a client's name — may be. Registration is open to anybody; these keep
/// one request from being a way to store something large.
const MAX_REDIRECT_URIS: usize = 5;
const MAX_REDIRECT_URI_LENGTH: usize = 1_000;
const MAX_CLIENT_NAME_LENGTH: usize = 200;

/// Editors and agents whose desktop builds register a bare-word scheme for
/// their callback. Listed, because "any word" would also be every scheme an
/// operating system routes somewhere a code should never go.
const EDITOR_SCHEMES: &[&str] = &[
    "cursor",
    "vscode",
    "vscode-insiders",
    "windsurf",
    "zed",
    "claude",
];

/// The grants a client may register for, by the names RFC 7591 gives them.
pub(super) const AUTHORIZATION_CODE: &str = "authorization_code";
pub(super) const REFRESH_TOKEN: &str = "refresh_token";

/// RFC 7636 §4.1: a verifier is 43 to 128 characters.
const VERIFIER_LENGTH: std::ops::RangeInclusive<usize> = 43..=128;

fn no_store() -> (header::HeaderName, &'static str) {
    (header::CACHE_CONTROL, "no-store")
}

fn metadata(body: Json) -> Response {
    (StatusCode::OK, axum::Json(body)).into_response()
}

/// A refusal in the shape OAuth gives one (RFC 6749 §5.2).
pub(super) fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response {
    (
        status,
        [no_store()],
        axum::Json(json!({ "error": error, "error_description": description })),
    )
        .into_response()
}

/// Refused for now: too many of these from one client address.
pub(super) fn too_many_requests(retry_after: u64, description: &str) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [
            (header::RETRY_AFTER, retry_after.to_string()),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        axum::Json(json!({
            "error": "too_many_requests",
            "error_description": description,
        })),
    )
        .into_response()
}

pub(super) fn not_configured() -> Response {
    oauth_error(
        StatusCode::NOT_FOUND,
        "not_configured",
        "the login is not configured on this deployment",
    )
}

// ---------------------------------------------------------------- discovery

/// The address of the protected-resource document, as a challenge names it.
fn resource_metadata_url(auth: &Auth) -> String {
    format!(
        "{}/.well-known/oauth-protected-resource",
        auth.config.public_url
    )
}

/// The resource tokens are issued for: this deployment's MCP endpoint.
fn resource(auth: &Auth) -> String {
    format!("{}/mcp", auth.config.public_url)
}

/// What an MCP client is told when it has to sign in: the value of
/// `WWW-Authenticate`, and a body saying the same.
pub struct Challenge {
    pub www_authenticate: String,
    pub body: Json,
}

/// The challenge for this request, or `None` when it may go on to be answered
/// the way it always was.
///
/// The challenge is what turns "this call was refused" into "go and sign
/// in": it names the document that says who issues tokens for this endpoint.
/// It is sent in exactly two cases, and both are this engine's own business:
///
/// - the request presents **a session this engine issued** that is no longer
///   honoured — forged, expired, or ended with its row;
/// - the request presents **nothing at all**, and nothing else is configured
///   that could answer it: no unauthorized role to run it as, and no
///   authentication hook, which is entitled to recognise a caller by whatever
///   it likes.
///
/// Anything else — a token from another issuer, a cookie, a deployment with a
/// hook — goes on to the answers that were there before, unchanged. So a
/// deployment that serves MCP to the unauthorized role keeps answering as
/// that role, and one whose callers bring another issuer's tokens keeps the
/// responses its clients already handle. No hook is called to decide this.
pub async fn challenge(state: &SharedState, headers: &HeaderMap) -> Option<Challenge> {
    let auth = state.auth.as_ref()?;
    let metadata = resource_metadata_url(auth);
    match super::resolve(state, headers, None, false).await {
        // A session of ours, and good.
        Some(Ok(_)) => return None,
        // A session of ours, and not good any more.
        Some(Err(_)) => {
            return Some(Challenge {
                www_authenticate: format!(
                    "Bearer resource_metadata=\"{metadata}\", error=\"invalid_token\""
                ),
                body: json!({
                    "error": "invalid_token",
                    "error_description": "this session is no longer valid; sign in again",
                }),
            });
        }
        None => {}
    }
    let presents_something = headers.contains_key(header::AUTHORIZATION)
        || headers.contains_key(header::COOKIE)
        || state.jwt.as_ref().is_some_and(|jwt| match &jwt.header {
            crate::jwt::TokenLocation::CustomHeader(name) => {
                headers.contains_key(name.to_ascii_lowercase().as_str())
            }
            _ => false,
        });
    if presents_something || state.auth_hook.is_some() || state.unauthorized_role.is_some() {
        return None;
    }
    Some(Challenge {
        www_authenticate: format!("Bearer resource_metadata=\"{metadata}\""),
        body: json!({
            "error": "unauthorized",
            "error_description": "sign in to use this MCP endpoint",
        }),
    })
}

/// `GET /.well-known/oauth-protected-resource` (RFC 9728) — who issues
/// tokens for this deployment's MCP endpoint.
pub async fn protected_resource(State(state): State<SharedState>) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    metadata(json!({
        "resource": resource(auth),
        "authorization_servers": [auth.config.public_url],
        "bearer_methods_supported": ["header"],
    }))
}

/// `GET /.well-known/oauth-authorization-server` (RFC 8414) — where a client
/// registers, sends a person, and exchanges a code.
pub async fn authorization_server(State(state): State<SharedState>) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let base = &auth.config.public_url;
    metadata(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "revocation_endpoint_auth_methods_supported": ["none"],
        "device_authorization_endpoint": format!("{base}/oauth/device_authorization"),
        "response_types_supported": ["code"],
        "grant_types_supported": [AUTHORIZATION_CODE, REFRESH_TOKEN, device::GRANT_TYPE],
        "code_challenge_methods_supported": ["S256"],
        // Public clients only: PKCE stands in for a secret.
        "token_endpoint_auth_methods_supported": ["none"],
    }))
}

// ------------------------------------------------------------- registration

#[derive(Deserialize)]
pub struct Registration {
    #[serde(default)]
    redirect_uris: Vec<String>,
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    grant_types: Option<Vec<String>>,
}

/// The grants a registration asks for, as they are recorded: each named once,
/// in the order given.
///
/// Absent means the code flow and its refresh tokens, which is what every
/// client asked for before the device grant existed. Otherwise only the three
/// grants this server speaks, and at least one that starts a connection — a
/// refresh token alone continues nothing.
pub fn registered_grant_types(requested: Option<&[String]>) -> Option<Vec<String>> {
    let Some(requested) = requested else {
        return Some(vec![
            AUTHORIZATION_CODE.to_string(),
            REFRESH_TOKEN.to_string(),
        ]);
    };
    let mut granted: Vec<String> = Vec::new();
    for grant_type in requested {
        if ![AUTHORIZATION_CODE, REFRESH_TOKEN, device::GRANT_TYPE].contains(&grant_type.as_str()) {
            return None;
        }
        if !granted.contains(grant_type) {
            granted.push(grant_type.clone());
        }
    }
    granted
        .iter()
        .any(|grant_type| grant_type == AUTHORIZATION_CODE || grant_type == device::GRANT_TYPE)
        .then_some(granted)
}

/// Whether a client may ask for codes to be sent to `uri`.
///
/// `https` anywhere; plain `http` only to the person's own machine, which is
/// how a command-line or desktop client listens for its answer; or a scheme
/// of the application's own (`cursor://…`), which the operating system routes
/// to it. Never a scheme a browser executes or reads from disk, never a
/// fragment, and never anything with credentials in it.
pub fn acceptable_redirect_uri(uri: &str) -> bool {
    if uri.len() > MAX_REDIRECT_URI_LENGTH || uri.chars().any(|c| c.is_control() || c == ' ') {
        return false;
    }
    let Ok(parsed) = url::Url::parse(uri) else {
        return false;
    };
    if parsed.fragment().is_some() || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    match parsed.scheme() {
        "https" => parsed.host().is_some(),
        "http" => match parsed.host() {
            Some(url::Host::Domain(domain)) => domain == "localhost",
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        },
        // An application's own scheme: a reverse-domain name, as RFC 8252
        // §7.1 asks (`com.example.app:/callback`), or one of the few editors
        // that register a bare word. Anything else — `mailto`, `intent`,
        // `javascript`, `ms-word`, a scheme the platform gives a meaning of
        // its own — is not somewhere to send a code.
        scheme => scheme.contains('.') || EDITOR_SCHEMES.contains(&scheme),
    }
}

/// `POST /oauth/register` (RFC 7591) — a client introduces itself.
///
/// Open to anybody, as dynamic registration is: an MCP client has nobody to
/// ask first. That is safe only because being registered grants nothing — a
/// registered client still needs a person to approve it, and a code is sent
/// only to an address it named here.
///
/// A deployment may close it to all but the applications it names
/// (`DONAT_AUTH_ALLOWED_CLIENTS`): then a registration is refused unless every
/// address it names lies under a listed prefix, or — for a device answered at
/// no address — `device` is listed. The list is held again at every use.
pub async fn register(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(registration): axum::Json<Registration>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let client_key = format!(
        "oauth-register:{}",
        super::client_address(&auth.config, &headers, peer)
    );
    if let Err(retry_after) = auth.throttle.attempt(
        &[(&client_key, throttle::CLIENT_LIMIT)],
        super::now_seconds(),
    ) {
        return too_many_requests(retry_after, "too many registrations from this address");
    }
    let Some(grant_types) = registered_grant_types(registration.grant_types.as_deref()) else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "grant_types may name authorization_code, refresh_token and \
             urn:ietf:params:oauth:grant-type:device_code, and must name the first or the last",
        );
    };
    // A client answered at an address needs one. A client registered for the
    // device grant only is never answered at an address, so it may name none
    // — and whatever it does name is held to the same rules, and still never
    // used: it cannot be sent through the consent screen.
    let answered_at_an_address = grant_types.iter().any(|g| g == AUTHORIZATION_CODE);
    let fewest = usize::from(answered_at_an_address);
    if !(fewest..=MAX_REDIRECT_URIS).contains(&registration.redirect_uris.len())
        || !registration
            .redirect_uris
            .iter()
            .all(|uri| acceptable_redirect_uri(uri))
    {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            if answered_at_an_address {
                "redirect_uris must be one to five addresses: https, http on localhost, or an \
                 application's own scheme"
            } else {
                "redirect_uris may be at most five addresses: https, http on localhost, or an \
                 application's own scheme"
            },
        );
    }
    // Where a deployment names the applications it admits, a registration is
    // one of them or nothing: every address it would be answered at lies
    // under a named prefix, and one answered at no address — a device — is
    // admitted only where devices are.
    if let Some(allowed) = &auth.config.allowed_clients {
        let admitted = if registration.redirect_uris.is_empty() {
            allowed.device
        } else {
            registration
                .redirect_uris
                .iter()
                .all(|uri| allowed.admits_redirect_uri(uri))
        };
        if !admitted {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_redirect_uri",
                if registration.redirect_uris.is_empty() {
                    "this deployment admits only named applications, and does not connect \
                     devices with a code"
                } else {
                    "this deployment admits only named applications, and an address this \
                     registration names is not one of theirs"
                },
            );
        }
    }
    let name = registration
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            name.chars()
                .filter(|c| !c.is_control())
                .take(MAX_CLIENT_NAME_LENGTH)
                .collect::<String>()
        });
    let Some(database) = super::database(&state).await else {
        return oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "the registration could not be recorded",
        );
    };
    match clients::register(
        &database,
        name.as_deref(),
        &registration.redirect_uris,
        &grant_types,
    )
    .await
    {
        Ok(client) => (
            StatusCode::CREATED,
            [no_store()],
            axum::Json(json!({
                "client_id": client.client_id,
                "client_name": client.client_name,
                "redirect_uris": client.redirect_uris,
                "response_types": if client.may_use(AUTHORIZATION_CODE) {
                    vec!["code"]
                } else {
                    vec![]
                },
                "grant_types": client.grant_types,
                "token_endpoint_auth_method": "none",
            })),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(target: LOG, "a client registration could not be recorded: {error}");
            oauth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "the registration could not be recorded",
            )
        }
    }
}

// ------------------------------------------------------------ authorization

/// What a client asks for when it sends a person to approve it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AuthorizationRequest {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    resource: Option<String>,
}

/// Why an authorization request is refused: an OAuth error code for a
/// program, and a sentence for a person.
///
/// Every refusal before the person has answered is shown **in place** and
/// sent nowhere. The protocol would have some of them — a malformed request
/// from a client that checks out — reported at the client's address; but a
/// client "checks out" here by having registered itself, which anybody can
/// do, so redirecting to its address on request would make this route a way
/// to send any browser anywhere from this origin.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: &'static str,
    pub message: &'static str,
}

const NOT_REGISTERED: Refused = Refused {
    code: "invalid_client",
    message: "this application is not registered here",
};
const NOT_ITS_ADDRESS: Refused = Refused {
    code: "invalid_client",
    message: "the address this application asked to be answered at is not one it registered",
};
const NOT_ADMITTED: Refused = Refused {
    code: "unauthorized_client",
    message: "this deployment admits only named applications, and this is not one of them",
};
const NOT_CHECKED: Refused = Refused {
    code: "server_error",
    message: "the request could not be checked",
};

/// A request whose client and address were checked against a registration.
struct Checked {
    client: clients::Client,
}

/// The address to send the browser back to the client at, with `parameters`
/// added to whatever query it already carries.
pub fn redirect_with(redirect_uri: &str, parameters: &[(&str, &str)]) -> Option<String> {
    let mut url = url::Url::parse(redirect_uri).ok()?;
    url.query_pairs_mut().extend_pairs(parameters);
    Some(url.to_string())
}

/// Whether `resource` — the endpoint a client says it wants a token for — is
/// this deployment's. Absent is accepted: an older client does not say.
pub fn resource_accepted(public_url: &str, resource: Option<&str>) -> bool {
    match resource.map(|resource| resource.trim_end_matches('/')) {
        None => true,
        Some(resource) => resource == public_url || resource == format!("{public_url}/mcp"),
    }
}

/// Check everything about a request that does not need the person: that the
/// client exists, that the address is one it registered, and that what it
/// asks for is the one flow this server speaks.
async fn check(
    state: &SharedState,
    auth: &Auth,
    request: &AuthorizationRequest,
) -> Result<Checked, Refused> {
    let Ok(client_id) = request.client_id.parse::<uuid::Uuid>() else {
        return Err(NOT_REGISTERED);
    };
    let Some(database) = super::database(state).await else {
        return Err(NOT_CHECKED);
    };
    let client = match clients::find(&database, &client_id).await {
        Ok(Some(client)) => client,
        Ok(None) => return Err(NOT_REGISTERED),
        Err(error) => {
            tracing::error!(target: LOG, "a client could not be read: {error}");
            return Err(NOT_CHECKED);
        }
    };
    // Exact, as a string: an address that merely resembles a registered one
    // is somebody else's. And acceptable *now*, not only when it was
    // registered: a row written some other way does not get to name an
    // address this server would not have taken. A client that did not
    // register for the code flow — a device, connected with a typed code — is
    // never answered at an address, whatever it named.
    if !client.may_use(AUTHORIZATION_CODE)
        || !client.redirect_uris.contains(&request.redirect_uri)
        || !acceptable_redirect_uri(&request.redirect_uri)
    {
        return Err(NOT_ITS_ADDRESS);
    }
    // Held against the list as it stands now, not as it stood when the
    // client registered: a client recorded while registration was open, or
    // under a list since changed, is not one this deployment admits.
    if let Some(allowed) = &auth.config.allowed_clients
        && !allowed.admits_redirect_uri(&request.redirect_uri)
    {
        return Err(NOT_ADMITTED);
    }
    request_is_well_formed(&auth.config.public_url, request)?;
    Ok(Checked { client })
}

/// The part of [`check`] that is about the request alone.
fn request_is_well_formed(public_url: &str, request: &AuthorizationRequest) -> Result<(), Refused> {
    if request.response_type != "code" {
        return Err(Refused {
            code: "unsupported_response_type",
            message: "this server issues authorization codes only",
        });
    }
    if request.code_challenge_method != "S256" || !is_challenge(&request.code_challenge) {
        return Err(Refused {
            code: "invalid_request",
            message: "the request must carry a PKCE challenge made with S256",
        });
    }
    if !resource_accepted(public_url, request.resource.as_deref()) {
        return Err(Refused {
            code: "invalid_target",
            message: "the application asked for access to something that is not this deployment",
        });
    }
    Ok(())
}

/// A PKCE challenge is the base64url of a SHA-256: 43 characters of that
/// alphabet.
fn is_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn refusal_page(message: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, [no_store()], message).into_response()
}

fn redirect(location: String) -> Response {
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, location),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
    )
        .into_response()
}

/// `GET /oauth/authorize` — where a client sends a person.
///
/// It issues nothing, and it never sends the browser to a client. It checks
/// the request and hands the browser to the consent screen on this origin
/// with the request intact; the code is issued by [`approve`], from that
/// screen, with the person's own session. A request that does not check out
/// is refused here, in place.
pub async fn authorize(
    State(state): State<SharedState>,
    Query(request): Query<AuthorizationRequest>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    match check(&state, auth, &request).await {
        Ok(_) => redirect(format!("{CONSENT_PATH}?{}", query.unwrap_or_default())),
        Err(refused) => refusal_page(refused.message),
    }
}

/// `GET /oauth/client` — who is asking, for the consent screen to show.
///
/// The same checks as [`authorize`], answered as JSON: the application's name
/// as it gave it, and the address its answer will be sent to — which is the
/// part a person can actually judge, because the name is whatever the
/// application chose to call itself.
pub async fn describe(
    State(state): State<SharedState>,
    Query(request): Query<AuthorizationRequest>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    match check(&state, auth, &request).await {
        Ok(checked) => (
            StatusCode::OK,
            [no_store()],
            axum::Json(json!({
                "client_name": checked.client.client_name,
                "redirect_address": answer_address(&request.redirect_uri),
            })),
        )
            .into_response(),
        Err(refused) => oauth_error(StatusCode::BAD_REQUEST, refused.code, refused.message),
    }
}

/// Where a code would be sent, as a person can read and judge it.
///
/// The whole address short of its query — host, port and path — because the
/// host alone says too little: a page on a site that hosts anybody's pages
/// is not that site. A client listening on the person's own machine is said
/// to be exactly that, and a device connected with a typed code — which was
/// answered at no address at all — is said to be that.
pub(crate) fn answer_address(redirect_uri: &str) -> String {
    if redirect_uri.is_empty() {
        return DEVICE_ADDRESS.to_string();
    }
    let Ok(url) = url::Url::parse(redirect_uri) else {
        return String::new();
    };
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    match (url.scheme(), url.host_str()) {
        ("http", _) => match url.port() {
            Some(port) => format!("this computer (port {port})"),
            None => "this computer".to_string(),
        },
        ("https", Some(host)) => format!("https://{host}{port}{}", url.path()),
        (scheme, Some(host)) => format!("{scheme}://{host}{port}{}", url.path()),
        (scheme, None) => format!("{scheme}:{}", url.path()),
    }
}

/// What a connection made through the device grant is said to be answered at.
const DEVICE_ADDRESS: &str = "a device (signed in with a code)";

#[derive(Deserialize)]
pub struct Decision {
    #[serde(flatten)]
    request: AuthorizationRequest,
    approve: bool,
}

/// `POST /oauth/authorize` — the person's answer.
///
/// The only place a code is issued, and it needs the person: a session this
/// engine issued, presented by the browser that is showing them the consent
/// screen. The body is JSON, so a page on another site cannot post it for
/// them. Approved, the answer is a code at the client's address; declined, an
/// `access_denied` at the same address. Either way the browser is told where
/// to go rather than sent, so the screen can show a failure in place.
pub async fn approve(
    State(state): State<SharedState>,
    headers: HeaderMap,
    axum::Json(decision): axum::Json<Decision>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let login_required = || {
        oauth_error(
            StatusCode::UNAUTHORIZED,
            "login_required",
            "sign in to approve this application",
        )
    };
    // The person at their own browser, and nothing else: see `super::person`.
    // An application that could approve — with the session it was handed, as
    // a bearer or dressed as a cookie — would allow the next application with
    // no person involved.
    let Some(own) = super::person(&state, auth, &headers).await else {
        return login_required();
    };
    let request = &decision.request;
    let checked = match check(&state, auth, request).await {
        Ok(checked) => checked,
        Err(refused) => {
            return oauth_error(StatusCode::BAD_REQUEST, refused.code, refused.message);
        }
    };
    let answer =
        |parameters: &[(&str, &str)]| match redirect_with(&request.redirect_uri, parameters) {
            Some(location) => (
                StatusCode::OK,
                [no_store()],
                axum::Json(json!({ "redirect_to": location })),
            )
                .into_response(),
            None => oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "the application's address could not be answered at",
            ),
        };
    let state_parameter = request.state.as_deref();
    if !decision.approve {
        let mut parameters = vec![("error", "access_denied")];
        parameters.extend(state_parameter.map(|state| ("state", state)));
        return answer(&parameters);
    }
    let Some(database) = super::database(&state).await else {
        return oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "the approval could not be recorded",
        );
    };
    let code = flow::random_urlsafe(32);
    if let Err(error) = clients::issue_code(
        &database,
        &code,
        &clients::Approval {
            client_id: &checked.client.client_id,
            user_id: &own.user_id,
            user_role: &own.role,
            redirect_uri: &request.redirect_uri,
            code_challenge: &request.code_challenge,
            // The approval is as alive as the session that gave it.
            session_issued_at: own.issued_at,
        },
    )
    .await
    {
        tracing::error!(target: LOG, "an approval could not be recorded: {error}");
        return oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "the approval could not be recorded",
        );
    }
    let mut parameters = vec![("code", code.as_str())];
    parameters.extend(state_parameter.map(|state| ("state", state)));
    answer(&parameters)
}

/// Whether a request says it came from a page on this origin, as far as it
/// says anything.
///
/// The JSON body and the cookie's `SameSite` already keep another site from
/// posting an approval. This is the same statement made a second way, for a
/// deployment whose fronting layer adds permissive CORS: a browser states
/// where a request came from, and one that names another origin is not the
/// consent screen. A request that says nothing — not a browser — is left to
/// the checks above.
pub(crate) fn same_origin(public_url: &str, headers: &HeaderMap) -> bool {
    let named = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    if let Some(site) = named("sec-fetch-site")
        && site != "same-origin"
    {
        return false;
    }
    match named("origin") {
        Some(origin) => origin == public_url,
        None => true,
    }
}

// -------------------------------------------------------------------- token

/// Whether `verifier` is the secret half of `challenge` (RFC 7636, S256).
pub fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    if !VERIFIER_LENGTH.contains(&verifier.len()) {
        return false;
    }
    let computed = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(digest(&SHA256, verifier.as_bytes()).as_ref());
    flow::constant_time_eq(computed.as_bytes(), challenge.as_bytes())
}

/// Refused at the token endpoint: the client did not register for the grant
/// it presents, or the deployment's list no longer admits it.
fn unauthorized_client(description: &str) -> Response {
    oauth_error(StatusCode::BAD_REQUEST, "unauthorized_client", description)
}

fn invalid_grant() -> Response {
    // One answer for every way a code or a refresh token is not good — spent,
    // expired, another client's, the wrong verifier — because which of them
    // it was is of use only to somebody trying them.
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_grant",
        "the code or refresh token is not valid",
    )
}

/// What a grant presented at the token endpoint stands for, once it checked
/// out: who the session would be for, under which role, approved by which
/// session — and, for a refresh, the connection it continues.
struct Redeemed {
    client_id: String,
    user_id: String,
    granted_role: String,
    session_issued_at: i64,
    /// The connection a refresh token continues; `None` for an approval that
    /// starts one.
    continuing: Option<String>,
    /// Where the approval was answered: the address a code was sent to, or
    /// nothing for a device that typed its way in.
    redirect_uri: String,
}

/// `POST /oauth/token` — a code, a device code, or a refresh token, for a
/// session.
pub async fn token(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    // Codes and refresh tokens are long random values; this bounds how many
    // guesses one client gets anyway.
    let client_key = format!(
        "oauth-token:{}",
        super::client_address(&auth.config, &headers, peer)
    );
    let now = super::now_seconds();
    if let Err(retry_after) = auth
        .throttle
        .attempt(&[(&client_key, throttle::CLIENT_LIMIT)], now)
    {
        return too_many_requests(retry_after, "too many token requests from this address");
    }
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or("");
    let Some(mut database) = super::database(&state).await else {
        return oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "the token could not be issued",
        );
    };
    let failed = |error: tokio_postgres::Error| {
        tracing::error!(target: LOG, "a token request could not be served: {error}");
        oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "the token could not be issued",
        )
    };

    // A device is answered at no address, so a deployment that names the
    // clients it admits connects one only where it names `device` — held
    // before the code is looked at, so a code waiting or approved is left as
    // it is for a list that admits devices again.
    if field("grant_type") == device::GRANT_TYPE
        && let Some(allowed) = &auth.config.allowed_clients
        && !allowed.admits_connection("")
    {
        return unauthorized_client(NOT_ADMITTED.message);
    }

    // Who the token would be for, and under which role, as the grant says —
    // and, for a refresh, which connection it continues. A code or a device
    // code starts one once everything below agrees.
    let grant_type = field("grant_type");
    let redeemed = match grant_type {
        AUTHORIZATION_CODE => {
            let grant = match clients::redeem_code(&database, field("code")).await {
                Ok(Some(grant)) => grant,
                Ok(None) => return invalid_grant(),
                Err(error) => return failed(error),
            };
            if grant.client_id != field("client_id")
                || grant.redirect_uri != field("redirect_uri")
                || !pkce_matches(field("code_verifier"), &grant.code_challenge)
            {
                return invalid_grant();
            }
            // A code is an approval given under the sessions the person had
            // then. One given before those sessions were ended — a password
            // changed in the minute between — is as dead as they are. The
            // row's own trigger deletes such a code; the checks below are the
            // same rule for one that reached the table some other way.
            Redeemed {
                client_id: grant.client_id,
                user_id: grant.user_id,
                granted_role: grant.user_role,
                session_issued_at: grant.session_issued_at,
                continuing: None,
                redirect_uri: grant.redirect_uri,
            }
        }
        device::GRANT_TYPE => {
            let polled =
                match device::poll(&mut database, field("device_code"), field("client_id")).await {
                    Ok(polled) => polled,
                    Err(error) => return failed(error),
                };
            let refused = |error: &str, description: &str| {
                // A real device code, polled by its own client: whatever the
                // answer, this was not a guess. A device polls every few
                // seconds for up to ten minutes, which is more requests than
                // the guessing bound admits.
                auth.throttle.forgive(&client_key, now);
                oauth_error(StatusCode::BAD_REQUEST, error, description)
            };
            match polled {
                device::Polled::Unknown => return invalid_grant(),
                device::Polled::Pending => {
                    return refused(
                        "authorization_pending",
                        "the person has not answered yet; ask again after the interval",
                    );
                }
                device::Polled::SlowDown => {
                    return refused(
                        "slow_down",
                        "asked too soon; wait five seconds longer between requests from now on",
                    );
                }
                device::Polled::Denied => {
                    return refused("access_denied", "the person refused this device");
                }
                device::Polled::Expired => {
                    return refused(
                        "expired_token",
                        "nobody answered in time; start again with a new code",
                    );
                }
                device::Polled::Approved(approval) => Redeemed {
                    client_id: approval.client_id,
                    user_id: approval.user_id,
                    granted_role: approval.user_role,
                    session_issued_at: approval.session_issued_at,
                    continuing: None,
                    redirect_uri: String::new(),
                },
            }
        }
        REFRESH_TOKEN => {
            let refresh =
                match clients::redeem_refresh_token(&database, field("refresh_token")).await {
                    Ok(Some(refresh)) => refresh,
                    Ok(None) => return invalid_grant(),
                    Err(error) => return failed(error),
                };
            if refresh.client_id != field("client_id") {
                return invalid_grant();
            }
            Redeemed {
                client_id: refresh.client_id,
                user_id: refresh.user_id,
                granted_role: refresh.user_role,
                session_issued_at: refresh.session_issued_at,
                continuing: Some(refresh.grant_id),
                redirect_uri: refresh.redirect_uri,
            }
        }
        _ => {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "unsupported_grant_type",
                "this server exchanges an authorization code, a device code or a refresh token",
            );
        }
    };
    let Redeemed {
        client_id,
        user_id,
        granted_role,
        session_issued_at,
        continuing,
        redirect_uri,
    } = redeemed;

    // The client as it registered: it uses the grants it registered for and
    // no other — a refresh token included — and, where the deployment names
    // the clients it admits, it is one of them now, not only when it
    // registered or was approved.
    let registered = match client_id.parse::<uuid::Uuid>() {
        Ok(id) => match clients::find(&database, &id).await {
            Ok(Some(registered)) => registered,
            Ok(None) => return invalid_grant(),
            Err(error) => return failed(error),
        },
        Err(_) => return invalid_grant(),
    };
    if !registered.may_use(grant_type) {
        return unauthorized_client("this application did not register for this grant");
    }
    if let Some(allowed) = &auth.config.allowed_clients
        && !allowed.admits_connection(&redirect_uri)
    {
        return unauthorized_client(NOT_ADMITTED.message);
    }

    // The grant is a note that somebody approved; the session is for the
    // person as their row stands now. Blocked, gone, given another role, or
    // with their sessions ended since the grant was made: no token.
    let user = match super::users::find_by_id(&database, &user_id).await {
        Ok(Some((user, _))) => user,
        Ok(None) => return invalid_grant(),
        Err(error) => {
            tracing::error!(target: LOG, "a token request could not read the user: {error}");
            return oauth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "the token could not be issued",
            );
        }
    };
    let declared = super::declared_roles(&state).await;
    let still_theirs = !user.blocked
        && user.user_role.as_deref() == Some(granted_role.as_str())
        && declared.contains(&granted_role)
        // A grant is as alive as the session that approved it, however many
        // refresh tokens down the line this is and however recently the row
        // in hand was written: a successor recorded a moment after "sign out
        // everywhere" still descends from a session that has ended.
        && session_issued_at >= user.sessions_valid_from;
    if !still_theirs {
        // The row was just read and no longer agrees with what was granted.
        // Whatever this replica remembered about it is out of date too, so
        // the sessions already issued for it stop being answered now rather
        // than when that memory lapses.
        auth.standings.forget(&user.user_id);
        return invalid_grant();
    }
    auth.throttle.forgive(&client_key, now);

    let connecting = continuing.is_none();
    let grant_id = match continuing {
        Some(grant_id) => grant_id,
        None => match clients::create_grant(
            &database,
            &clients::Approval {
                client_id: &client_id,
                user_id: &user.user_id,
                user_role: &granted_role,
                redirect_uri: &redirect_uri,
                code_challenge: "",
                session_issued_at,
            },
        )
        .await
        {
            Ok(Some(grant_id)) => grant_id,
            // The row changed between the read above and this write.
            Ok(None) => {
                auth.standings.forget(&user.user_id);
                return invalid_grant();
            }
            Err(error) => return failed(error),
        },
    };
    // A refresh token only for a client that registered for them: one that
    // did not comes back through the person for its next session.
    let refresh_token = if registered.may_use(REFRESH_TOKEN) {
        let refresh_token = flow::random_urlsafe(32);
        if let Err(error) = clients::issue_refresh_token(&database, &refresh_token, &grant_id).await
        {
            return failed(error);
        }
        Some(refresh_token)
    } else {
        None
    };
    auth.standings.forget(&user.user_id);
    // A connection is journaled once, when it starts. A refresh is the
    // ordinary life of one, and a row for each would bury what matters.
    if connecting {
        journal::record(
            &state,
            journal::Event::new(journal::Kind::ApplicationConnected)
                .user(&user.user_id)
                .client(&client_id)
                .address(super::client_address(&auth.config, &headers, peer)),
        );
    }
    // Said in the session itself that it is an application's, under which
    // connection: it does everything the person's does except what only the
    // person may, and it ends with the connection.
    let lifetime = auth.config.application_session_seconds;
    let access_token = super::session_token(
        &state,
        auth,
        &user,
        &granted_role,
        super::issue_time(&user),
        Some(&super::session::Application {
            client: &client_id,
            grant: &grant_id,
            lifetime,
        }),
        false,
    )
    .await;
    let mut answer = json!({
        "access_token": access_token,
        "token_type": "Bearer",
        "expires_in": lifetime,
    });
    if let Some(refresh_token) = refresh_token {
        answer["refresh_token"] = json!(refresh_token);
    }
    (StatusCode::OK, [no_store()], axum::Json(answer)).into_response()
}

/// `POST /oauth/revoke` (RFC 7009) — an application signs itself out.
///
/// It hands back its refresh token or its access token, and the connection the
/// token belongs to ends whole: every refresh token in its line, and the
/// sessions already issued under it, which are refused from the next request
/// on. Only the client the connection was issued to can end it this way.
///
/// The answer is `200` for anything that is not a known client's mistake —
/// a token already dead, another client's, not a token at all — because
/// telling them apart would make this an oracle for which tokens are good
/// (§2.2). A client nobody registered is refused (§2.2.1, `invalid_client`).
pub async fn revoke(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    // Answered `200` whatever it is handed, so it would otherwise be a free
    // way to make the engine look tokens up: bounded per client, like every
    // other route here.
    let client_key = format!(
        "oauth-revoke:{}",
        super::client_address(&auth.config, &headers, peer)
    );
    if let Err(retry_after) = auth.throttle.attempt(
        &[(&client_key, throttle::CLIENT_LIMIT)],
        super::now_seconds(),
    ) {
        return too_many_requests(retry_after, "too many revocations from this address");
    }
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or("");
    let unavailable = || {
        oauth_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
            "the revocation could not be recorded; the token still stands — try again",
        )
    };
    let Some(database) = super::database(&state).await else {
        return unavailable();
    };
    let client_id = match field("client_id").parse::<uuid::Uuid>() {
        Ok(id) => match clients::find(&database, &id).await {
            Ok(Some(client)) => client.client_id,
            Ok(None) => {
                return oauth_error(StatusCode::UNAUTHORIZED, "invalid_client", "unknown client");
            }
            Err(error) => {
                tracing::error!(target: LOG, "a client could not be read: {error}");
                return unavailable();
            }
        },
        Err(_) => return oauth_error(StatusCode::UNAUTHORIZED, "invalid_client", "unknown client"),
    };
    let token = field("token");
    // An access token is one of this engine's sessions, verified as any is;
    // anything else is looked up as a refresh token.
    let ended = if super::session::issued_here(&auth.config, token)
        && auth.verifier.session(token, None, false).is_ok()
    {
        match super::session::unverified_claims(token).and_then(|claims| {
            claims
                .get("grant_id")
                .and_then(Json::as_str)
                .map(str::to_string)
        }) {
            Some(grant_id) => clients::revoke_grant(&database, &grant_id, &client_id).await,
            None => Ok(None),
        }
    } else {
        clients::revoke_by_refresh_token(&database, token, &client_id).await
    };
    match ended {
        // This replica stops answering the connection's sessions now; any
        // other learns within the few seconds it remembers a connection for.
        Ok(Some(ended)) => {
            auth.grants.forget(&ended.grant_id);
            journal::record(
                &state,
                journal::Event::new(journal::Kind::ApplicationRevoked)
                    .user(&ended.user_id)
                    .client(&client_id)
                    .address(super::client_address(&auth.config, &headers, peer)),
            );
        }
        Ok(None) => {}
        Err(error) => {
            tracing::error!(target: LOG, "a revocation could not be recorded: {error}");
            return unavailable();
        }
    }
    (StatusCode::OK, [no_store()], axum::Json(json!({}))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_may_be_sent_to_https_to_this_machine_or_to_an_applications_own_scheme() {
        for acceptable in [
            "https://claude.ai/api/mcp/auth_callback",
            "https://app.example.com/callback?tenant=a",
            "http://localhost:33418/callback",
            "http://127.0.0.1:6274/oauth/callback",
            "http://[::1]:8000/cb",
            "cursor://anysphere.cursor-retrieval/oauth/callback",
            "com.example.app:/oauth2redirect",
            "vscode://vendor.extension/callback",
        ] {
            assert!(acceptable_redirect_uri(acceptable), "{acceptable}");
        }
    }

    #[test]
    fn a_code_is_never_sent_somewhere_a_browser_would_run_or_leak_it() {
        for refused in [
            // Plain http to another machine: anybody on the path reads the code.
            "http://example.com/callback",
            "http://10.0.0.5/callback",
            "http://localhost.evil.example/callback",
            // Schemes a browser executes or reads from disk.
            "javascript:alert(1)",
            "data:text/html,<script>",
            "file:///etc/passwd",
            "vbscript:x",
            "blob:https://example.com/x",
            // Schemes the platform routes somewhere of its own: a mail
            // client, another application, a document handler.
            "mailto:somebody@example.com",
            "intent://scan/#Intent;scheme=zxing;end",
            "android-app://com.example/x",
            "ms-word:ofv|u|https://example.com/x.docx",
            "search-ms:query=x",
            "chrome://settings",
            "tel:+15550100",
            "view-source:https://example.com",
            // A fragment is never sent to a server; credentials have no place.
            "https://example.com/callback#fragment",
            "https://user:secret@example.com/callback",
            // Not an address at all.
            "/relative",
            "",
            "https://exa mple.com/cb",
            "https://example.com/\ncb",
            "x:y",
        ] {
            assert!(!acceptable_redirect_uri(refused), "{refused:?}");
        }
        let long = format!(
            "https://example.com/{}",
            "a".repeat(MAX_REDIRECT_URI_LENGTH)
        );
        assert!(!acceptable_redirect_uri(&long));
    }

    #[test]
    fn a_verifier_matches_only_the_challenge_made_from_it() {
        // RFC 7636 appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(pkce_matches(verifier, challenge));
        assert!(!pkce_matches(
            "another-verifier-of-a-perfectly-valid-length-000",
            challenge
        ));
        // The challenge is not its own verifier ("plain" is not spoken here).
        assert!(!pkce_matches(challenge, challenge));
        // Too short to be a verifier at all, whatever it hashes to.
        assert!(!pkce_matches("short", challenge));
        assert!(!pkce_matches("", ""));
    }

    #[test]
    fn a_challenge_is_fortythree_characters_of_base64url() {
        assert!(is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(!is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-c"));
        assert!(!is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw+cM"));
        assert!(!is_challenge(""));
    }

    #[test]
    fn an_answer_is_added_to_whatever_query_the_address_already_has() {
        assert_eq!(
            redirect_with(
                "https://app.example.com/cb?tenant=a",
                &[("code", "c d"), ("state", "s&t")]
            )
            .as_deref(),
            Some("https://app.example.com/cb?tenant=a&code=c+d&state=s%26t")
        );
        assert_eq!(
            redirect_with("http://localhost:1/cb", &[("error", "access_denied")]).as_deref(),
            Some("http://localhost:1/cb?error=access_denied")
        );
        assert_eq!(redirect_with("not a url", &[("code", "c")]), None);
    }

    #[test]
    fn a_token_is_only_ever_for_this_deployments_endpoint() {
        let public = "https://app.example.com";
        assert!(resource_accepted(public, None));
        assert!(resource_accepted(
            public,
            Some("https://app.example.com/mcp")
        ));
        assert!(resource_accepted(
            public,
            Some("https://app.example.com/mcp/")
        ));
        assert!(resource_accepted(public, Some("https://app.example.com")));
        assert!(!resource_accepted(
            public,
            Some("https://other.example.com/mcp")
        ));
        assert!(!resource_accepted(
            public,
            Some("https://app.example.com/v1/graphql")
        ));
    }

    fn request(overrides: &[(&str, &str)]) -> AuthorizationRequest {
        let mut request = AuthorizationRequest {
            client_id: "client".to_string(),
            redirect_uri: "https://app.example.com/cb".to_string(),
            response_type: "code".to_string(),
            code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".to_string(),
            code_challenge_method: "S256".to_string(),
            state: None,
            resource: None,
        };
        for (field, value) in overrides {
            match *field {
                "response_type" => request.response_type = value.to_string(),
                "code_challenge" => request.code_challenge = value.to_string(),
                "code_challenge_method" => request.code_challenge_method = value.to_string(),
                "resource" => request.resource = Some(value.to_string()),
                other => panic!("unknown field {other}"),
            }
        }
        request
    }

    #[test]
    fn only_the_code_flow_with_s256_for_this_endpoint_is_well_formed() {
        let public = "https://app.example.com";
        assert_eq!(request_is_well_formed(public, &request(&[])), Ok(()));
        for (overrides, code) in [
            (
                vec![("response_type", "token")],
                "unsupported_response_type",
            ),
            (vec![("code_challenge_method", "plain")], "invalid_request"),
            (vec![("code_challenge", "")], "invalid_request"),
            (
                vec![("resource", "https://other.example.com/mcp")],
                "invalid_target",
            ),
        ] {
            let refused = request_is_well_formed(public, &request(&overrides))
                .expect_err("the request is refused");
            assert_eq!(refused.code, code, "{overrides:?}");
        }
    }

    #[test]
    fn a_person_is_shown_the_whole_address_the_answer_goes_to() {
        assert_eq!(
            answer_address("https://claude.ai/api/mcp/auth_callback?x=1"),
            "https://claude.ai/api/mcp/auth_callback"
        );
        // A page on a site that hosts anybody's pages is not that site: the
        // path is what tells them apart.
        assert_eq!(
            answer_address("https://script.google.com/macros/s/somebody/exec"),
            "https://script.google.com/macros/s/somebody/exec"
        );
        assert_eq!(
            answer_address("https://app.example.com:8443/cb"),
            "https://app.example.com:8443/cb"
        );
        assert_eq!(
            answer_address("http://localhost:33418/callback"),
            "this computer (port 33418)"
        );
        assert_eq!(answer_address("http://127.0.0.1/callback"), "this computer");
        assert_eq!(
            answer_address("cursor://anysphere.cursor-retrieval/cb"),
            "cursor://anysphere.cursor-retrieval/cb"
        );
        assert_eq!(
            answer_address("com.example.app:/oauth2redirect"),
            "com.example.app:/oauth2redirect"
        );
        // A device typed its way in and was answered at no address.
        assert_eq!(answer_address(""), "a device (signed in with a code)");
    }

    #[test]
    fn a_registration_asks_for_the_grants_this_server_speaks_and_one_that_starts_a_connection() {
        let owned = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            registered_grant_types(None),
            Some(owned(&[AUTHORIZATION_CODE, REFRESH_TOKEN]))
        );
        for (requested, recorded) in [
            (vec![device::GRANT_TYPE], vec![device::GRANT_TYPE]),
            (
                vec![device::GRANT_TYPE, REFRESH_TOKEN, device::GRANT_TYPE],
                vec![device::GRANT_TYPE, REFRESH_TOKEN],
            ),
            (vec![AUTHORIZATION_CODE], vec![AUTHORIZATION_CODE]),
            (
                vec![REFRESH_TOKEN, AUTHORIZATION_CODE, device::GRANT_TYPE],
                vec![REFRESH_TOKEN, AUTHORIZATION_CODE, device::GRANT_TYPE],
            ),
        ] {
            assert_eq!(
                registered_grant_types(Some(&owned(&requested))),
                Some(owned(&recorded)),
                "{requested:?}"
            );
        }
        for refused in [
            vec![],
            vec![REFRESH_TOKEN],
            vec!["implicit"],
            vec!["client_credentials", device::GRANT_TYPE],
            vec!["password", AUTHORIZATION_CODE],
        ] {
            assert_eq!(
                registered_grant_types(Some(&owned(&refused))),
                None,
                "{refused:?}"
            );
        }
    }

    fn browser(pairs: &[(&str, &str)]) -> HeaderMap {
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
    fn an_approval_that_says_it_came_from_elsewhere_did_not_come_from_the_consent_screen() {
        let public = "https://app.example.com";
        // The consent screen, as a browser describes its request.
        assert!(same_origin(
            public,
            &browser(&[
                ("origin", "https://app.example.com"),
                ("sec-fetch-site", "same-origin")
            ])
        ));
        // A request that says nothing about where it came from is not a
        // browser's; the cookie and the JSON body are what stand in its way.
        assert!(same_origin(public, &browser(&[])));
        for elsewhere in [
            vec![("origin", "https://evil.example")],
            vec![("origin", "https://sibling.example.com")],
            vec![("sec-fetch-site", "same-site")],
            vec![("sec-fetch-site", "cross-site")],
            vec![
                ("origin", "https://app.example.com"),
                ("sec-fetch-site", "cross-site"),
            ],
        ] {
            assert!(!same_origin(public, &browser(&elsewhere)), "{elsewhere:?}");
        }
    }
}
