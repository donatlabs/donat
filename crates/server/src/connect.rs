//! A person connects their own account at a company MCP server
//! (ADR api-surfaces/033), or at a connector instance's provider (ADR
//! declarative-saas/102).
//!
//! A connector instance whose `config.oauth2` says `holder: person` and
//! `connect: person` is connected through exactly these routes, under its
//! own name — upstream and connector instance names never coincide — and the
//! browser lands on the panel's Connections screen instead of its Servers
//! screen. Everything below holds for it as written for an upstream.
//!
//! An upstream whose `credential.oauth2` says `connect: person` is connected
//! by each person, signed in to the engine in their browser, instead of by an
//! operator running `donat connector authorize --holder` for them:
//!
//! - `GET /connect/<upstream>` writes nothing. It is the address an agent's
//!   client sends its person to (URL-mode elicitation): signed in, the browser
//!   is sent on to the panel's page that names the person and the upstream and
//!   asks them to confirm; nobody signed in is sent to sign in, and back.
//! - `POST /connect/<upstream>`, the form on that page, starts the
//!   authorization **for whoever is signed in** — person and tenant read from
//!   the engine's own session, the way a call reads them — from a page on this
//!   origin only. One flow per person and upstream is pending at a time. The
//!   browser goes to the provider with PKCE (S256) and a fresh `state`.
//! - `GET /connect/<upstream>/callback` finishes it: the `state` must be one
//!   issued to the person signed in now, for this upstream, unused and under
//!   ten minutes old. The code is exchanged with the verifier kept for it, and
//!   the token is stored for that person — the row the operator's command
//!   would write, through the same function.
//! - `POST /connect/<upstream>/disconnect` removes the signed-in person's own
//!   row, from a page on this origin only, after telling the provider when it
//!   publishes a revocation endpoint.
//!
//! Starting is a POST from a page that names the person because a GET that
//! started a flow could be fired by any site at a signed-in visitor: with a
//! provider that skips consent, a stranger's account could be bound to their
//! calls, or a person who disconnected on purpose silently reconnected.
//!
//! What these routes can write is one row whose holder is the signed-in
//! person, at the provider, client, scopes and redirect the deployment
//! declared. They cannot name a holder, a provider or a scope, never touch a
//! deployment's row or a connector's, and never show a token or a code. A
//! deployment that declares no `connect: person` mounts none of them, and
//! ADR declarative-saas/041's refusal of a route that accepts a code holds
//! for it unchanged.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use donat_metadata::Metadata;
use donat_metadata::upstreams::{CREDENTIAL_CONNECTOR, McpUpstream, connect_path};
use donat_metadata::{ConnectorInstance, ConnectorOauth2};
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use serde_json::json;

use crate::auth::journal::{self, Event, Kind};
use crate::credentials::authorize::{self, AuthorizeError, RedirectedCode};
use crate::credentials::declaration::Holder;
use crate::credentials::keys::CredentialIdentity;
use crate::credentials::runtime::CredentialRuntime;
use crate::credentials::store;
use crate::state::SharedState;

/// How long a started connection waits for the provider to send the person
/// back.
pub const PENDING_MINUTES: i64 = 10;

/// How long a token exchange or a database checkout of these routes gets.
const BUDGET: Duration = Duration::from_secs(30);

/// How long telling the provider about a disconnection may take: it is a
/// courtesy, and the row goes either way.
const REVOCATION_BUDGET: Duration = Duration::from_secs(10);

/// The panel screen a finished or refused connection to an upstream lands on.
const SERVERS_SCREEN: &str = "/agent/servers";

/// The panel screen a finished or refused connection to a connector
/// instance lands on.
const CONNECTIONS_SCREEN: &str = "/agent/connections";

/// The name a refusal no signed-in person caused is counted under, per
/// client network, before it is journaled.
const JOURNAL_ROUTE: &str = "connect";

/// Whether any upstream or connector instance lets a person connect their
/// own account — and so whether the routes are mounted at all.
pub fn declared(metadata: &Metadata) -> bool {
    metadata.mcp.upstreams.iter().any(connected_by_person)
        || metadata
            .connectors
            .iter()
            .any(|instance| connector_connected_by_person(instance).is_some())
}

