//! What a deployment says to turn the engine's own login on.
//!
//! Flat variables, one fact each, in the shape the rest of this engine's
//! configuration has. `DONAT_AUTH_SESSION_KEY` is what turns the login on:
//! everything else either has a default or is required by name, and a value
//! the engine cannot honor stops the boot rather than producing a sign-in
//! nobody can explain.
//!
//! `DONAT_AUTH_*` is about the login as a whole — where it is served, how a
//! session is signed, whether a password is a way in. `DONAT_SSO_*` is about
//! single sign-on: which providers, and how what they say becomes a role.

use serde_json::Value as Json;

/// The cookie a session is written to on a plain-HTTP stand.
pub const SESSION_COOKIE: &str = "donat_session";
/// And over HTTPS. The `__Host-` prefix makes a browser refuse the cookie
/// unless it is `Secure`, host-only and set for `/` — so a sibling subdomain
/// cannot plant a session of its own choosing under this name.
pub const SECURE_SESSION_COOKIE: &str = "__Host-donat_session";

/// A signing key shorter than this is refused. HS256 is only as strong as its
/// key, and this key is the only thing standing between a caller and a
/// session for any role.
const MIN_SESSION_KEY_BYTES: usize = 32;

const DEFAULT_SESSION_SECONDS: u64 = 24 * 60 * 60;
/// What a session handed to an application lives by default. An application
/// renews with its refresh token without asking anybody, so its session can be
/// short: a token copied out of one is worth an hour, not a day.
const DEFAULT_APPLICATION_SESSION_SECONDS: u64 = 60 * 60;
const MIN_SESSION_SECONDS: u64 = 60;
const MAX_SESSION_SECONDS: u64 = 30 * 24 * 60 * 60;

const DEFAULT_PASSWORD_MIN_LENGTH: usize = 8;
/// Where a password's breach screening asks, unless a deployment says
/// otherwise: the public k-anonymity range service, asked for the first five
/// characters of a SHA-1 and nothing more.
pub const DEFAULT_BREACH_API: &str = "https://api.pwnedpasswords.com/range";
/// Longer than any passphrase, short enough that hashing one is not a way to
/// keep the engine busy.
pub const PASSWORD_MAX_LENGTH: usize = 1024;

/// Every variable this module reads besides the key that turns it on. A
/// deployment that sets one of them without that key has written a
/// configuration that does nothing, and is told so.
const VARIABLES: &[&str] = &[
    "DONAT_AUTH_PUBLIC_URL",
    "DONAT_AUTH_SESSION_DURATION",
    "DONAT_AUTH_APPLICATION_SESSION_DURATION",
    "DONAT_AUTH_PASSWORD",
    "DONAT_AUTH_PASSWORD_MIN_LENGTH",
    "DONAT_AUTH_PASSWORD_REQUIRE",
    "DONAT_AUTH_PASSWORD_BREACH_CHECK",
    "DONAT_AUTH_PASSWORD_BREACH_API",
    "DONAT_AUTH_SIGNUP_ROLE",
    "DONAT_AUTH_RECOVERY",
    "DONAT_AUTH_CLIENT_IP_HEADER",
    "DONAT_AUTH_ALLOWED_CLIENTS",
    "DONAT_SSO_ALLOWED_EMAIL_DOMAINS",
    "DONAT_SSO_DEFAULT_ROLE",
    "DONAT_SSO_ROLE_MAPPINGS",
    "DONAT_SSO_REQUIRED_GROUP",
    "DONAT_SSO_GOOGLE_CLIENT_ID",
    "DONAT_SSO_GOOGLE_CLIENT_SECRET",
    "DONAT_SSO_GOOGLE_AUTHORIZATION_ENDPOINT",
    "DONAT_SSO_GOOGLE_TOKEN_ENDPOINT",
    "DONAT_SSO_GOOGLE_USERINFO_ENDPOINT",
    "DONAT_SSO_MICROSOFT_CLIENT_ID",
    "DONAT_SSO_MICROSOFT_CLIENT_SECRET",
    "DONAT_SSO_MICROSOFT_TENANT",
    "DONAT_SSO_MICROSOFT_AUTHORIZATION_ENDPOINT",
    "DONAT_SSO_MICROSOFT_TOKEN_ENDPOINT",
    "DONAT_SSO_MICROSOFT_USERINFO_ENDPOINT",
    "DONAT_SSO_MICROSOFT_GRAPH_ENDPOINT",
    "DONAT_SSO_GENERIC_CLIENT_ID",
    "DONAT_SSO_GENERIC_CLIENT_SECRET",
    "DONAT_SSO_GENERIC_DISPLAY_NAME",
    "DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT",
    "DONAT_SSO_GENERIC_TOKEN_ENDPOINT",
    "DONAT_SSO_GENERIC_USERINFO_ENDPOINT",
    "DONAT_SSO_GENERIC_SCOPE",
    "DONAT_SSO_GENERIC_INCLUDE_CLIENT_ID",
    "DONAT_SSO_GENERIC_USER_ID_ATTRIBUTE",
    "DONAT_SSO_GENERIC_USER_EMAIL_ATTRIBUTE",
    "DONAT_SSO_GENERIC_USER_DISPLAY_NAME_ATTRIBUTE",
    "DONAT_SSO_GENERIC_USER_FIRST_NAME_ATTRIBUTE",
    "DONAT_SSO_GENERIC_USER_LAST_NAME_ATTRIBUTE",
    "DONAT_SSO_GENERIC_USER_ROLE_ATTRIBUTE",
];

pub struct AuthConfig {
    /// The origin a browser reaches this engine on. The single sign-on
    /// callback is `/sso/callback` on it, and it is the issuer of every
    /// session.
    pub public_url: String,
    /// `<public_url>/sso/callback` — what a provider must have registered.
    pub redirect_uri: String,
    pub cookie: String,
    /// `Secure` on the cookies: on exactly when the public URL is `https`.
    pub cookie_secure: bool,
    /// Signs sessions, and nothing else. It is never compared against
    /// anything a request carries.
    session_key: String,
    /// How long a session lasts.
    pub session_seconds: u64,
    /// Seconds a session handed to an application (an MCP client) lives.
    pub application_session_seconds: u64,
    /// Signing in with an email address and a password, when it is a way in.
    pub password: Option<PasswordPolicy>,
    /// The role somebody who registers themselves gets. Absent, nobody can.
    pub signup_role: Option<String>,
    /// Whether somebody who forgot their password may ask for a link to
    /// choose a new one. Off unless a deployment says it delivers them.
    pub recovery: bool,
    /// The request header a trusted proxy in front of this engine writes the
    /// client's address to, lower-cased. Absent, the address is the peer's.
    pub client_ip_header: Option<String>,
    /// Which client applications may connect through the authorization
    /// server. Absent, any that registers itself may ask a person — which is
    /// what dynamic registration is.
    pub allowed_clients: Option<AllowedClients>,
    pub sso: Option<SsoConfig>,
}

/// The client applications a deployment admits (`DONAT_AUTH_ALLOWED_CLIENTS`).
///
/// Registration is open, so a client's name is whatever it chose to call
/// itself. What does identify one is where its answers go: a code is only
/// ever sent to an address the client registered. So an application is named
/// here by the addresses it is answered at — a prefix of them — and a device
/// connected with a typed code, which is answered at no address and so can be
/// told from no other, by the word `device`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedClients {
    /// Parsed, because they are compared part by part: a prefix that is a
    /// string would let `https://claude.ai` admit `https://claude.ai.evil.com`.
    prefixes: Vec<url::Url>,
    /// Whether a client may connect through the device grant.
    pub device: bool,
}

impl AllowedClients {
    /// Read a comma-separated list of address prefixes and the word `device`.
    fn parse(raw: &str) -> Result<Self, AuthConfigError> {
        let mut prefixes = Vec::new();
        let mut device = false;
        for entry in raw
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            if entry.eq_ignore_ascii_case("device") {
                device = true;
                continue;
            }
            match url::Url::parse(entry) {
                Ok(url)
                    if super::oauth::acceptable_redirect_uri(entry) && url.query().is_none() =>
                {
                    prefixes.push(url);
                }
                _ => {
                    return refuse(format!(
                        "DONAT_AUTH_ALLOWED_CLIENTS names {entry:?}, which is neither `device` \
                         nor the beginning of an address a client could be answered at: https, \
                         http on localhost, or an application's own scheme, without a query"
                    ));
                }
            }
        }
        if prefixes.is_empty() && !device {
            return refuse(
                "DONAT_AUTH_ALLOWED_CLIENTS names nothing: list address prefixes such as \
                 https://claude.ai/ or http://localhost, and `device` to connect devices",
            );
        }
        Ok(AllowedClients { prefixes, device })
    }

    /// Whether a client may be answered at `uri`: it lies under one of the
    /// prefixes.
    ///
    /// Under means the same scheme and the same host; the same port, or any
    /// port on this machine where the prefix names none (a desktop client
    /// listens on whichever it was given); and a path that is the prefix's or
    /// continues it past a `/`. A prefix that is a scheme alone (`cursor:`)
    /// admits every address of that scheme — an application's own scheme is
    /// routed to that application.
    pub fn admits_redirect_uri(&self, uri: &str) -> bool {
        let Ok(uri) = url::Url::parse(uri) else {
            return false;
        };
        self.prefixes.iter().any(|prefix| under(prefix, &uri))
    }

    /// Whether a connection answered at `redirect_uri` is one this list
    /// admits: one under a prefix, or — for a device, answered at no address
    /// (an empty `redirect_uri`) — where `device` is listed.
    pub fn admits_connection(&self, redirect_uri: &str) -> bool {
        if redirect_uri.is_empty() {
            self.device
        } else {
            self.admits_redirect_uri(redirect_uri)
        }
    }
}

