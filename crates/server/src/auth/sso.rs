//! Single sign-on: letting somebody in because a provider vouches for them.
//!
//! `/sso/login` sends a browser to one of the configured providers;
//! `/sso/callback` takes what that provider says about whoever came back,
//! resolves them to a row of `donat.auth_user` (creating it the first time),
//! and issues this engine's session for the one role that row resolves to.
//!
//! The run itself — `state`, PKCE, the flow cookie, the same-origin return
//! path — is [`super::flow`]'s. Every provider gets all of it; there is no
//! configuration that turns any of it off.
//!
//! What a provider says is only ever read from connections this engine opened
//! to it: the token endpoint and the endpoints the resulting access token
//! unlocks. Nothing a browser carries back, other than the one-time code, is
//! believed.

use std::collections::HashMap;

use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::Value as Json;

use super::claims::{self, Answer};
use super::config::{AuthConfig, Provider, ProviderKind};
use super::{Auth, LOG, flow, now_seconds, session, users};

/// The most pages of group memberships read for one sign-in. A directory
/// that answers with more is not paged through forever.
const MAX_GROUP_PAGES: usize = 50;

fn not_configured() -> Response {
    (
        StatusCode::NOT_FOUND,
        "single sign-on is not configured on this deployment",
    )
        .into_response()
}

/// A refusal. Every one clears the run, so a browser holding a `state` it
/// cannot finish does not keep failing the same way, and none sets a session.
///
/// A person arrives here by a navigation, not a fetch, so the refusal sends
/// them back to the login page with a code it can explain, rather than
/// leaving them on a bare line of text.
fn refuse(config: &AuthConfig, code: &'static str) -> Response {
    (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, format!("/login?error={code}")),
            (
                header::SET_COOKIE,
                flow::clearing_flow_cookie(config.cookie_secure),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
    )
        .into_response()
}

/// `GET /sso/login?provider=…&redirect=…` — start a sign-in.
///
/// `provider` may be left out when exactly one is configured.
pub async fn login(
    State(state): State<crate::state::SharedState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Some(sso) = &auth.config.sso else {
        return not_configured();
    };
    let provider = match params.get("provider").map(String::as_str) {
        Some(id) => auth.config.provider(id),
        None if sso.providers.len() == 1 => sso.providers.first(),
        None => None,
    };
    let Some(provider) = provider else {
        return (
            StatusCode::BAD_REQUEST,
            "name one of the configured providers in `provider`",
        )
            .into_response();
    };
    let authorization = flow::begin(
        &provider.authorization_endpoint,
        &provider.client_id,
        &auth.config.redirect_uri,
        &provider.scopes,
    );
    let redirect = flow::local_redirect(params.get("redirect").map(String::as_str));
    let cookie = flow::flow_cookie(
        &authorization.state,
        &authorization.verifier,
        &redirect,
        provider.id,
        now_seconds(),
        auth.config.cookie_secure,
    );
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, authorization.url),
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
    )
        .into_response()
}