/// The `config.oauth2` of a connector instance a person connects their own
/// account at.
fn connector_connected_by_person(instance: &ConnectorInstance) -> Option<&ConnectorOauth2> {
    instance
        .config
        .oauth2
        .as_ref()
        .filter(|oauth2| oauth2.per_person() && oauth2.connected_by_person())
}

fn connected_by_person(upstream: &McpUpstream) -> bool {
    upstream
        .credential
        .oauth2()
        .is_some_and(|oauth2| oauth2.connected_by_person())
}

/// Why the deployment may not start as configured: a `connect: person`
/// upstream needs the engine's own sign-in — the browser session the routes
/// read the person from — and must have registered the engine's own callback
/// with the provider as its redirect. `donat validate` says the same.
pub fn boot_problem(metadata: &Metadata, auth: Option<&crate::auth::AuthConfig>) -> Option<String> {
    for upstream in metadata.mcp.upstreams.iter() {
        let Some(oauth2) = upstream
            .credential
            .oauth2()
            .filter(|oauth2| oauth2.connected_by_person())
        else {
            continue;
        };
        let Some(auth) = auth else {
            return Some(format!(
                "upstreams[{}] lets each person connect their own account (connect: person), which needs the engine's own sign-in: set DONAT_AUTH_PUBLIC_URL and DONAT_AUTH_SESSION_KEY",
                upstream.name
            ));
        };
        let expected = format!(
            "{}{}/callback",
            auth.public_url,
            connect_path(&upstream.name)
        );
        if oauth2.redirect_uri != expected {
            return Some(format!(
                "upstreams[{}].credential.oauth2.redirect_uri must be `{expected}` with connect: person: the provider sends the person back to the engine's own callback",
                upstream.name
            ));
        }
    }
    for instance in &metadata.connectors {
        let Some(oauth2) = connector_connected_by_person(instance) else {
            continue;
        };
        let Some(auth) = auth else {
            return Some(format!(
                "connectors[{}] lets each person connect their own account (connect: person), which needs the engine's own sign-in: set DONAT_AUTH_PUBLIC_URL and DONAT_AUTH_SESSION_KEY",
                instance.name
            ));
        };
        let expected = format!(
            "{}{}/callback",
            auth.public_url,
            connect_path(&instance.name)
        );
        if oauth2.redirect_uri != expected {
            return Some(format!(
                "connectors[{}].config.oauth2.redirect_uri must be `{expected}` with connect: person: the provider sends the person back to the engine's own callback",
                instance.name
            ));
        }
    }
    None
}

/// What a person connects their own account at: an upstream, or a
/// connector instance.
struct Target {
    /// The runtime its credential is read through.
    runtime: Arc<CredentialRuntime>,
    /// The connector its rows are kept under: `mcp` for an upstream, the
    /// module for a connector instance.
    connector: String,
    /// The panel screen the browser lands on.
    screen: &'static str,
    /// The key its name is journaled under.
    noun: &'static str,
}

/// The upstream or connector instance `name`, when a person may connect
/// their own account at it.
async fn target(state: &SharedState, name: &str) -> Option<Target> {
    let engine = state.engine_snapshot().await;
    if engine
        .metadata
        .mcp
        .upstreams
        .iter()
        .any(|upstream| upstream.name == name && connected_by_person(upstream))
    {
        return Some(Target {
            runtime: state.connectors.upstream_credentials(name).cloned()?,
            connector: CREDENTIAL_CONNECTOR.to_owned(),
            screen: SERVERS_SCREEN,
            noun: "upstream",
        });
    }
    let instance = engine.metadata.connectors.iter().find(|instance| {
        instance.name == name && connector_connected_by_person(instance).is_some()
    })?;
    let runtime = state.connectors.credentials().cloned()?;
    runtime.per_person(name).then(|| Target {
        runtime,
        connector: instance.module.clone(),
        screen: CONNECTIONS_SCREEN,
        noun: "connector_instance",
    })
}

/// The person signed in to the engine in this browser, when somebody is: a
/// session the person signed in for themselves, presented as the cookie —
/// never an application's or a key's, and never a bearer header.
async fn signed_in(state: &SharedState, headers: &HeaderMap) -> Option<crate::auth::OwnSession> {
    if headers.contains_key(header::AUTHORIZATION) {
        return None;
    }
    match crate::auth::resolve(state, headers, None, false).await {
        Some(Ok(own)) if crate::auth::signed_in_for_themselves(&own) => Some(own),
        _ => None,
    }
}