fn under(prefix: &url::Url, uri: &url::Url) -> bool {
    if prefix.scheme() != uri.scheme() {
        return false;
    }
    if prefix.host().is_none() && prefix.path().is_empty() {
        return true;
    }
    let port_agrees = match prefix.port() {
        Some(port) => uri.port() == Some(port),
        None => uri.port().is_none() || (prefix.scheme() == "http" && is_loopback(prefix)),
    };
    let (base, path) = (prefix.path(), uri.path());
    let path_continues = base.is_empty()
        || base == "/"
        || path == base
        || (path.starts_with(base) && (base.ends_with('/') || path[base.len()..].starts_with('/')));
    prefix.host() == uri.host() && port_agrees && path_continues
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordPolicy {
    pub min_length: usize,
    /// The kinds of character a new password must include. None unless a
    /// deployment names them (`DONAT_AUTH_PASSWORD_REQUIRE`).
    pub require: Composition,
    /// Where a new password, and one proven at sign-in, is screened against
    /// known breaches — or `None`, the default, for no screening at all.
    pub breach_api: Option<String>,
}

impl PasswordPolicy {
    /// Length only, which is what a deployment that says nothing gets.
    pub fn length(min_length: usize) -> Self {
        PasswordPolicy {
            min_length,
            require: Composition::default(),
            breach_api: None,
        }
    }
}

/// Which kinds of character a new password must include.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Composition {
    pub uppercase: bool,
    pub lowercase: bool,
    pub digit: bool,
    pub special: bool,
}

impl Composition {
    /// Read `uppercase,lowercase,digit,special` — any of them, in any order.
    fn parse(raw: &str) -> Result<Self, AuthConfigError> {
        let mut composition = Composition::default();
        let mut named = false;
        for word in raw
            .split(',')
            .map(str::trim)
            .filter(|word| !word.is_empty())
        {
            let class = match word.to_ascii_lowercase().as_str() {
                "uppercase" => &mut composition.uppercase,
                "lowercase" => &mut composition.lowercase,
                "digit" => &mut composition.digit,
                "special" => &mut composition.special,
                _ => {
                    return refuse(format!(
                        "DONAT_AUTH_PASSWORD_REQUIRE names {word:?}, which is not one of \
                         uppercase, lowercase, digit, special"
                    ));
                }
            };
            *class = true;
            named = true;
        }
        if !named {
            return refuse(
                "DONAT_AUTH_PASSWORD_REQUIRE names nothing: list any of uppercase, lowercase, \
                 digit, special",
            );
        }
        Ok(composition)
    }
}

pub struct SsoConfig {
    /// In the order a login page shows them.
    pub providers: Vec<Provider>,
    /// The role somebody gets when neither the provider nor their row names
    /// one. Absent, such a sign-in is refused.
    pub default_role: Option<String>,
    pub role_mappings: Option<RoleMappings>,
    /// Only members of this group may sign in.
    pub required_group: Option<String>,
    /// When set, only addresses in these domains may sign in — and only ones
    /// the provider does not disown.
    pub allowed_email_domains: Option<Vec<String>>,
}

/// Which provider this is, where its answers differ from plain OpenID Connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// Any OpenID Connect provider, described entirely by configuration.
    Generic,
    /// Google: fixed endpoints and claims, no roles or groups, and an address
    /// it has not verified is not accepted.
    Google,
    /// Microsoft Entra: the profile comes from Graph, roles from the app
    /// roles in the id token, and groups from Graph.
    Microsoft,
}

pub struct Provider {
    /// The name in `/sso/login?provider=…`, and what is recorded on a row
    /// this provider created.
    pub id: &'static str,
    /// What a login page calls it.
    pub name: String,
    pub kind: ProviderKind,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub userinfo_endpoint: String,
    /// Where Microsoft Graph is, for the group lookup.
    pub graph_endpoint: Option<String>,
    pub scopes: Vec<String>,
    /// Where the client's credentials go at the token endpoint: in the form
    /// body when true, in an `Authorization: Basic` header otherwise.
    pub include_client_id: bool,
    pub attributes: Attributes,
}

/// Where in what the provider says about somebody each fact lives. Dot paths
/// (see [`super::claims::at_path`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attributes {
    pub user_id: String,
    pub email: String,
    /// A second place to look for the address when the first is empty.
    pub email_fallback: Option<String>,
    pub display_name: String,
    pub first_name: String,
    pub last_name: String,
    /// Absent for a provider that names no role.
    pub role: Option<String>,
}