/// `GET /sso/callback` — turn the provider's code into a user and a session.
pub async fn callback(
    State(state): State<crate::state::SharedState>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let Some(sso) = &auth.config.sso else {
        return not_configured();
    };
    let config = &auth.config;
    let cookie = flow::request_cookie(&headers, flow::flow_cookie_name(config.cookie_secure));
    let verified = match flow::verify_callback(&params, cookie.as_deref(), now_seconds()) {
        Ok(verified) => verified,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                [(
                    header::SET_COOKIE,
                    flow::clearing_flow_cookie(config.cookie_secure),
                )],
                error.message(),
            )
                .into_response();
        }
    };
    // The provider the run was started with, as the flow cookie recorded it.
    // A run for a provider that is no longer configured has nowhere to go.
    let Some(provider) = config.provider(&verified.provider) else {
        return refuse(config, "provider_unavailable");
    };

    // 1. What the provider says about whoever came back.
    let needs_groups = sso.role_mappings.is_some() || sso.required_group.is_some();
    let Some(answer) =
        provider_answer(&state.http, config, provider, &verified, needs_groups).await
    else {
        return refuse(config, "provider_unavailable");
    };

    // 2. Who that is, and whether they may sign in at all.
    let identity = match claims::identity(&answer.profile, &provider.attributes) {
        Ok(identity) => identity,
        Err(missing) => {
            tracing::warn!(
                target: LOG,
                "the provider's answer carries no `{}` to identify the user by",
                missing.attribute
            );
            return refuse(config, "no_identity");
        }
    };
    // Google says outright whether it has verified an address, and one it has
    // not is not an identity to act on.
    if provider.kind == ProviderKind::Google && identity.email_verified != Some(true) {
        tracing::info!(target: LOG, "sign-in refused: the provider has not verified the address");
        return refuse(config, "email_not_verified");
    }
    if let Some(allowed) = sso.allowed_email_domains.as_deref() {
        // "Only these domains" is a statement about whose address it is, so
        // an address the provider itself disowns does not satisfy it —
        // whichever provider says so.
        if identity.email_verified == Some(false) {
            tracing::info!(
                target: LOG,
                "sign-in refused: domains are restricted and the provider has not verified the address"
            );
            return refuse(config, "email_not_verified");
        }
        if let Err(reason) = claims::admit(&identity, Some(allowed)) {
            tracing::info!(target: LOG, "sign-in refused: {reason:?}");
            return refuse(config, "email_not_allowed");
        }
    }
    let group_claim = sso
        .role_mappings
        .as_ref()
        .map(|mappings| mappings.group_claim.as_str());
    if !claims::in_required_group(
        &claims::groups(&answer, group_claim),
        sso.required_group.as_deref(),
    ) {
        tracing::info!(target: LOG, "sign-in refused: not a member of the required group");
        return refuse(config, "not_in_group");
    }

    // 3. The row, and the role. A role is only ever one the deployment's
    //    metadata declares, read from the snapshot serving right now.
    let declared = super::declared_roles(&state).await;
    // The identity provider's SCIM role is issued only as its access key:
    // no single sign-on, default or group mapping gives it (ADR
    // api-surfaces/032).
    let provisioning = super::scim_role(&state).await;
    let is_role = |role: &str| declared.contains(role) && provisioning.as_deref() != Some(role);
    let from_provider = claims::provider_role(
        &answer,
        &provider.attributes,
        sso.role_mappings.as_ref(),
        &is_role,
    );
    let Some(mut client) = super::database(&state).await else {
        return refuse(config, "unavailable");
    };
    let decision = users::Decision {
        provider: provider.id,
        from_provider: from_provider.as_deref(),
    };
    // `assigned` is the role somebody gave the row here. A role the provider
    // gave it last time is not offered back: when the provider stops saying
    // it, it stops applying.
    let outcome = users::sign_in(&mut client, &identity, &decision, |assigned| {
        claims::session_role(
            from_provider.as_deref(),
            assigned,
            sso.default_role.as_deref(),
            &is_role,
        )
    })
    .await;
    let (user, role) = match outcome {
        Ok(users::Outcome::SignedIn { user, role }) => (user, role),
        Ok(users::Outcome::NoRole) => {
            tracing::info!(
                target: LOG,
                "sign-in refused: the user resolves to no role this deployment declares"
            );
            return refuse(config, "no_role");
        }
        Ok(users::Outcome::Blocked) => {
            tracing::info!(target: LOG, "sign-in refused: the user is blocked");
            return refuse(config, "blocked");
        }
        Err(error) => {
            // Never a session without a row: a sign-in that could not be
            // recorded did not happen.
            tracing::error!(target: LOG, "the sign-in could not be recorded: {error}");
            return refuse(config, "unavailable");
        }
    };

    // 4. The session, and its line in the journal.
    super::journal::record(
        &state,
        super::journal::Event::new(super::journal::Kind::SignInSso)
            .user(&user.user_id)
            .address(super::client_address(config, &headers, peer))
            .detail(serde_json::json!({ "provider": provider.id })),
    );
    finish(&state, auth, &user, &role, verified.redirect).await
}

async fn finish(
    state: &crate::state::SharedState,
    auth: &Auth,
    user: &users::User,
    role: &str,
    redirect: String,
) -> Response {
    // The row may just have changed under a session this replica remembered.
    auth.standings.forget(&user.user_id);
    // A single sign-on is never restricted to changing a password: the
    // provider vouched for the person, and no password was used.
    let cookie =
        super::session_cookie(state, auth, user, role, super::issue_time(user), false).await;
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, redirect),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        axum::response::AppendHeaders([
            (header::SET_COOKIE, cookie),
            (
                header::SET_COOKIE,
                flow::clearing_flow_cookie(auth.config.cookie_secure),
            ),
        ]),
    )
        .into_response()
}