/// Whether the request says it came from a page on this deployment: an
/// `Origin` naming the engine's public URL, exactly.
fn from_this_origin(state: &SharedState, headers: &HeaderMap) -> bool {
    let Some(auth) = state.auth.as_ref() else {
        return false;
    };
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        == Some(auth.config.public_url.as_str())
}

/// The holder the signed-in person is at `upstream`: their id and tenant, read
/// from their session exactly as a call reads them.
async fn holder(
    state: &SharedState,
    runtime: &CredentialRuntime,
    upstream: &str,
    own: &crate::auth::OwnSession,
) -> Option<Holder> {
    let var = |name: &str| own.vars.get(&name.to_ascii_lowercase()).cloned();
    match crate::mcp::gateway::person_holder(state, runtime, upstream, &var, BUDGET).await {
        Ok(holder @ Holder::Person { .. }) => Some(holder),
        _ => None,
    }
}

/// A `303 See Other` to `location`, never cached and carrying no referrer: the
/// callback's address holds a code.
fn see_other(location: &str) -> Response {
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, location.to_string()),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::REFERRER_POLICY, "no-referrer".to_string()),
        ],
    )
        .into_response()
}

/// The panel screen `screen`, with one `key=value` of what happened.
fn to_screen(screen: &str, key: &str, value: &str) -> Response {
    let value: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
    see_other(&format!("{screen}?{key}={value}"))
}

/// Sign in, then come back to the start of connecting `upstream`.
fn to_sign_in(upstream: &str) -> Response {
    let back: String =
        url::form_urlencoded::byte_serialize(connect_path(upstream).as_bytes()).collect();
    see_other(&format!("/login?redirect={back}"))
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

fn refusal(status: StatusCode, error: &str, message: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(json!({ "error": error, "message": message })),
    )
        .into_response()
}

/// Who a step is journaled under: the person signed in, if anybody; else the
/// client network a refusal nobody signed in caused is counted against.
struct Caller {
    own: Option<crate::auth::OwnSession>,
    address: Option<String>,
}

impl Caller {
    async fn of(state: &SharedState, headers: &HeaderMap, peer: SocketAddr) -> Self {
        Caller {
            own: signed_in(state, headers).await,
            address: state
                .auth
                .as_ref()
                .map(|auth| crate::auth::client_address(&auth.config, headers, peer)),
        }
    }

    /// One journal row, with no token, code or state in it. A refusal no
    /// signed-in person caused is journaled a bounded number of times per
    /// client network ([`crate::auth::Auth::may_journal_anonymous`]), as the
    /// login journals a refused sign-in: anybody can cause one, as often as
    /// they like.
    fn record(&self, state: &SharedState, kind: Kind, detail: serde_json::Value) {
        if self.own.is_none() {
            let network = self
                .address
                .as_deref()
                .map(crate::auth::client_network)
                .unwrap_or_default();
            let allowed = state
                .auth
                .as_ref()
                .is_some_and(|auth| auth.may_journal_anonymous(JOURNAL_ROUTE, &network));
            if !allowed {
                return;
            }
        }
        let mut event = Event::new(kind).detail(detail);
        if let Some(own) = &self.own {
            event = event.user(&own.user_id);
        }
        if let Some(address) = &self.address {
            event = event.address(address.clone());
        }
        journal::record(state, event);
    }

    fn refused(&self, state: &SharedState, noun: &str, name: &str, step: &str, reason: &str) {
        self.record(
            state,
            Kind::UpstreamConnectRefused,
            json!({ noun: name, "step": step, "reason": reason }),
        );
    }
}

/// What a pending connection's verifier is sealed under: the connector, the
/// upstream or instance, the state's hash and the holder, so a sealed
/// verifier lifted into another row does not open.
fn pending_identity(
    source: &str,
    connector: &str,
    upstream: &str,
    state_hash: &[u8],
    holder: &Holder,
) -> CredentialIdentity {
    let (holder_tenant, person) = holder.columns();
    CredentialIdentity {
        source: source.to_owned(),
        connector: connector.to_owned(),
        instance: upstream.to_owned(),
        subject: "upstream_connect".to_owned(),
        token_origin: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(state_hash),
        holder_tenant: holder_tenant.to_owned(),
        holder: person.to_owned(),
    }
}