/// The provider's groups, mapped onto this deployment's roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleMappings {
    /// Dot path of the claim holding somebody's groups.
    pub group_claim: String,
    /// The role when no group matches.
    pub default_role: Option<String>,
    /// `(role, groups)` in the order they were declared: the first role with
    /// a matching group wins.
    pub roles: Vec<(String, Vec<String>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AuthConfigError(String);

impl std::fmt::Display for AuthConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for AuthConfigError {}

fn refuse<T>(message: impl Into<String>) -> Result<T, AuthConfigError> {
    Err(AuthConfigError(message.into()))
}

impl AuthConfig {
    /// Read the configuration from the process environment.
    pub fn from_env() -> Result<Option<Self>, AuthConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Read the configuration through `lookup`. `Ok(None)` when the login is
    /// off, which is every deployment whose callers bring their own tokens.
    pub fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, AuthConfigError> {
        // An empty value is an unset one: a compose file that passes a
        // variable through cannot leave it out, only leave it empty.
        let get = |name: &str| {
            lookup(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let Some(session_key) = get("DONAT_AUTH_SESSION_KEY") else {
            if let Some(stray) = VARIABLES.iter().find(|name| get(name).is_some()) {
                return refuse(format!(
                    "{stray} is set but the login is off: it is on only when \
                     DONAT_AUTH_SESSION_KEY holds a signing key"
                ));
            }
            return Ok(None);
        };
        if session_key.len() < MIN_SESSION_KEY_BYTES {
            return refuse(format!(
                "DONAT_AUTH_SESSION_KEY must be at least {MIN_SESSION_KEY_BYTES} bytes"
            ));
        }

        let Some(public) = get("DONAT_AUTH_PUBLIC_URL") else {
            return refuse("DONAT_AUTH_PUBLIC_URL is required when the login is on");
        };
        // Kept as the parser writes it — scheme and host lower-cased, a default
        // port dropped — because it is compared: it is the issuer every
        // session names, and what decides whether cookies are `Secure`.
        let (public_url, cookie_secure) = match url::Url::parse(&public) {
            Ok(url)
                if matches!(url.scheme(), "http" | "https")
                    && url.path() == "/"
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && url.username().is_empty()
                    && url.password().is_none() =>
            {
                (url.origin().ascii_serialization(), url.scheme() == "https")
            }
            _ => {
                return refuse(
                    "DONAT_AUTH_PUBLIC_URL must be an origin without a path, e.g. \
                     \"https://app.example.com\"",
                );
            }
        };

        let session_seconds = match get("DONAT_AUTH_SESSION_DURATION") {
            Some(raw) => parse_duration(&raw).ok_or_else(|| {
                AuthConfigError(format!(
                    "DONAT_AUTH_SESSION_DURATION must be a duration such as \"24h\", \"30m\" or \
                     \"7d\" between {MIN_SESSION_SECONDS}s and 30d, not {raw:?}"
                ))
            })?,
            None => DEFAULT_SESSION_SECONDS,
        };
        let application_session_seconds = match get("DONAT_AUTH_APPLICATION_SESSION_DURATION") {
            Some(raw) => parse_duration(&raw).ok_or_else(|| {
                AuthConfigError(format!(
                    "DONAT_AUTH_APPLICATION_SESSION_DURATION must be a duration such as \"1h\" \
                     or \"15m\" between {MIN_SESSION_SECONDS}s and 30d, not {raw:?}"
                ))
            })?,
            None => DEFAULT_APPLICATION_SESSION_SECONDS,
        };

        let mut providers = Vec::new();
        if let Some(provider) = google(&get)? {
            providers.push(provider);
        }
        if let Some(provider) = microsoft(&get)? {
            providers.push(provider);
        }
        if let Some(provider) = generic(&get)? {
            providers.push(provider);
        }

        let role_mappings = get("DONAT_SSO_ROLE_MAPPINGS")
            .map(|raw| RoleMappings::parse(&raw))
            .transpose()?;
        let required_group = get("DONAT_SSO_REQUIRED_GROUP");
        let allowed_email_domains = get("DONAT_SSO_ALLOWED_EMAIL_DOMAINS").map(|raw| {
            raw.split(',')
                .map(|domain| domain.trim().to_ascii_lowercase())
                .filter(|domain| !domain.is_empty())
                .collect::<Vec<_>>()
        });
        if allowed_email_domains.as_ref().is_some_and(Vec::is_empty) {
            return refuse("DONAT_SSO_ALLOWED_EMAIL_DOMAINS names no domain");
        }
        let sso = if providers.is_empty() {
            for name in [
                "DONAT_SSO_DEFAULT_ROLE",
                "DONAT_SSO_ROLE_MAPPINGS",
                "DONAT_SSO_REQUIRED_GROUP",
                "DONAT_SSO_ALLOWED_EMAIL_DOMAINS",
            ] {
                if get(name).is_some() {
                    return refuse(format!(
                        "{name} is set but no single sign-on provider is: name one with \
                         DONAT_SSO_GOOGLE_CLIENT_ID, DONAT_SSO_MICROSOFT_CLIENT_ID or \
                         DONAT_SSO_GENERIC_CLIENT_ID"
                    ));
                }
            }
            None
        } else {
            if required_group.is_some()
                && role_mappings.is_none()
                && providers
                    .iter()
                    .any(|provider| provider.kind != ProviderKind::Microsoft)
            {
                return refuse(
                    "DONAT_SSO_REQUIRED_GROUP needs DONAT_SSO_ROLE_MAPPINGS.group_claim to say \
                     which claim holds somebody's groups",
                );
            }
            Some(SsoConfig {
                providers,
                default_role: get("DONAT_SSO_DEFAULT_ROLE"),
                role_mappings,
                required_group,
                allowed_email_domains,
            })
        };

        let password_on = match get("DONAT_AUTH_PASSWORD").as_deref() {
            // Unsaid, a password is the way in exactly when nothing else is.
            None => sso.is_none(),
            Some(value) if value.eq_ignore_ascii_case("true") => true,
            Some(value) if value.eq_ignore_ascii_case("false") => false,
            Some(other) => {
                return refuse(format!(
                    "DONAT_AUTH_PASSWORD must be \"true\" or \"false\", not {other:?}"
                ));
            }
        };
        if !password_on && sso.is_none() {
            return refuse(
                "the login is on but nobody could sign in: DONAT_AUTH_PASSWORD is false and no \
                 single sign-on provider is configured",
            );
        }
        let min_length = match get("DONAT_AUTH_PASSWORD_MIN_LENGTH") {
            Some(raw) => match raw.parse::<usize>() {
                Ok(length) if (DEFAULT_PASSWORD_MIN_LENGTH..=128).contains(&length) => length,
                _ => {
                    return refuse(format!(
                        "DONAT_AUTH_PASSWORD_MIN_LENGTH must be a number between \
                         {DEFAULT_PASSWORD_MIN_LENGTH} and 128, not {raw:?}"
                    ));
                }
            },
            None => DEFAULT_PASSWORD_MIN_LENGTH,
        };
        let signup_role = get("DONAT_AUTH_SIGNUP_ROLE");
        if signup_role.is_some() && !password_on {
            return refuse(
                "DONAT_AUTH_SIGNUP_ROLE opens registration with a password, and \
                 DONAT_AUTH_PASSWORD is off",
            );
        }
        for name in [
            "DONAT_AUTH_PASSWORD_MIN_LENGTH",
            "DONAT_AUTH_PASSWORD_REQUIRE",
            "DONAT_AUTH_PASSWORD_BREACH_CHECK",
            "DONAT_AUTH_PASSWORD_BREACH_API",
        ] {
            if !password_on && get(name).is_some() {
                return refuse(format!("{name} is set and DONAT_AUTH_PASSWORD is off"));
            }
        }
        let require = get("DONAT_AUTH_PASSWORD_REQUIRE")
            .map(|raw| Composition::parse(&raw))
            .transpose()?
            .unwrap_or_default();
        let breach_check = match get("DONAT_AUTH_PASSWORD_BREACH_CHECK").as_deref() {
            // Off unless said: screening sends part of a hash of every new
            // password to a service outside the deployment, and that is the
            // deployment's decision to make.
            None => false,
            Some(value) if value.eq_ignore_ascii_case("true") => true,
            Some(value) if value.eq_ignore_ascii_case("false") => false,
            Some(other) => {
                return refuse(format!(
                    "DONAT_AUTH_PASSWORD_BREACH_CHECK must be \"true\" or \"false\", not {other:?}"
                ));
            }
        };
        let breach_api = match (breach_check, get("DONAT_AUTH_PASSWORD_BREACH_API")) {
            (true, Some(url)) => Some(trusted_url(
                "DONAT_AUTH_PASSWORD_BREACH_API",
                url,
                "its answer decides whether a password may be used",
            )?),
            (true, None) => Some(DEFAULT_BREACH_API.to_string()),
            (false, Some(_)) => {
                return refuse(
                    "DONAT_AUTH_PASSWORD_BREACH_API is set and DONAT_AUTH_PASSWORD_BREACH_CHECK \
                     is not \"true\": nothing would ask it",
                );
            }
            (false, None) => None,
        };
        let recovery = match get("DONAT_AUTH_RECOVERY").as_deref() {
            // Off unless said: the engine records a recovery link and sends
            // nothing, so only a deployment that declared how the link
            // reaches the person may promise them one.
            None => false,
            Some(value) if value.eq_ignore_ascii_case("true") => true,
            Some(value) if value.eq_ignore_ascii_case("false") => false,
            Some(other) => {
                return refuse(format!(
                    "DONAT_AUTH_RECOVERY must be \"true\" or \"false\", not {other:?}"
                ));
            }
        };
        if recovery && !password_on {
            return refuse(
                "DONAT_AUTH_RECOVERY lets somebody choose a new password, and \
                 DONAT_AUTH_PASSWORD is off",
            );
        }

        let client_ip_header = match get("DONAT_AUTH_CLIENT_IP_HEADER") {
            Some(name) => match axum::http::HeaderName::try_from(name.as_str()) {
                Ok(header) => Some(header.as_str().to_string()),
                Err(_) => {
                    return refuse(format!(
                        "DONAT_AUTH_CLIENT_IP_HEADER must be a header name, not {name:?}"
                    ));
                }
            },
            None => None,
        };

        let allowed_clients = get("DONAT_AUTH_ALLOWED_CLIENTS")
            .map(|raw| AllowedClients::parse(&raw))
            .transpose()?;

        Ok(Some(AuthConfig {
            redirect_uri: format!("{public_url}/sso/callback"),
            cookie: if cookie_secure {
                SECURE_SESSION_COOKIE
            } else {
                SESSION_COOKIE
            }
            .to_string(),
            cookie_secure,
            public_url,
            session_key,
            session_seconds,
            application_session_seconds,
            password: password_on.then_some(PasswordPolicy {
                min_length,
                require,
                breach_api,
            }),
            signup_role,
            recovery,
            client_ip_header,
            allowed_clients,
            sso,
        }))
    }

    pub(super) fn session_key(&self) -> &[u8] {
        self.session_key.as_bytes()
    }

    /// Whether an outside issuer's configuration (`DONAT_GRAPHQL_JWT_SECRET`)
    /// verifies with the key sessions are signed with.
    ///
    /// One key, one issuer. Sharing it would let a session be verified on the
    /// outside issuer's path, where nothing checks it against its row — so a
    /// blocked person's session would go on being answered.
    pub fn shares_key_with(&self, jwt_secret: &str) -> bool {
        serde_json::from_str::<Json>(jwt_secret)
            .ok()
            .and_then(|config| config.get("key").and_then(Json::as_str).map(str::to_string))
            .is_some_and(|key| {
                super::flow::constant_time_eq(self.session_key.as_bytes(), key.as_bytes())
            })
    }

    /// The JWT configuration that verifies the sessions this configuration
    /// issues, in the shape `DONAT_GRAPHQL_JWT_SECRET` has.
    ///
    /// This is what keeps there being one way a role is established: a
    /// session the engine signed is verified by the same code, against the
    /// same kind of configuration, as a token anybody else signed. The engine
    /// is one more issuer it knows — its own.
    pub fn verifier(&self) -> String {
        serde_json::json!({
            "type": "HS256",
            "key": self.session_key,
            "issuer": self.public_url,
        })
        .to_string()
    }

    /// The configured provider with this id.
    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.sso
            .as_ref()?
            .providers
            .iter()
            .find(|provider| provider.id == id)
    }
}

/// Variables of the login this engine used to have — a relying party that
/// carried an outside provider's token to the session cookie — that are still
/// set in this environment.
///
/// They are no longer read, and a setting nothing reads is worse than one
/// that is refused: the deployment would start, its login routes would be
/// gone, and nothing would say why. So a deployment that still names them is
/// told at boot, by name, what replaced them.
pub fn retired_variables(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut retired: Vec<String> = names
        .into_iter()
        .filter(|name| name == "DONAT_OIDC" || name.starts_with("DONAT_OIDC_"))
        .collect();
    retired.sort();
    retired
}

/// What to say to a deployment that still sets them.
pub fn retired_variables_message(retired: &[String]) -> String {
    format!(
        "{} {} set, and the login {} configured no longer exists: the engine does not carry \
         an outside provider's token to a cookie any more. It signs people in itself — set \
         DONAT_AUTH_SESSION_KEY and DONAT_AUTH_PUBLIC_URL, and name the provider with \
         DONAT_SSO_GOOGLE_*, DONAT_SSO_MICROSOFT_* or DONAT_SSO_GENERIC_* to keep signing in \
         through it. To only verify that provider's tokens, DONAT_GRAPHQL_JWT_SECRET is \
         unchanged. Remove the old variables to start.",
        retired.join(", "),
        if retired.len() == 1 { "is" } else { "are" },
        if retired.len() == 1 { "it" } else { "they" },
    )
}

type Get<'a> = &'a dyn Fn(&str) -> Option<String>;

fn endpoint(get: Get<'_>, name: &str, default: Option<&str>) -> Result<String, AuthConfigError> {
    let value = match (get(name), default) {
        (Some(value), _) => value,
        (None, Some(default)) => return Ok(default.to_string()),
        (None, None) => return refuse(format!("{name} is required for this provider")),
    };
    trusted_url(
        name,
        value,
        "what the provider says about who signed in is trusted because of the connection it \
         arrives over",
    )
}

/// `value`, if it is a URL whose answers can be believed: `https`, or plain
/// `http` to this machine. `why` says what rests on the answer.
fn trusted_url(name: &str, value: String, why: &str) -> Result<String, AuthConfigError> {
    match url::Url::parse(&value) {
        Ok(url) if url.scheme() == "https" => Ok(value),
        // Plain HTTP only to this machine. What the far end says is believed
        // because of the connection it arrives over; a connection anybody on
        // the path can rewrite vouches for nothing.
        Ok(url) if url.scheme() == "http" && is_loopback(&url) => Ok(value),
        Ok(url) if url.scheme() == "http" => refuse(format!(
            "{name} must be https: {why} (plain http is accepted only for localhost)"
        )),
        _ => refuse(format!("{name} is not an absolute http(s) URL")),
    }
}

fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain == "localhost",
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// A provider is on when its client id is set; a setting of its own without
/// one is refused by name.
fn client_id(get: Get<'_>, prefix: &str) -> Result<Option<String>, AuthConfigError> {
    let name = format!("{prefix}_CLIENT_ID");
    if let Some(id) = get(&name) {
        return Ok(Some(id));
    }
    match VARIABLES
        .iter()
        .find(|variable| variable.starts_with(prefix) && get(variable).is_some())
    {
        Some(stray) => refuse(format!("{stray} is set but {name} is not")),
        None => Ok(None),
    }
}

fn secret(get: Get<'_>, prefix: &str) -> Result<String, AuthConfigError> {
    let name = format!("{prefix}_CLIENT_SECRET");
    match get(&name) {
        Some(secret) => Ok(secret),
        None => refuse(format!("{name} is required for this provider")),
    }
}

fn google(get: Get<'_>) -> Result<Option<Provider>, AuthConfigError> {
    let prefix = "DONAT_SSO_GOOGLE";
    let Some(client_id) = client_id(get, prefix)? else {
        return Ok(None);
    };
    Ok(Some(Provider {
        id: "google",
        name: "Google".to_string(),
        kind: ProviderKind::Google,
        client_id,
        client_secret: Some(secret(get, prefix)?),
        // Fixed, and overridable only so a stand can put a stub in their
        // place: nobody's Google lives anywhere else.
        authorization_endpoint: endpoint(
            get,
            "DONAT_SSO_GOOGLE_AUTHORIZATION_ENDPOINT",
            Some("https://accounts.google.com/o/oauth2/v2/auth"),
        )?,
        token_endpoint: endpoint(
            get,
            "DONAT_SSO_GOOGLE_TOKEN_ENDPOINT",
            Some("https://oauth2.googleapis.com/token"),
        )?,
        userinfo_endpoint: endpoint(
            get,
            "DONAT_SSO_GOOGLE_USERINFO_ENDPOINT",
            Some("https://openidconnect.googleapis.com/v1/userinfo"),
        )?,
        graph_endpoint: None,
        scopes: ["openid", "email", "profile"].map(str::to_string).to_vec(),
        include_client_id: true,
        attributes: Attributes {
            user_id: "sub".to_string(),
            email: "email".to_string(),
            email_fallback: None,
            display_name: "name".to_string(),
            first_name: "given_name".to_string(),
            last_name: "family_name".to_string(),
            role: None,
        },
    }))
}

fn microsoft(get: Get<'_>) -> Result<Option<Provider>, AuthConfigError> {
    let prefix = "DONAT_SSO_MICROSOFT";
    let Some(client_id) = client_id(get, prefix)? else {
        return Ok(None);
    };
    // `common` admits any Microsoft account, which is rarely what a
    // deployment means; it is the provider's own default all the same, and a
    // deployment restricts it by naming its tenant.
    let tenant = get("DONAT_SSO_MICROSOFT_TENANT").unwrap_or_else(|| "common".to_string());
    if !tenant
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
    {
        return refuse("DONAT_SSO_MICROSOFT_TENANT must be a tenant id or domain");
    }
    let login = format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0");
    Ok(Some(Provider {
        id: "microsoft",
        name: "Microsoft".to_string(),
        kind: ProviderKind::Microsoft,
        client_id,
        client_secret: Some(secret(get, prefix)?),
        authorization_endpoint: endpoint(
            get,
            "DONAT_SSO_MICROSOFT_AUTHORIZATION_ENDPOINT",
            Some(&format!("{login}/authorize")),
        )?,
        token_endpoint: endpoint(
            get,
            "DONAT_SSO_MICROSOFT_TOKEN_ENDPOINT",
            Some(&format!("{login}/token")),
        )?,
        userinfo_endpoint: endpoint(
            get,
            "DONAT_SSO_MICROSOFT_USERINFO_ENDPOINT",
            Some("https://graph.microsoft.com/v1.0/me"),
        )?,
        graph_endpoint: Some(
            endpoint(
                get,
                "DONAT_SSO_MICROSOFT_GRAPH_ENDPOINT",
                Some("https://graph.microsoft.com/v1.0"),
            )?
            .trim_end_matches('/')
            .to_string(),
        ),
        scopes: ["openid", "profile", "email", "User.Read"]
            .map(str::to_string)
            .to_vec(),
        include_client_id: true,
        attributes: Attributes {
            // The Graph object id: stable for the life of the account, where
            // the principal name follows a rename.
            user_id: "id".to_string(),
            email: "userPrincipalName".to_string(),
            email_fallback: Some("mail".to_string()),
            display_name: "displayName".to_string(),
            first_name: "givenName".to_string(),
            last_name: "surname".to_string(),
            // App roles arrive in the id token rather than in the profile.
            role: Some("roles".to_string()),
        },
    }))
}

fn generic(get: Get<'_>) -> Result<Option<Provider>, AuthConfigError> {
    let prefix = "DONAT_SSO_GENERIC";
    let Some(client_id) = client_id(get, prefix)? else {
        return Ok(None);
    };
    let attribute = |name: &str, default: &str| get(name).unwrap_or_else(|| default.to_string());
    Ok(Some(Provider {
        id: "generic",
        name: get("DONAT_SSO_GENERIC_DISPLAY_NAME").unwrap_or_else(|| "Single sign-on".to_string()),
        kind: ProviderKind::Generic,
        client_id,
        // Optional: without one this is a public client, proven by PKCE alone.
        client_secret: get("DONAT_SSO_GENERIC_CLIENT_SECRET"),
        authorization_endpoint: endpoint(get, "DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT", None)?,
        token_endpoint: endpoint(get, "DONAT_SSO_GENERIC_TOKEN_ENDPOINT", None)?,
        userinfo_endpoint: endpoint(get, "DONAT_SSO_GENERIC_USERINFO_ENDPOINT", None)?,
        graph_endpoint: None,
        scopes: get("DONAT_SSO_GENERIC_SCOPE")
            .unwrap_or_else(|| "openid email profile".to_string())
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        include_client_id: match get("DONAT_SSO_GENERIC_INCLUDE_CLIENT_ID").as_deref() {
            None => false,
            Some(value) if value.eq_ignore_ascii_case("true") => true,
            Some(value) if value.eq_ignore_ascii_case("false") => false,
            Some(other) => {
                return refuse(format!(
                    "DONAT_SSO_GENERIC_INCLUDE_CLIENT_ID must be \"true\" or \"false\", not \
                     {other:?}"
                ));
            }
        },
        attributes: Attributes {
            // The subject, not a display name: the identifier is what a row
            // is linked by, so it has to be the one claim a person cannot
            // change about themselves.
            user_id: attribute("DONAT_SSO_GENERIC_USER_ID_ATTRIBUTE", "sub"),
            email: attribute("DONAT_SSO_GENERIC_USER_EMAIL_ATTRIBUTE", "email"),
            email_fallback: None,
            display_name: attribute("DONAT_SSO_GENERIC_USER_DISPLAY_NAME_ATTRIBUTE", "name"),
            first_name: attribute("DONAT_SSO_GENERIC_USER_FIRST_NAME_ATTRIBUTE", "given_name"),
            last_name: attribute("DONAT_SSO_GENERIC_USER_LAST_NAME_ATTRIBUTE", "family_name"),
            // Opt-in. A claim that merely happens to be called `role` and
            // to equal one of this deployment's roles is not a grant until a
            // deployment says that claim is where its provider puts one.
            role: get("DONAT_SSO_GENERIC_USER_ROLE_ATTRIBUTE"),
        },
    }))
}

impl RoleMappings {
    fn parse(raw: &str) -> Result<Self, AuthConfigError> {
        let parsed: Json = serde_json::from_str(raw).map_err(|error| {
            AuthConfigError(format!(
                "DONAT_SSO_ROLE_MAPPINGS is not valid JSON: {error}"
            ))
        })?;
        let Some(object) = parsed.as_object() else {
            return refuse("DONAT_SSO_ROLE_MAPPINGS must be a JSON object");
        };
        if let Some(unknown) = object
            .keys()
            .find(|key| !matches!(key.as_str(), "group_claim" | "default_role" | "roles"))
        {
            return refuse(format!(
                "DONAT_SSO_ROLE_MAPPINGS has an unknown key {unknown:?}; it takes group_claim, \
                 roles and default_role"
            ));
        }
        let Some(group_claim) = object
            .get("group_claim")
            .and_then(Json::as_str)
            .filter(|claim| !claim.is_empty())
        else {
            return refuse("DONAT_SSO_ROLE_MAPPINGS.group_claim must name a claim");
        };
        let default_role = match object.get("default_role") {
            None | Some(Json::Null) => None,
            Some(Json::String(role)) if !role.is_empty() => Some(role.clone()),
            Some(_) => {
                return refuse("DONAT_SSO_ROLE_MAPPINGS.default_role must be a role name");
            }
        };
        let Some(declared) = object.get("roles").and_then(Json::as_object) else {
            return refuse(
                "DONAT_SSO_ROLE_MAPPINGS.roles must be an object of role name to a list of groups",
            );
        };
        let mut roles = Vec::with_capacity(declared.len());
        // The workspace builds serde_json with `preserve_order`, so this walks
        // the roles as they were written — which is the precedence.
        for (role, groups) in declared {
            let groups = groups
                .as_array()
                .and_then(|groups| {
                    groups
                        .iter()
                        .map(|group| group.as_str().map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| {
                    AuthConfigError(format!(
                        "DONAT_SSO_ROLE_MAPPINGS.roles.{role} must be a list of group names"
                    ))
                })?;
            roles.push((role.clone(), groups));
        }
        Ok(RoleMappings {
            group_claim: group_claim.to_string(),
            default_role,
            roles,
        })
    }
}

/// `"24h"`, `"30m"`, `"45s"`, `"7d"`, or a bare number of seconds.
fn parse_duration(raw: &str) -> Option<u64> {
    let (digits, unit) = match raw.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((index, _)) => raw.split_at(index),
        None => (raw, "s"),
    };
    let amount: u64 = digits.parse().ok()?;
    let seconds = amount.checked_mul(match unit {
        "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        _ => return None,
    })?;
    (MIN_SESSION_SECONDS..=MAX_SESSION_SECONDS)
        .contains(&seconds)
        .then_some(seconds)
}

/// A configuration for unit tests elsewhere in this module tree: the login
/// on, with whatever else `extra` sets.
#[cfg(test)]
pub(super) fn test_config(extra: &[(&str, &str)]) -> AuthConfig {
    let mut env: std::collections::HashMap<&str, &str> = std::collections::HashMap::from([
        ("DONAT_AUTH_PUBLIC_URL", "https://app.example.com"),
        ("DONAT_AUTH_SESSION_KEY", "0123456789abcdef0123456789abcdef"),
    ]);
    env.extend(extra.iter().copied());
    AuthConfig::from_lookup(|name| env.get(name).map(|value| value.to_string()))
        .expect("a valid test configuration")
        .expect("the login is on")
}

/// The variables of a generic provider, for tests.
#[cfg(test)]
pub(super) const GENERIC: &[(&str, &str)] = &[
    ("DONAT_SSO_GENERIC_CLIENT_ID", "client id"),
    (
        "DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT",
        "https://idp.example.com/authorize",
    ),
    (
        "DONAT_SSO_GENERIC_TOKEN_ENDPOINT",
        "https://idp.example.com/token",
    ),
    (
        "DONAT_SSO_GENERIC_USERINFO_ENDPOINT",
        "https://idp.example.com/userinfo",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    fn minimal() -> HashMap<&'static str, String> {
        HashMap::from([
            (
                "DONAT_AUTH_PUBLIC_URL",
                "https://app.example.com/".to_string(),
            ),
            ("DONAT_AUTH_SESSION_KEY", KEY.to_string()),
        ])
    }

    fn with_generic() -> HashMap<&'static str, String> {
        let mut env = minimal();
        for (name, value) in GENERIC {
            env.insert(name, value.to_string());
        }
        env
    }

    fn parse(env: &HashMap<&'static str, String>) -> Result<Option<AuthConfig>, AuthConfigError> {
        AuthConfig::from_lookup(|name| env.get(name).cloned())
    }

    fn on(env: &HashMap<&'static str, String>) -> AuthConfig {
        parse(env).expect("valid").expect("on")
    }

    fn error(env: &HashMap<&'static str, String>) -> String {
        match parse(env) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("the configuration was accepted"),
        }
    }

    #[test]
    fn variables_of_the_removed_login_are_found_and_named() {
        let names = [
            "DONAT_OIDC_CLIENT_ID",
            "DONAT_AUTH_SESSION_KEY",
            "DONAT_OIDC",
            "DONAT_OIDCX",
            "PATH",
        ]
        .map(str::to_string);
        let retired = retired_variables(names);
        assert_eq!(retired, ["DONAT_OIDC", "DONAT_OIDC_CLIENT_ID"]);
        let message = retired_variables_message(&retired);
        assert!(
            message.starts_with("DONAT_OIDC, DONAT_OIDC_CLIENT_ID are set"),
            "{message}"
        );
        assert!(message.contains("DONAT_AUTH_SESSION_KEY"), "{message}");
        assert!(retired_variables(["HOME".to_string()]).is_empty());
        assert!(
            retired_variables_message(&["DONAT_OIDC".to_string()])
                .starts_with("DONAT_OIDC is set, and the login it configured")
        );
    }

    #[test]
    fn nothing_set_is_the_login_off() {
        assert!(
            parse(&HashMap::new())
                .expect("no configuration is valid")
                .is_none()
        );
    }

    #[test]
    fn a_key_and_an_origin_are_a_password_login_with_the_documented_defaults() {
        let config = on(&minimal());
        assert_eq!(config.public_url, "https://app.example.com");
        assert_eq!(config.redirect_uri, "https://app.example.com/sso/callback");
        assert!(config.cookie_secure);
        assert_eq!(config.cookie, "__Host-donat_session");
        assert_eq!(config.session_seconds, 24 * 60 * 60);
        assert_eq!(config.application_session_seconds, 60 * 60);
        assert_eq!(config.password, Some(PasswordPolicy::length(8)));
        assert_eq!(config.signup_role, None);
        assert!(!config.recovery);
        assert_eq!(config.client_ip_header, None);
        assert!(config.sso.is_none());
    }

    #[test]
    fn a_plain_http_public_url_issues_cookies_a_plain_http_browser_will_send() {
        let mut env = minimal();
        env.insert("DONAT_AUTH_PUBLIC_URL", "http://127.0.0.1:8080".to_string());
        let config = on(&env);
        assert!(!config.cookie_secure);
        assert_eq!(
            config.cookie, "donat_session",
            "a `__Host-` cookie is refused by a browser over plain http"
        );
    }

    #[test]
    fn the_public_url_is_kept_as_an_origin_however_it_was_typed() {
        let mut env = minimal();
        env.insert(
            "DONAT_AUTH_PUBLIC_URL",
            "HTTPS://App.Example.COM:443/".to_string(),
        );
        let config = on(&env);
        assert_eq!(config.public_url, "https://app.example.com");
        assert!(config.cookie_secure, "the scheme decides, not its spelling");
        env.insert(
            "DONAT_AUTH_PUBLIC_URL",
            "https://user:secret@app.example.com".to_string(),
        );
        assert!(error(&env).contains("origin without a path"));
    }

    #[test]
    fn a_setting_without_the_key_is_refused_by_name() {
        let env = HashMap::from([("DONAT_SSO_DEFAULT_ROLE", "viewer".to_string())]);
        let message = error(&env);
        assert!(message.contains("DONAT_SSO_DEFAULT_ROLE"), "{message}");
        assert!(message.contains("DONAT_AUTH_SESSION_KEY"), "{message}");
    }

    #[test]
    fn the_origin_is_required_and_must_be_an_origin() {
        let mut env = minimal();
        env.remove("DONAT_AUTH_PUBLIC_URL");
        assert!(error(&env).contains("DONAT_AUTH_PUBLIC_URL"));
        env.insert(
            "DONAT_AUTH_PUBLIC_URL",
            "https://app.example.com/panel".to_string(),
        );
        assert!(error(&env).contains("origin without a path"));
    }

    #[test]
    fn an_empty_value_is_an_unset_one() {
        let mut env = with_generic();
        env.insert("DONAT_SSO_GENERIC_CLIENT_SECRET", "  ".to_string());
        env.insert("DONAT_SSO_DEFAULT_ROLE", String::new());
        let config = on(&env);
        let sso = config.sso.as_ref().expect("a provider");
        assert_eq!(sso.providers[0].client_secret, None);
        assert_eq!(sso.default_role, None);
    }

    #[test]
    fn a_short_signing_key_is_refused_without_being_echoed() {
        let mut env = minimal();
        env.insert(
            "DONAT_AUTH_SESSION_KEY",
            "too-short-to-sign-with".to_string(),
        );
        let message = error(&env);
        assert!(message.contains("at least 32 bytes"), "{message}");
        assert!(!message.contains("too-short-to-sign-with"), "{message}");
    }

    #[test]
    fn durations_are_read_in_seconds_minutes_hours_and_days() {
        assert_eq!(parse_duration("90"), Some(90));
        assert_eq!(parse_duration("90s"), Some(90));
        assert_eq!(parse_duration("30m"), Some(1800));
        assert_eq!(parse_duration("24h"), Some(86400));
        assert_eq!(parse_duration("7d"), Some(604800));
        // Too short to be a session, too long to be a short-lived token, and
        // not a duration at all.
        assert_eq!(parse_duration("5s"), None);
        assert_eq!(parse_duration("31d"), None);
        assert_eq!(parse_duration("1w"), None);
        assert_eq!(parse_duration("h"), None);
        assert_eq!(parse_duration(""), None);
    }

    #[test]
    fn a_generic_provider_takes_the_standard_claims_by_default() {
        let config = on(&with_generic());
        let provider = config.provider("generic").expect("configured");
        assert_eq!(provider.kind, ProviderKind::Generic);
        assert_eq!(provider.name, "Single sign-on");
        assert_eq!(provider.scopes, ["openid", "email", "profile"]);
        assert!(!provider.include_client_id);
        assert_eq!(provider.client_secret, None);
        assert_eq!(
            provider.attributes,
            Attributes {
                user_id: "sub".to_string(),
                email: "email".to_string(),
                email_fallback: None,
                display_name: "name".to_string(),
                first_name: "given_name".to_string(),
                last_name: "family_name".to_string(),
                role: None,
            }
        );
        assert!(config.provider("google").is_none());
    }

    #[test]
    fn a_generic_provider_names_a_role_only_where_a_deployment_says_so() {
        let mut env = with_generic();
        env.insert(
            "DONAT_SSO_GENERIC_USER_ROLE_ATTRIBUTE",
            "realm.role".to_string(),
        );
        assert_eq!(
            on(&env)
                .provider("generic")
                .expect("configured")
                .attributes
                .role
                .as_deref(),
            Some("realm.role")
        );
    }

    #[test]
    fn a_provider_is_reached_over_https_or_on_this_machine() {
        for local in [
            "http://localhost:8080/token",
            "http://127.0.0.1:9/token",
            "http://[::1]:9/token",
        ] {
            let mut env = with_generic();
            env.insert("DONAT_SSO_GENERIC_TOKEN_ENDPOINT", local.to_string());
            assert!(parse(&env).is_ok(), "{local}");
        }
        for remote in ["http://idp.example.com/token", "http://10.0.0.5/token"] {
            let mut env = with_generic();
            env.insert("DONAT_SSO_GENERIC_TOKEN_ENDPOINT", remote.to_string());
            let message = error(&env);
            assert!(
                message.contains("DONAT_SSO_GENERIC_TOKEN_ENDPOINT"),
                "{message}"
            );
            assert!(message.contains("must be https"), "{message}");
        }
    }

    #[test]
    fn any_client_is_admitted_until_a_deployment_names_the_ones_it_admits() {
        assert_eq!(on(&minimal()).allowed_clients, None);
        let mut env = minimal();
        env.insert(
            "DONAT_AUTH_ALLOWED_CLIENTS",
            " https://claude.ai/api/mcp/ , http://localhost,cursor:, com.example.app:/oauth, \
             DEVICE "
                .to_string(),
        );
        let allowed = on(&env).allowed_clients.expect("a list");
        assert!(allowed.device);
        for admitted in [
            "https://claude.ai/api/mcp/auth_callback",
            "https://claude.ai/api/mcp/auth_callback?x=1",
            // A desktop client listens on whichever port it was given.
            "http://localhost:33418/callback",
            "http://localhost/callback",
            "cursor://anysphere.cursor-retrieval/oauth/callback",
            "com.example.app:/oauth",
            "com.example.app:/oauth/callback",
        ] {
            assert!(allowed.admits_redirect_uri(admitted), "{admitted}");
        }
        for refused in [
            // A host that begins with the named one is somebody else's.
            "https://claude.ai.evil.com/api/mcp/auth_callback",
            "https://evil.com/https://claude.ai/api/mcp/",
            // The same host, outside the named path, or on another port.
            "https://claude.ai/other/callback",
            "https://claude.ai/api/mcpx/callback",
            "https://claude.ai:8443/api/mcp/auth_callback",
            // A path that only looks as if it continues the prefix.
            "https://claude.ai/api/mcp/../../evil",
            "http://127.0.0.1:33418/callback",
            "vscode://vendor.extension/callback",
            "com.example.app:/oauthx",
            "com.example.application:/oauth",
            "not an address",
        ] {
            assert!(!allowed.admits_redirect_uri(refused), "{refused}");
        }
    }

    #[test]
    fn a_prefix_without_a_path_admits_its_whole_origin_and_nothing_beside_it() {
        let mut env = minimal();
        env.insert(
            "DONAT_AUTH_ALLOWED_CLIENTS",
            "https://claude.ai,http://127.0.0.1:6274".to_string(),
        );
        let allowed = on(&env).allowed_clients.expect("a list");
        assert!(!allowed.device, "devices only where `device` is listed");
        assert!(allowed.admits_redirect_uri("https://claude.ai/api/mcp/auth_callback"));
        assert!(allowed.admits_redirect_uri("https://claude.ai:443/cb"));
        assert!(!allowed.admits_redirect_uri("https://claude.ai.evil.com/cb"));
        assert!(!allowed.admits_redirect_uri("https://www.claude.ai/cb"));
        assert!(!allowed.admits_redirect_uri("http://claude.ai/cb"));
        // A port named is the port admitted.
        assert!(allowed.admits_redirect_uri("http://127.0.0.1:6274/oauth/callback"));
        assert!(!allowed.admits_redirect_uri("http://127.0.0.1:6275/oauth/callback"));
    }

    /// A connection is held to the list by where it was answered: an address
    /// under a prefix, or — a device, answered at none — `device`.
    #[test]
    fn a_connection_is_admitted_by_where_it_was_answered() {
        let mut env = minimal();
        env.insert(
            "DONAT_AUTH_ALLOWED_CLIENTS",
            "https://claude.ai/api/mcp/".to_string(),
        );
        let without_devices = on(&env).allowed_clients.expect("a list");
        assert!(without_devices.admits_connection("https://claude.ai/api/mcp/auth_callback"));
        assert!(!without_devices.admits_connection("https://elsewhere.example/cb"));
        assert!(!without_devices.admits_connection(""), "a device");
        env.insert(
            "DONAT_AUTH_ALLOWED_CLIENTS",
            "https://claude.ai/api/mcp/, device".to_string(),
        );
        let with_devices = on(&env).allowed_clients.expect("a list");
        assert!(with_devices.admits_connection(""), "a device");
        assert!(!with_devices.admits_connection("https://elsewhere.example/cb"));
    }

    #[test]
    fn an_allowed_client_the_engine_could_never_answer_refuses_the_boot() {
        for (value, named) in [
            ("http://example.com/", "http://example.com/"),
            (
                "https://claude.ai/,mailto:x@example.com",
                "mailto:x@example.com",
            ),
            ("javascript:alert(1)", "javascript:alert(1)"),
            (
                "https://claude.ai/cb?tenant=a",
                "https://claude.ai/cb?tenant=a",
            ),
            ("https://claude.ai/#x", "https://claude.ai/#x"),
            ("devices", "devices"),
            ("claude.ai", "claude.ai"),
        ] {
            let mut env = minimal();
            env.insert("DONAT_AUTH_ALLOWED_CLIENTS", value.to_string());
            let message = error(&env);
            assert!(
                message.contains("DONAT_AUTH_ALLOWED_CLIENTS") && message.contains(named),
                "{value}: {message}"
            );
        }
        let mut env = minimal();
        env.insert("DONAT_AUTH_ALLOWED_CLIENTS", " , ,".to_string());
        assert!(error(&env).contains("names nothing"));
        // Without the login there is nothing for it to restrict.
        let env = HashMap::from([(
            "DONAT_AUTH_ALLOWED_CLIENTS",
            "https://claude.ai/".to_string(),
        )]);
        assert!(error(&env).contains("DONAT_AUTH_ALLOWED_CLIENTS is set but the login is off"));
    }

    #[test]
    fn the_client_address_header_must_be_a_header_name() {
        let mut env = minimal();
        env.insert("DONAT_AUTH_CLIENT_IP_HEADER", "X-Real-IP".to_string());
        assert_eq!(on(&env).client_ip_header.as_deref(), Some("x-real-ip"));
        env.insert("DONAT_AUTH_CLIENT_IP_HEADER", "not a header".to_string());
        assert!(error(&env).contains("DONAT_AUTH_CLIENT_IP_HEADER"));
    }

    #[test]
    fn an_outside_issuer_configured_with_the_session_key_is_noticed() {
        let config = on(&minimal());
        assert!(config.shares_key_with(&format!(r#"{{"type":"HS256","key":"{KEY}"}}"#)));
        assert!(
            !config.shares_key_with(r#"{"type":"HS256","key":"another-key-of-the-same-length-0"}"#)
        );
        // A key set fetched from a URL has no key here to share, and a value
        // that is not JSON is somebody else's error to report.
        assert!(!config.shares_key_with(r#"{"jwk_url":"https://issuer.example/jwks"}"#));
        assert!(!config.shares_key_with("not json"));
    }

    #[test]
    fn a_generic_provider_names_every_endpoint_it_is_missing() {
        for name in [
            "DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT",
            "DONAT_SSO_GENERIC_TOKEN_ENDPOINT",
            "DONAT_SSO_GENERIC_USERINFO_ENDPOINT",
        ] {
            let mut env = with_generic();
            env.remove(name);
            assert!(error(&env).contains(name), "{name}");
            env.insert(name, "/relative".to_string());
            assert!(error(&env).contains(name), "{name}");
        }
    }

    #[test]
    fn google_needs_only_its_client_and_knows_its_own_endpoints() {
        let mut env = minimal();
        env.insert("DONAT_SSO_GOOGLE_CLIENT_ID", "g-client".to_string());
        assert!(error(&env).contains("DONAT_SSO_GOOGLE_CLIENT_SECRET"));
        env.insert("DONAT_SSO_GOOGLE_CLIENT_SECRET", "g-secret".to_string());
        let config = on(&env);
        let google = config.provider("google").expect("configured");
        assert_eq!(google.kind, ProviderKind::Google);
        assert_eq!(google.name, "Google");
        assert_eq!(
            google.authorization_endpoint,
            "https://accounts.google.com/o/oauth2/v2/auth"
        );
        assert_eq!(google.token_endpoint, "https://oauth2.googleapis.com/token");
        assert_eq!(google.attributes.user_id, "sub");
        assert_eq!(google.attributes.role, None, "Google names no role");
    }

    #[test]
    fn microsoft_addresses_the_tenant_it_is_given() {
        let mut env = minimal();
        env.insert("DONAT_SSO_MICROSOFT_CLIENT_ID", "m-client".to_string());
        env.insert("DONAT_SSO_MICROSOFT_CLIENT_SECRET", "m-secret".to_string());
        let common = on(&env);
        assert_eq!(
            common
                .provider("microsoft")
                .expect("configured")
                .token_endpoint,
            "https://login.microsoftonline.com/common/oauth2/v2.0/token"
        );
        env.insert("DONAT_SSO_MICROSOFT_TENANT", "contoso.example".to_string());
        let config = on(&env);
        let microsoft = config.provider("microsoft").expect("configured");
        assert_eq!(
            microsoft.authorization_endpoint,
            "https://login.microsoftonline.com/contoso.example/oauth2/v2.0/authorize"
        );
        assert_eq!(
            microsoft.userinfo_endpoint,
            "https://graph.microsoft.com/v1.0/me"
        );
        assert_eq!(
            microsoft.graph_endpoint.as_deref(),
            Some("https://graph.microsoft.com/v1.0")
        );
        assert_eq!(microsoft.attributes.user_id, "id");
        assert_eq!(microsoft.attributes.email_fallback.as_deref(), Some("mail"));

        env.insert(
            "DONAT_SSO_MICROSOFT_TENANT",
            "contoso/../common".to_string(),
        );
        assert!(error(&env).contains("DONAT_SSO_MICROSOFT_TENANT"));
    }

    #[test]
    fn several_providers_are_offered_in_a_fixed_order() {
        let mut env = with_generic();
        env.insert("DONAT_SSO_MICROSOFT_CLIENT_ID", "m".to_string());
        env.insert("DONAT_SSO_MICROSOFT_CLIENT_SECRET", "m".to_string());
        env.insert("DONAT_SSO_GOOGLE_CLIENT_ID", "g".to_string());
        env.insert("DONAT_SSO_GOOGLE_CLIENT_SECRET", "g".to_string());
        env.insert("DONAT_SSO_GENERIC_DISPLAY_NAME", "Okta".to_string());
        let config = on(&env);
        let offered: Vec<(&str, &str)> = config
            .sso
            .as_ref()
            .expect("providers")
            .providers
            .iter()
            .map(|provider| (provider.id, provider.name.as_str()))
            .collect();
        assert_eq!(
            offered,
            [
                ("google", "Google"),
                ("microsoft", "Microsoft"),
                ("generic", "Okta")
            ]
        );
    }

    #[test]
    fn a_provider_setting_without_its_client_is_refused_by_name() {
        let mut env = minimal();
        env.insert("DONAT_SSO_GENERIC_SCOPE", "openid".to_string());
        let message = error(&env);
        assert!(message.contains("DONAT_SSO_GENERIC_SCOPE"), "{message}");
        assert!(message.contains("DONAT_SSO_GENERIC_CLIENT_ID"), "{message}");
    }

    #[test]
    fn a_password_is_the_way_in_exactly_when_nothing_else_is_unless_said() {
        assert!(on(&minimal()).password.is_some());
        assert!(on(&with_generic()).password.is_none());

        let mut both = with_generic();
        both.insert("DONAT_AUTH_PASSWORD", "true".to_string());
        assert!(on(&both).password.is_some());

        let mut neither = minimal();
        neither.insert("DONAT_AUTH_PASSWORD", "false".to_string());
        assert!(error(&neither).contains("nobody could sign in"));

        let mut unreadable = minimal();
        unreadable.insert("DONAT_AUTH_PASSWORD", "yes".to_string());
        assert!(error(&unreadable).contains("DONAT_AUTH_PASSWORD"));
    }

    #[test]
    fn the_minimum_password_length_cannot_be_lowered_below_the_default() {
        let mut env = minimal();
        env.insert("DONAT_AUTH_PASSWORD_MIN_LENGTH", "14".to_string());
        assert_eq!(on(&env).password, Some(PasswordPolicy::length(14)));
        for unusable in ["4", "0", "many", "500"] {
            env.insert("DONAT_AUTH_PASSWORD_MIN_LENGTH", unusable.to_string());
            assert!(
                error(&env).contains("DONAT_AUTH_PASSWORD_MIN_LENGTH"),
                "{unusable}"
            );
        }
    }

    #[test]
    fn registration_needs_a_password_to_register_with() {
        let mut env = minimal();
        env.insert("DONAT_AUTH_SIGNUP_ROLE", "customer".to_string());
        assert_eq!(on(&env).signup_role.as_deref(), Some("customer"));

        let mut sso_only = with_generic();
        sso_only.insert("DONAT_AUTH_SIGNUP_ROLE", "customer".to_string());
        assert!(error(&sso_only).contains("DONAT_AUTH_SIGNUP_ROLE"));
    }

    #[test]
    fn recovery_is_off_until_said_and_needs_a_password_to_recover() {
        let mut env = minimal();
        env.insert("DONAT_AUTH_RECOVERY", "true".to_string());
        assert!(on(&env).recovery);
        env.insert("DONAT_AUTH_RECOVERY", "false".to_string());
        assert!(!on(&env).recovery);
        env.insert("DONAT_AUTH_RECOVERY", "yes".to_string());
        assert!(error(&env).contains("DONAT_AUTH_RECOVERY"));

        let mut sso_only = with_generic();
        sso_only.insert("DONAT_AUTH_RECOVERY", "true".to_string());
        assert!(error(&sso_only).contains("DONAT_AUTH_RECOVERY"));
    }

    #[test]
    fn composition_rules_are_off_until_a_deployment_names_them() {
        assert_eq!(
            on(&minimal()).password.expect("a password login").require,
            Composition::default()
        );
        let mut env = minimal();
        env.insert(
            "DONAT_AUTH_PASSWORD_REQUIRE",
            " Uppercase, digit ,special".to_string(),
        );
        assert_eq!(
            on(&env).password.expect("a password login").require,
            Composition {
                uppercase: true,
                lowercase: false,
                digit: true,
                special: true,
            }
        );
        env.insert("DONAT_AUTH_PASSWORD_REQUIRE", "digit,symbols".to_string());
        let message = error(&env);
        assert!(message.contains("DONAT_AUTH_PASSWORD_REQUIRE"), "{message}");
        assert!(message.contains("\"symbols\""), "{message}");
        env.insert("DONAT_AUTH_PASSWORD_REQUIRE", " , ".to_string());
        assert!(error(&env).contains("names nothing"));

        let mut sso_only = with_generic();
        sso_only.insert("DONAT_AUTH_PASSWORD_REQUIRE", "digit".to_string());
        assert!(error(&sso_only).contains("DONAT_AUTH_PASSWORD_REQUIRE"));
    }

    #[test]
    fn breach_screening_is_off_until_said_and_asks_where_it_is_told() {
        assert_eq!(
            on(&minimal())
                .password
                .expect("a password login")
                .breach_api,
            None
        );
        let mut env = minimal();
        env.insert("DONAT_AUTH_PASSWORD_BREACH_CHECK", "true".to_string());
        assert_eq!(
            on(&env)
                .password
                .expect("a password login")
                .breach_api
                .as_deref(),
            Some(DEFAULT_BREACH_API)
        );
        for local in [
            "http://127.0.0.1:9/range",
            "https://breaches.example.com/range",
        ] {
            env.insert("DONAT_AUTH_PASSWORD_BREACH_API", local.to_string());
            assert_eq!(
                on(&env)
                    .password
                    .expect("a password login")
                    .breach_api
                    .as_deref(),
                Some(local)
            );
        }
        env.insert(
            "DONAT_AUTH_PASSWORD_BREACH_API",
            "http://breaches.example.com/range".to_string(),
        );
        let message = error(&env);
        assert!(
            message.contains("DONAT_AUTH_PASSWORD_BREACH_API"),
            "{message}"
        );
        assert!(message.contains("must be https"), "{message}");
        env.insert("DONAT_AUTH_PASSWORD_BREACH_API", "not a url".to_string());
        assert!(error(&env).contains("DONAT_AUTH_PASSWORD_BREACH_API"));

        // An address with nothing asking it is a configuration that does
        // nothing, and is said to be.
        let mut stray = minimal();
        stray.insert(
            "DONAT_AUTH_PASSWORD_BREACH_API",
            "https://breaches.example.com/range".to_string(),
        );
        let message = error(&stray);
        assert!(
            message.contains("DONAT_AUTH_PASSWORD_BREACH_CHECK"),
            "{message}"
        );
        stray.insert("DONAT_AUTH_PASSWORD_BREACH_CHECK", "false".to_string());
        assert!(error(&stray).contains("DONAT_AUTH_PASSWORD_BREACH_API"));
        stray.insert("DONAT_AUTH_PASSWORD_BREACH_CHECK", "yes".to_string());
        assert!(error(&stray).contains("DONAT_AUTH_PASSWORD_BREACH_CHECK"));

        let mut sso_only = with_generic();
        sso_only.insert("DONAT_AUTH_PASSWORD_BREACH_CHECK", "true".to_string());
        assert!(error(&sso_only).contains("DONAT_AUTH_PASSWORD_BREACH_CHECK"));
    }

    #[test]
    fn allowed_domains_are_trimmed_and_lower_cased() {
        let mut env = with_generic();
        env.insert(
            "DONAT_SSO_ALLOWED_EMAIL_DOMAINS",
            " Example.com, example.org ,".to_string(),
        );
        assert_eq!(
            on(&env).sso.expect("providers").allowed_email_domains,
            Some(vec!["example.com".to_string(), "example.org".to_string()])
        );
        env.insert("DONAT_SSO_ALLOWED_EMAIL_DOMAINS", " , ".to_string());
        assert!(error(&env).contains("names no domain"));
    }

    #[test]
    fn single_sign_on_settings_need_a_provider() {
        for name in [
            "DONAT_SSO_DEFAULT_ROLE",
            "DONAT_SSO_REQUIRED_GROUP",
            "DONAT_SSO_ROLE_MAPPINGS",
            "DONAT_SSO_ALLOWED_EMAIL_DOMAINS",
        ] {
            let mut env = minimal();
            env.insert(name, r#"{"group_claim":"g","roles":{}}"#.to_string());
            let message = error(&env);
            assert!(message.contains(name), "{message}");
            assert!(message.contains("no single sign-on provider"), "{message}");
        }
    }

    #[test]
    fn a_required_group_needs_to_know_where_groups_are() {
        let mut env = with_generic();
        env.insert("DONAT_SSO_REQUIRED_GROUP", "staff".to_string());
        assert!(error(&env).contains("group_claim"));
        env.insert(
            "DONAT_SSO_ROLE_MAPPINGS",
            r#"{"group_claim":"groups","roles":{}}"#.to_string(),
        );
        assert_eq!(
            on(&env).sso.expect("providers").required_group.as_deref(),
            Some("staff")
        );
    }

    #[test]
    fn role_mappings_keep_the_order_they_were_declared_in() {
        let mut env = with_generic();
        env.insert(
            "DONAT_SSO_ROLE_MAPPINGS",
            r#"{"group_claim":"realm.groups","default_role":"viewer",
                "roles":{"operator":["ops"],"auditor":["everyone","audit"]}}"#
                .to_string(),
        );
        assert_eq!(
            on(&env).sso.expect("providers").role_mappings,
            Some(RoleMappings {
                group_claim: "realm.groups".to_string(),
                default_role: Some("viewer".to_string()),
                roles: vec![
                    ("operator".to_string(), vec!["ops".to_string()]),
                    (
                        "auditor".to_string(),
                        vec!["everyone".to_string(), "audit".to_string()]
                    ),
                ],
            })
        );
    }

    #[test]
    fn a_role_mapping_the_engine_cannot_read_is_refused() {
        for (raw, expected) in [
            ("not json", "not valid JSON"),
            ("[]", "must be a JSON object"),
            (r#"{"roles":{}}"#, "group_claim"),
            (r#"{"group_claim":"g"}"#, "roles must be an object"),
            (r#"{"group_claim":"g","roles":{"a":"ops"}}"#, "roles.a"),
            (r#"{"group_claim":"g","roles":{},"rolez":1}"#, "rolez"),
        ] {
            let mut env = with_generic();
            env.insert("DONAT_SSO_ROLE_MAPPINGS", raw.to_string());
            let message = error(&env);
            assert!(message.contains(expected), "{raw}: {message}");
        }
    }

    #[test]
    fn the_verifier_checks_the_key_and_the_issuer_this_configuration_signs_with() {
        let verifier: Json = serde_json::from_str(&on(&minimal()).verifier()).expect("JSON");
        assert_eq!(
            verifier,
            serde_json::json!({
                "type": "HS256",
                "key": KEY,
                "issuer": "https://app.example.com",
            })
        );
    }
}