/// Exchange the code and gather everything the provider says about who
/// signed in.
///
/// `None` for every failure, each logged with its cause and without the
/// provider's body, which may name the secret it rejected.
async fn provider_answer(
    http: &reqwest::Client,
    config: &AuthConfig,
    provider: &Provider,
    verified: &flow::VerifiedCallback,
    needs_groups: bool,
) -> Option<Answer> {
    let (form, authorization) = token_request(
        provider,
        &config.redirect_uri,
        &verified.code,
        &verified.verifier,
    );
    let mut request = http
        .post(&provider.token_endpoint)
        .header(header::ACCEPT, "application/json")
        .form(&form);
    if let Some(authorization) = authorization {
        request = request.header(header::AUTHORIZATION, authorization);
    }
    let tokens = read_json(request, "token endpoint").await?;
    let Some(access_token) = tokens
        .get("access_token")
        .and_then(Json::as_str)
        .filter(|token| !token.is_empty())
    else {
        tracing::warn!(target: LOG, "the token response carries no access_token");
        return None;
    };
    // Both tokens came back in the same response, over the connection this
    // engine opened to the token endpoint. They are read without checking a
    // signature because the transport already says who sent them — the case
    // OpenID Connect Core §3.1.3.7 lets a client rely on. A token a browser
    // handed over would not qualify, and none is ever read that way here.
    let id_claims = tokens
        .get("id_token")
        .and_then(Json::as_str)
        .and_then(session::unverified_claims);
    let access_claims = session::unverified_claims(access_token);

    let userinfo = read_json(
        http.get(&provider.userinfo_endpoint)
            .bearer_auth(access_token)
            .header(header::ACCEPT, "application/json"),
        "userinfo endpoint",
    )
    .await
    .filter(|claims| claims.as_object().is_some_and(|object| !object.is_empty()));
    // A provider whose userinfo endpoint is unreadable still said who signed
    // in, in the id token.
    let Some(profile) = userinfo.or_else(|| id_claims.clone()) else {
        tracing::warn!(
            target: LOG,
            "neither the userinfo endpoint nor an id_token says who signed in"
        );
        return None;
    };

    let mut tokens_claims: Vec<Json> = Vec::new();
    if let Some(mut id_claims) = id_claims {
        if provider.kind == ProviderKind::Microsoft {
            app_roles_as_roles(&mut id_claims);
        }
        tokens_claims.push(id_claims);
    }
    tokens_claims.extend(access_claims);

    // Microsoft does not put group memberships in a claim a deployment can
    // rely on; they are asked of the directory, and only when something is
    // going to be decided by them.
    let groups = match (&provider.graph_endpoint, needs_groups) {
        (Some(graph), true) => Some(directory_groups(http, graph, access_token).await?),
        _ => None,
    };

    Some(Answer {
        profile,
        tokens: tokens_claims,
        groups,
    })
}

/// Microsoft names an application's roles `roles` in current tokens and
/// `app_roles` in some older ones. Read both as `roles`.
fn app_roles_as_roles(id_claims: &mut Json) {
    let Some(object) = id_claims.as_object_mut() else {
        return;
    };
    if !object.contains_key("roles")
        && let Some(app_roles) = object.get("app_roles").cloned()
    {
        object.insert("roles".to_string(), app_roles);
    }
}

/// Send a request and read a JSON answer, or log why there is none.
async fn read_json(request: reqwest::RequestBuilder, what: &str) -> Option<Json> {
    match request.send().await {
        Ok(response) if response.status().is_success() => {
            match crate::upstream::read_json(response, crate::upstream::MAX_CONTROL_BODY_BYTES)
                .await
            {
                Ok(body) => Some(body),
                Err(error) => {
                    tracing::warn!(target: LOG, "{what} response rejected: {error}");
                    None
                }
            }
        }
        Ok(response) => {
            tracing::warn!(target: LOG, "{what} answered {}", response.status());
            None
        }
        Err(error) => {
            tracing::warn!(target: LOG, "{what} unreachable: {error}");
            None
        }
    }
}

/// The ids of every group and directory role somebody is a member of.
///
/// `None` when the directory cannot be read. Unlike a claim that is merely
/// absent, a lookup that failed is not "no groups": a sign-in whose role or
/// admission depends on groups is refused rather than decided on a guess.
async fn directory_groups(
    http: &reqwest::Client,
    graph: &str,
    access_token: &str,
) -> Option<Vec<String>> {
    let mut groups = Vec::new();
    let mut next = Some(format!("{graph}/me/memberOf"));
    let mut pages = 0;
    while let Some(url) = next.take() {
        // Paging follows links the directory hands back. They are followed
        // only while they stay on the directory this deployment named.
        if !within(graph, &url) {
            tracing::warn!(target: LOG, "the directory paged to another origin; stopping");
            return None;
        }
        if pages == MAX_GROUP_PAGES {
            tracing::warn!(
                target: LOG,
                "group memberships exceed {MAX_GROUP_PAGES} pages; the sign-in is refused"
            );
            return None;
        }
        pages += 1;
        let page = read_json(
            http.get(&url)
                .bearer_auth(access_token)
                .header(header::ACCEPT, "application/json"),
            "group lookup",
        )
        .await?;
        let (ids, link) = group_page(&page)?;
        groups.extend(ids);
        next = link;
    }
    Some(groups)
}