fn state_hash(state: &str) -> Vec<u8> {
    digest(&SHA256, state.as_bytes()).as_ref().to_vec()
}

async fn checkout(runtime: &CredentialRuntime) -> Option<deadpool_postgres::Client> {
    tokio::time::timeout(BUDGET, runtime.pool().get())
        .await
        .ok()?
        .ok()
}

/// `GET /connect/{upstream}`: writes nothing. Signed in, on to the panel's
/// page that asks the person to confirm; nobody signed in, to sign in first.
pub async fn ask(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(upstream): Path<String>,
) -> Response {
    let Some(target) = target(&state, &upstream).await else {
        return not_found();
    };
    let caller = Caller::of(&state, &headers, peer).await;
    if caller.own.is_none() {
        caller.refused(&state, target.noun, &upstream, "ask", "signed_out");
        return to_sign_in(&upstream);
    }
    to_screen(target.screen, "confirm", &upstream)
}

/// `POST /connect/{upstream}`: start connecting, for the person signed in,
/// from a page on this origin.
pub async fn start(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(upstream): Path<String>,
) -> Response {
    let Some(target) = target(&state, &upstream).await else {
        return not_found();
    };
    let runtime = &target.runtime;
    let caller = Caller::of(&state, &headers, peer).await;
    if !from_this_origin(&state, &headers) {
        caller.refused(&state, target.noun, &upstream, "start", "cross_origin");
        return refusal(
            StatusCode::FORBIDDEN,
            "cross_origin",
            "connect from a page on this deployment",
        );
    }
    let Some(own) = caller.own.as_ref() else {
        caller.refused(&state, target.noun, &upstream, "start", "signed_out");
        return to_sign_in(&upstream);
    };
    let refused = |reason: &str| {
        caller.refused(&state, target.noun, &upstream, "start", reason);
        to_screen(target.screen, "connect_error", reason)
    };
    let Some(holder) = holder(&state, runtime, &upstream, own).await else {
        return refused("not_a_person");
    };
    let Some(declaration) = runtime.declaration(&upstream) else {
        return not_found();
    };
    let Some(mut client) = checkout(runtime).await else {
        return refused("unavailable");
    };
    let request = authorize::begin(declaration);
    let hash = state_hash(&request.state);
    let sealed = runtime.key().seal(
        &pending_identity(
            runtime.source(),
            &target.connector,
            &upstream,
            &hash,
            &holder,
        ),
        request.verifier().as_bytes(),
    );
    let (holder_tenant, person) = holder.columns();
    // One pending flow per person and upstream: starting again replaces the
    // one before, in the transaction that writes the new one.
    let written = async {
        let transaction = client.transaction().await?;
        transaction
            .execute(
                "DELETE FROM donat.upstream_connect
                 WHERE expires_at <= now()
                    OR (source = $1 AND upstream = $2 AND holder = $3 AND holder_tenant = $4)",
                &[&runtime.source(), &upstream, &person, &holder_tenant],
            )
            .await?;
        transaction
            .execute(
                "INSERT INTO donat.upstream_connect
                   (state_hash, source, upstream, holder, holder_tenant, verifier, expires_at)
                 VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(mins => $7::int))",
                &[
                    &hash,
                    &runtime.source(),
                    &upstream,
                    &person,
                    &holder_tenant,
                    &sealed,
                    &(PENDING_MINUTES as i32),
                ],
            )
            .await?;
        transaction.commit().await
    }
    .await;
    if written.is_err() {
        return refused("unavailable");
    }
    caller.record(
        &state,
        Kind::UpstreamConnectStarted,
        json!({ target.noun: upstream }),
    );
    see_other(&request.url)
}

/// What the provider sent the person back with.
#[derive(Debug, Deserialize)]
pub struct Returned {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// `GET /connect/{upstream}/callback`.
pub async fn callback(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(upstream): Path<String>,
    Query(returned): Query<Returned>,
) -> Response {
    let Some(target) = target(&state, &upstream).await else {
        return not_found();
    };
    let runtime = &target.runtime;
    let caller = Caller::of(&state, &headers, peer).await;
    let refused = |reason: &str| {
        caller.refused(&state, target.noun, &upstream, "callback", reason);
        to_screen(target.screen, "connect_error", reason)
    };
    let Some(signed) = caller.own.as_ref() else {
        return refused("signed_out");
    };
    let Some(holder) = holder(&state, runtime, &upstream, signed).await else {
        return refused("not_a_person");
    };
    let Some(declaration) = runtime.declaration(&upstream) else {
        return not_found();
    };
    let Some(mut client) = checkout(runtime).await else {
        return refused("unavailable");
    };
    let Some(state_value) = returned.state.as_deref().filter(|value| !value.is_empty()) else {
        return refused("invalid_state");
    };
    let hash = state_hash(state_value);
    let (holder_tenant, person) = holder.columns();
    // Spent by the statement that reads it, and only by the person it was
    // issued to, for this upstream, in time: another person presenting it
    // reads nothing and spends nothing.
    let pending = async {
        client
            .execute(
                "DELETE FROM donat.upstream_connect WHERE expires_at <= now()",
                &[],
            )
            .await?;
        client
            .query_opt(
                "DELETE FROM donat.upstream_connect
                 WHERE state_hash = $1 AND source = $2 AND upstream = $3
                   AND holder = $4 AND holder_tenant = $5 AND expires_at > now()
                 RETURNING verifier",
                &[&hash, &runtime.source(), &upstream, &person, &holder_tenant],
            )
            .await
    }
    .await;
    let sealed: Vec<u8> = match pending {
        Ok(Some(row)) => row.get(0),
        Ok(None) => return refused("invalid_state"),
        Err(_) => return refused("unavailable"),
    };
    // The state is checked before what the redirect says, so a page that is
    // not this flow cannot choose the words the panel shows.
    if let Some(error) = &returned.error {
        return refused(&format!(
            "provider_{}",
            authorize::sanitize_error_code(error)
        ));
    }
    let Some(code) = returned.code.filter(|code| !code.is_empty()) else {
        return refused("missing_code");
    };
    let verifier = match runtime
        .key()
        .open(
            &pending_identity(
                runtime.source(),
                &target.connector,
                &upstream,
                &hash,
                &holder,
            ),
            &sealed,
        )
        .ok()
        .and_then(|opened| opened.expose_str().ok().map(str::to_owned))
    {
        Some(verifier) => verifier,
        None => return refused("invalid_state"),
    };
    let written = authorize::complete_for(
        &mut client,
        runtime.key(),
        declaration,
        runtime.exchange(),
        &RedirectedCode::returned(code, verifier),
        None,
        &holder,
        BUDGET,
    )
    .await;
    match written {
        Ok(_) => {
            caller.record(
                &state,
                Kind::UpstreamConnected,
                json!({ target.noun: upstream }),
            );
            to_screen(target.screen, "connected", &upstream)
        }
        Err(error) => refused(match &error {
            AuthorizeError::ScopeShortfall { .. } => "scope_shortfall",
            AuthorizeError::AnotherAccountAuthorized { .. } => "another_account",
            AuthorizeError::ForeignTokenOrigin { .. } => "foreign_token_origin",
            AuthorizeError::UnknownSubject => "unknown_subject",
            AuthorizeError::Exchange(failure) => failure.code,
            _ => "connect_failed",
        }),
    }
}

/// `POST /connect/{upstream}/disconnect`.
pub async fn disconnect(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(upstream): Path<String>,
) -> Response {
    let Some(target) = target(&state, &upstream).await else {
        return not_found();
    };
    let runtime = &target.runtime;
    let caller = Caller::of(&state, &headers, peer).await;
    // A page on this origin, and saying so: a request that names no origin,
    // or another, is not the person's own screen.
    if !from_this_origin(&state, &headers) {
        caller.refused(&state, target.noun, &upstream, "disconnect", "cross_origin");
        return refusal(
            StatusCode::FORBIDDEN,
            "cross_origin",
            "disconnect from a page on this deployment",
        );
    }
    let Some(own) = caller.own.as_ref() else {
        caller.refused(&state, target.noun, &upstream, "disconnect", "signed_out");
        return refusal(
            StatusCode::UNAUTHORIZED,
            "not_signed_in",
            "sign in to disconnect your account",
        );
    };
    let Some(holder) = holder(&state, runtime, &upstream, own).await else {
        caller.refused(&state, target.noun, &upstream, "disconnect", "not_a_person");
        return refusal(
            StatusCode::FORBIDDEN,
            "not_a_person",
            "this session names no person who could hold an account",
        );
    };
    let Some(client) = checkout(runtime).await else {
        return refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "the credential store could not be reached",
        );
    };
    revoke_at_provider(runtime, &client, &target.connector, &upstream, &holder).await;
    let (holder_tenant, person) = holder.columns();
    match store::delete_holder(
        &**client,
        runtime.source(),
        &target.connector,
        &upstream,
        holder_tenant,
        person,
    )
    .await
    {
        Ok(removed) => {
            caller.record(
                &state,
                Kind::UpstreamDisconnected,
                json!({ target.noun: upstream, "removed": removed }),
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Err(_) => refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "the credential store could not be reached",
        ),
    }
}

/// Tell the provider the person's refresh token is no longer wanted, when it
/// publishes a revocation endpoint — best-effort, bounded, and before the row
/// goes, as `donat connector credentials revoke` does. Nothing here can keep
/// the row: a provider that refuses or does not answer is the provider's to
/// expire.
async fn revoke_at_provider(
    runtime: &CredentialRuntime,
    client: &tokio_postgres::Client,
    connector: &str,
    upstream: &str,
    holder: &Holder,
) {
    let Some(declaration) = runtime
        .declaration(upstream)
        .filter(|declaration| declaration.revocation_endpoint.is_some())
    else {
        return;
    };
    let (holder_tenant, person) = holder.columns();
    let Ok(subjects) = store::subjects_of(
        client,
        runtime.source(),
        connector,
        upstream,
        holder_tenant,
        person,
    )
    .await
    else {
        return;
    };
    for subject in subjects {
        let identity = declaration.identity_for(&subject, holder);
        let Ok(Some(row)) = store::read(client, &identity).await else {
            continue;
        };
        let Some(sealed) = row.refresh_token_sealed.as_ref() else {
            continue;
        };
        let Ok(token) = runtime.key().open(&identity, sealed) else {
            continue;
        };
        if let Ok(token) = token.expose_str() {
            let _ = authorize::revoke_at_provider(declaration, token, REVOCATION_BUDGET).await;
        }
    }
}

/// Where a person connects their own account at the connector instance
/// `instance`, when they may: the engine's public URL plus [`connect_path`].
pub fn connector_connect_url(
    state: &crate::state::AppState,
    metadata: &Metadata,
    instance: &str,
) -> Option<String> {
    metadata
        .connectors
        .iter()
        .find(|candidate| candidate.name == instance)
        .and_then(connector_connected_by_person)?;
    let auth = state.auth.as_ref()?;
    Some(format!(
        "{}{}",
        auth.config.public_url,
        connect_path(instance)
    ))
}

/// Where a person connects their own account at `upstream`, when they may:
/// the engine's public URL plus [`connect_path`].
pub fn connect_url(state: &crate::state::AppState, upstream: &McpUpstream) -> Option<String> {
    if !connected_by_person(upstream) {
        return None;
    }
    let auth = state.auth.as_ref()?;
    Some(format!(
        "{}{}",
        auth.config.public_url,
        connect_path(&upstream.name)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(oauth2_extra: &str, redirect: &str) -> Metadata {
        let mut metadata: Metadata = serde_yaml::from_str("version: 3\n").unwrap();
        metadata.mcp = serde_yaml::from_str(&format!(
            "upstreams:\n  - name: jira\n    url: https://mcp.example.com/mcp\n    transport: streamable_http\n    credential:\n      oauth2:\n        holder: person\n{oauth2_extra}        authorization_endpoint: https://a.example/authorize\n        token_endpoint: https://a.example/token\n        redirect_uri: {redirect}\n        client_id: {{ value_from_env: X }}\n        scopes: [read]\n    tools: []\n"
        ))
        .unwrap();
        metadata
    }

    fn auth() -> crate::auth::AuthConfig {
        crate::auth::AuthConfig::from_lookup(|name| match name {
            "DONAT_AUTH_PUBLIC_URL" => Some("https://ops.example.com".to_owned()),
            "DONAT_AUTH_SESSION_KEY" => {
                Some("a-session-signing-key-of-enough-length-0123456789".to_owned())
            }
            _ => None,
        })
        .expect("the login configures")
        .expect("the login is configured")
    }

    #[test]
    fn connecting_by_person_needs_the_engines_login_and_its_own_callback() {
        let good = metadata(
            "        connect: person\n",
            "https://ops.example.com/connect/jira/callback",
        );
        assert!(declared(&good));
        assert_eq!(boot_problem(&good, Some(&auth())), None);
        assert_eq!(
            boot_problem(&good, None).as_deref(),
            Some(
                "upstreams[jira] lets each person connect their own account (connect: person), which needs the engine's own sign-in: set DONAT_AUTH_PUBLIC_URL and DONAT_AUTH_SESSION_KEY"
            )
        );
        let elsewhere = metadata(
            "        connect: person\n",
            "https://ops.example.com/oauth/jira",
        );
        assert_eq!(
            boot_problem(&elsewhere, Some(&auth())).as_deref(),
            Some(
                "upstreams[jira].credential.oauth2.redirect_uri must be `https://ops.example.com/connect/jira/callback` with connect: person: the provider sends the person back to the engine's own callback"
            )
        );
        // An operator-connected upstream asks nothing of the login.
        let operator = metadata("", "https://ops.example.com/oauth/jira");
        assert!(!declared(&operator));
        assert_eq!(boot_problem(&operator, None), None);
    }

    fn connector_metadata(oauth2_extra: &str, redirect: &str) -> Metadata {
        serde_yaml::from_str(&format!(
            "version: 3\nconnectors:\n  - name: crm\n    module: http\n    config:\n      oauth2:\n{oauth2_extra}        authorization_endpoint: https://a.example/authorize\n        token_endpoint: https://a.example/token\n        redirect_uri: {redirect}\n        client_id: {{ value_from_env: X }}\n        scopes: [read]\n"
        ))
        .unwrap()
    }

    /// A connector instance a person connects themselves needs what an
    /// upstream does (ADR declarative-saas/102), and says so in its own name.
    #[test]
    fn a_connector_instance_connected_by_person_needs_the_login_and_its_own_callback() {
        let good = connector_metadata(
            "        holder: person\n        connect: person\n",
            "https://ops.example.com/connect/crm/callback",
        );
        assert!(declared(&good));
        assert_eq!(boot_problem(&good, Some(&auth())), None);
        assert_eq!(
            boot_problem(&good, None).as_deref(),
            Some(
                "connectors[crm] lets each person connect their own account (connect: person), which needs the engine's own sign-in: set DONAT_AUTH_PUBLIC_URL and DONAT_AUTH_SESSION_KEY"
            )
        );
        let elsewhere = connector_metadata(
            "        holder: person\n        connect: person\n",
            "https://ops.example.com/oauth/crm",
        );
        assert_eq!(
            boot_problem(&elsewhere, Some(&auth())).as_deref(),
            Some(
                "connectors[crm].config.oauth2.redirect_uri must be `https://ops.example.com/connect/crm/callback` with connect: person: the provider sends the person back to the engine's own callback"
            )
        );
        // Held per person and connected by an operator, or held by the
        // deployment: no route, and nothing asked of the login.
        for extra in ["        holder: person\n", ""] {
            let operator = connector_metadata(extra, "https://ops.example.com/oauth/crm");
            assert!(!declared(&operator), "{extra}");
            assert_eq!(boot_problem(&operator, None), None, "{extra}");
        }
    }

    #[test]
    fn a_pending_verifier_is_bound_to_its_state_and_its_holder() {
        let key = crate::credentials::keys::SealingKey::from_base64(
            &crate::credentials::keys::SealingKey::generate_base64_for_tests(),
        )
        .unwrap();
        let alice = Holder::Person {
            tenant: String::new(),
            person: "alice".to_owned(),
        };
        let bob = Holder::Person {
            tenant: String::new(),
            person: "bob".to_owned(),
        };
        let hash = state_hash("state-1");
        let sealed = key.seal(
            &pending_identity("default", "mcp", "jira", &hash, &alice),
            b"verifier",
        );
        assert!(
            key.open(
                &pending_identity("default", "mcp", "jira", &hash, &alice),
                &sealed
            )
            .is_ok()
        );
        for foreign in [
            pending_identity("default", "mcp", "jira", &hash, &bob),
            pending_identity("default", "mcp", "wiki", &hash, &alice),
            pending_identity("default", "http", "jira", &hash, &alice),
            pending_identity("default", "mcp", "jira", &state_hash("state-2"), &alice),
        ] {
            assert!(key.open(&foreign, &sealed).is_err());
        }
    }
}