/// Whether `url` is on the same origin as `base` and under its path.
///
/// Compared as parsed URLs, not as text: `https://graph.example` is a prefix
/// of `https://graph.example.evil.test`, and the access token goes wherever
/// the link is followed.
fn within(base: &str, url: &str) -> bool {
    let (Ok(base), Ok(url)) = (url::Url::parse(base), url::Url::parse(url)) else {
        return false;
    };
    let base_path = base.path().trim_end_matches('/');
    base.origin() == url.origin()
        && url
            .path()
            .strip_prefix(base_path)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// One page of a membership listing: the ids on it, and the next page's link
/// when there is one. `None` when the page is not a listing at all — an error
/// body is not an empty list.
fn group_page(page: &Json) -> Option<(Vec<String>, Option<String>)> {
    let values = page.get("value")?.as_array()?;
    let ids = values
        .iter()
        .filter_map(|member| member.get("id").and_then(Json::as_str))
        .map(str::to_string)
        .collect();
    let next = page
        .get("@odata.nextLink")
        .and_then(Json::as_str)
        .map(str::to_string);
    Some((ids, next))
}

/// The form and, for a client authenticating with HTTP Basic, the
/// `Authorization` header of the code exchange.
///
/// A confidential client sends its secret in the header unless its provider
/// wants it in the body; a public one names itself in the body and is proven
/// by the PKCE verifier alone.
fn token_request(
    provider: &Provider,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> (Vec<(String, String)>, Option<String>) {
    let mut form = vec![
        ("grant_type".to_string(), "authorization_code".to_string()),
        ("code".to_string(), code.to_string()),
        ("redirect_uri".to_string(), redirect_uri.to_string()),
        ("code_verifier".to_string(), verifier.to_string()),
    ];
    match (&provider.client_secret, provider.include_client_id) {
        (Some(secret), false) => {
            return (
                form,
                Some(flow::basic_authorization(&provider.client_id, secret)),
            );
        }
        (Some(secret), true) => {
            form.push(("client_id".to_string(), provider.client_id.clone()));
            form.push(("client_secret".to_string(), secret.clone()));
        }
        (None, _) => form.push(("client_id".to_string(), provider.client_id.clone())),
    }
    (form, None)
}

#[cfg(test)]
mod tests {
    use super::super::config::{GENERIC, test_config};
    use super::*;
    use serde_json::json;

    fn generic(extra: &[(&str, &str)]) -> AuthConfig {
        let mut all = GENERIC.to_vec();
        all.extend_from_slice(extra);
        test_config(&all)
    }

    fn exchange(config: &AuthConfig, id: &str) -> (Vec<(String, String)>, Option<String>) {
        token_request(
            config.provider(id).expect("configured"),
            &config.redirect_uri,
            "the-code",
            "the-verifier",
        )
    }

    fn field<'a>(form: &'a [(String, String)], name: &str) -> Option<&'a str> {
        form.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn every_exchange_carries_the_code_the_verifier_and_the_registered_redirect() {
        let (form, _) = exchange(&generic(&[]), "generic");
        assert_eq!(field(&form, "grant_type"), Some("authorization_code"));
        assert_eq!(field(&form, "code"), Some("the-code"));
        assert_eq!(field(&form, "code_verifier"), Some("the-verifier"));
        assert_eq!(
            field(&form, "redirect_uri"),
            Some("https://app.example.com/sso/callback")
        );
    }

    #[test]
    fn a_public_client_names_itself_in_the_body_and_sends_no_secret() {
        let (form, authorization) = exchange(&generic(&[]), "generic");
        assert_eq!(field(&form, "client_id"), Some("client id"));
        assert_eq!(field(&form, "client_secret"), None);
        assert_eq!(authorization, None);
    }

    #[test]
    fn a_confidential_client_authenticates_in_the_header_by_default() {
        let (form, authorization) = exchange(
            &generic(&[("DONAT_SSO_GENERIC_CLIENT_SECRET", "s3cret/+")]),
            "generic",
        );
        assert_eq!(field(&form, "client_id"), None);
        assert_eq!(field(&form, "client_secret"), None);
        // base64("client+id:s3cret%2F%2B") — both halves form-urlencoded
        // before they are joined, so a `:` or a space in either survives.
        assert_eq!(
            authorization.as_deref(),
            Some("Basic Y2xpZW50K2lkOnMzY3JldCUyRiUyQg==")
        );
    }

    #[test]
    fn a_provider_that_wants_the_credentials_in_the_body_gets_them_there() {
        let (form, authorization) = exchange(
            &generic(&[
                ("DONAT_SSO_GENERIC_CLIENT_SECRET", "s3cret"),
                ("DONAT_SSO_GENERIC_INCLUDE_CLIENT_ID", "true"),
            ]),
            "generic",
        );
        assert_eq!(field(&form, "client_id"), Some("client id"));
        assert_eq!(field(&form, "client_secret"), Some("s3cret"));
        assert_eq!(authorization, None);
    }

    #[test]
    fn google_and_microsoft_take_their_credentials_in_the_body() {
        let config = test_config(&[
            ("DONAT_SSO_GOOGLE_CLIENT_ID", "g-client"),
            ("DONAT_SSO_GOOGLE_CLIENT_SECRET", "g-secret"),
            ("DONAT_SSO_MICROSOFT_CLIENT_ID", "m-client"),
            ("DONAT_SSO_MICROSOFT_CLIENT_SECRET", "m-secret"),
        ]);
        for (id, client, secret) in [
            ("google", "g-client", "g-secret"),
            ("microsoft", "m-client", "m-secret"),
        ] {
            let (form, authorization) = exchange(&config, id);
            assert_eq!(field(&form, "client_id"), Some(client));
            assert_eq!(field(&form, "client_secret"), Some(secret));
            assert_eq!(authorization, None);
        }
    }

    #[test]
    fn older_app_roles_are_read_as_roles_and_never_over_them() {
        let mut older = json!({ "app_roles": ["operator"] });
        app_roles_as_roles(&mut older);
        assert_eq!(older["roles"], json!(["operator"]));

        let mut current = json!({ "roles": ["auditor"], "app_roles": ["operator"] });
        app_roles_as_roles(&mut current);
        assert_eq!(current["roles"], json!(["auditor"]));

        let mut neither = json!({ "sub": "s" });
        app_roles_as_roles(&mut neither);
        assert!(neither.get("roles").is_none());
    }

    #[test]
    fn a_membership_page_yields_its_ids_and_the_next_link() {
        let page = json!({
            "value": [
                { "@odata.type": "#microsoft.graph.group", "id": "group-1" },
                { "@odata.type": "#microsoft.graph.directoryRole", "id": "role-1" },
                { "displayName": "no id" }
            ],
            "@odata.nextLink": "https://graph.example/v1.0/me/memberOf?$skiptoken=x"
        });
        assert_eq!(
            group_page(&page),
            Some((
                vec!["group-1".to_string(), "role-1".to_string()],
                Some("https://graph.example/v1.0/me/memberOf?$skiptoken=x".to_string())
            ))
        );
        assert_eq!(
            group_page(&json!({ "value": [] })),
            Some((Vec::new(), None))
        );
    }

    #[test]
    fn a_paging_link_is_followed_only_on_the_directory_that_was_named() {
        let graph = "https://graph.example/v1.0";
        assert!(within(
            graph,
            "https://graph.example/v1.0/me/memberOf?$skiptoken=x"
        ));
        assert!(within(graph, "https://graph.example/v1.0"));
        for elsewhere in [
            "https://graph.example.evil.test/v1.0/me/memberOf",
            "https://graph.example/v1.0evil/me/memberOf",
            "https://graph.example/other/me/memberOf",
            "http://graph.example/v1.0/me/memberOf",
            "https://graph.example:8443/v1.0/me/memberOf",
            "not a url",
        ] {
            assert!(!within(graph, elsewhere), "{elsewhere}");
        }
        // A directory named without a path is its whole origin, and no more.
        assert!(within(
            "https://graph.example",
            "https://graph.example/me/memberOf"
        ));
        assert!(!within(
            "https://graph.example",
            "https://graph.example.evil.test/me"
        ));
    }

    #[test]
    fn an_error_body_is_not_an_empty_membership_list() {
        assert_eq!(
            group_page(&json!({ "error": { "code": "InvalidAuthenticationToken" } })),
            None
        );
        assert_eq!(group_page(&json!({ "value": "nope" })), None);
        assert_eq!(group_page(&json!(null)), None);
    }
}
