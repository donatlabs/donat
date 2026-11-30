//! A company's existing MCP servers, published through donat tool by tool
//! (spec 021, ADR api-surfaces/028).
//!
//! `mcp.yaml`'s `upstreams:` names an MCP server by address and publishes
//! chosen tools of it, under names of its own, to the roles it names. What a
//! published tool says and accepts is not read from the upstream while the
//! engine serves: `donat mcp pin` writes it once into
//! `mcp_upstreams/<upstream>.yaml`, the deployment reviews and commits that
//! file, and the engine serves exactly what it says — a description is text a
//! model obeys, so every word served was in a pull request.
//!
//! The engine calls an upstream as an MCP client with a credential the
//! deployment declared, never with the caller's donat session.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::LoadError;

/// The directory beside `mcp.yaml` that holds one pinned catalog per upstream.
pub const PIN_DIR: &str = "mcp_upstreams";
pub const DEFAULT_TIMEOUT_SECONDS: u32 = 30;
pub const DEFAULT_MAX_RESULT_BYTES: u32 = 1_048_576;
pub const DEFAULT_MAX_CONCURRENT: u32 = 16;

fn default_timeout() -> u32 {
    DEFAULT_TIMEOUT_SECONDS
}
fn default_max_result() -> u32 {
    DEFAULT_MAX_RESULT_BYTES
}
fn default_concurrency() -> u32 {
    DEFAULT_MAX_CONCURRENT
}

/// The engine's tool that says which company MCP servers a role reaches
/// through the gateway, listed to a role given at least one of their tools.
pub const DESCRIBE_UPSTREAMS: &str = "describe_upstreams";

/// The engine's tool that lists, for the caller, the connector instances
/// held per person the processes they start use, and whether their own
/// account at each is connected (ADR declarative-saas/102).
pub const DESCRIBE_MY_CONNECTIONS: &str = "describe_my_connections";

/// One MCP server a deployment publishes tools of.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct McpUpstream {
    pub name: String,
    pub url: String,
    pub transport: UpstreamTransport,
    pub credential: UpstreamCredential,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u32,
    #[serde(default = "default_max_result")]
    pub max_result_bytes: u32,
    #[serde(default = "default_concurrency")]
    pub max_concurrent: u32,
    #[serde(default)]
    pub tools: Vec<McpUpstreamTool>,
    /// What `mcp_upstreams/<name>.yaml` pinned, read beside `mcp.yaml`.
    #[serde(skip)]
    pub pin: Option<UpstreamPin>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamTransport {
    StreamableHttp,
}

/// How the engine authenticates to the upstream: nothing, a header whose
/// value comes from the environment, or an OAuth2 access token held by the
/// deployment or by each person. Never the caller's session.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum UpstreamCredential {
    /// `credential: none`.
    Word(CredentialWord),
    /// `credential: { header: { name, scheme?, value_from_env } }`.
    Header(HeaderCredential),
    /// `credential: { oauth2: { holder, … } }`.
    Oauth2(Oauth2Credential),
}

/// Read by the key it holds, so a mistake inside `header:` or `oauth2:` is
/// reported in its own words rather than as "no variant matched".
impl<'de> Deserialize<'de> for UpstreamCredential {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let value = serde_yaml::Value::deserialize(deserializer)?;
        let key = |name: &str| {
            value
                .as_mapping()
                .is_some_and(|map| map.len() == 1 && map.contains_key(name))
        };
        if value.as_str() == Some("none") {
            Ok(UpstreamCredential::Word(CredentialWord::None))
        } else if key("header") {
            serde_yaml::from_value(value)
                .map(UpstreamCredential::Header)
                .map_err(|error| D::Error::custom(format!("credential.header: {error}")))
        } else if key("oauth2") {
            serde_yaml::from_value(value)
                .map(UpstreamCredential::Oauth2)
                .map_err(|error| D::Error::custom(format!("credential.oauth2: {error}")))
        } else {
            Err(D::Error::custom(
                "credential is `none`, `{ header: { name, scheme?, value_from_env } }` or `{ oauth2: { holder: deployment | person, … } }`",
            ))
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Oauth2Credential {
    pub oauth2: UpstreamOauth2,
}

/// Whose account at the upstream (or a connector instance's provider) a call
/// is made as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialHolder {
    /// One account the deployment holds, authorized once by an operator.
    #[default]
    Deployment,
    /// The account of the person the verified session names, in their tenant.
    Person,
}

/// The session variable that names the person a per-person credential is
/// used for, when `person:` names none.
pub const DEFAULT_PERSON_VARIABLE: &str = "X-Donat-User-Id";

/// The connector instance's `config.oauth2` fields, plus whose account is
/// used. The token is kept in `donat.connector_credential` with connector
/// `mcp` and instance = the upstream's name, and obtained at deploy time by
/// `donat connector authorize --instance <upstream> [--holder <person>]`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamOauth2 {
    pub holder: CredentialHolder,
    /// `holder: person` only: the session variable naming the person.
    /// Defaults to [`DEFAULT_PERSON_VARIABLE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// The Postgres source whose `donat.connector_credential` keeps the
    /// token: the tenanted source by default, else `default`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    pub redirect_uri: String,
    pub client_id: crate::SecretRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<crate::SecretRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_skew_seconds: Option<u64>,
    /// Who obtains a person's first token: an operator with `donat connector
    /// authorize --holder` (the default), or the person, signed in to the
    /// engine, at `/connect/<upstream>` (ADR api-surfaces/033).
    #[serde(default, skip_serializing_if = "ConnectBy::is_operator")]
    pub connect: ConnectBy,
}

/// Who connects a person's account at an upstream.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectBy {
    /// An operator, at deploy time, one person at a time.
    #[default]
    Operator,
    /// The person themselves, signed in to the engine in their browser.
    Person,
}

impl ConnectBy {
    pub fn is_operator(&self) -> bool {
        *self == ConnectBy::Operator
    }
}

impl CredentialHolder {
    pub fn is_deployment(&self) -> bool {
        *self == CredentialHolder::Deployment
    }
}

/// The path, under the engine's public URL, a person connects their own
/// account at `upstream` from; the provider redirects back to it plus
/// `/callback`.
pub fn connect_path(upstream: &str) -> String {
    format!("/connect/{upstream}")
}

impl UpstreamOauth2 {
    /// The same declaration a connector instance's `config.oauth2` is, so
    /// one resolution, one authorization flow and one refresh path serve both.
    pub fn as_connector_oauth2(&self) -> crate::ConnectorOauth2 {
        crate::ConnectorOauth2 {
            authorization_endpoint: self.authorization_endpoint.clone(),
            token_endpoint: self.token_endpoint.clone(),
            revocation_endpoint: self.revocation_endpoint.clone(),
            redirect_uri: self.redirect_uri.clone(),
            client_id: self.client_id.clone(),
            client_secret: self.client_secret.clone(),
            scopes: self.scopes.clone(),
            refresh_skew_seconds: self.refresh_skew_seconds,
            holder: self.holder,
            person: self.person.clone(),
            connect: self.connect,
        }
    }

    /// The session variable naming the person, for `holder: person`.
    pub fn person_variable(&self) -> &str {
        self.person.as_deref().unwrap_or(DEFAULT_PERSON_VARIABLE)
    }

    /// Whether a person connects their own account, signed in to the engine.
    pub fn connected_by_person(&self) -> bool {
        self.connect == ConnectBy::Person
    }

    /// Whether each person's own account is used.
    pub fn per_person(&self) -> bool {
        self.holder == CredentialHolder::Person
    }
}

/// The connector name an upstream's OAuth2 credential is kept under in
/// `donat.connector_credential`; the instance is the upstream's name.
pub const CREDENTIAL_CONNECTOR: &str = "mcp";

/// The source an upstream's OAuth2 credential is kept in: the one
/// `credential.oauth2.source` names, else the tenanted source, else
/// `default`. The tenanted source comes first because a per-person row
/// carries its holder's tenant, and erasing a tenant is one connection to one
/// database.
pub fn credential_source<'a>(metadata: &'a crate::Metadata, oauth2: &'a UpstreamOauth2) -> &'a str {
    credential_source_with(metadata.tenancy.as_ref(), oauth2)
}

/// [`credential_source`] from `tenancy.yaml` alone, for a command that reads
/// it beside `mcp.yaml` before the whole deployment loads.
pub fn credential_source_with<'a>(
    tenancy: Option<&'a crate::TenancyMetadata>,
    oauth2: &'a UpstreamOauth2,
) -> &'a str {
    match (&oauth2.source, tenancy) {
        (Some(source), _) => source,
        (None, Some(tenancy)) => &tenancy.source,
        (None, None) => "default",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialWord {
    None,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderCredential {
    pub header: UpstreamHeader,
}

impl UpstreamCredential {
    /// The header the engine authenticates with, when there is one.
    pub fn header(&self) -> Option<&UpstreamHeader> {
        match self {
            UpstreamCredential::Word(CredentialWord::None) => None,
            UpstreamCredential::Header(credential) => Some(&credential.header),
            UpstreamCredential::Oauth2(_) => None,
        }
    }

    /// The OAuth2 declaration, when the upstream is called with a token.
    pub fn oauth2(&self) -> Option<&UpstreamOauth2> {
        match self {
            UpstreamCredential::Oauth2(credential) => Some(&credential.oauth2),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamHeader {
    pub name: String,
    #[serde(default)]
    pub scheme: Option<String>,
    pub value_from_env: String,
}

/// One tool of the upstream, published under a name of the deployment's.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct McpUpstreamTool {
    /// The upstream's own tool name, verbatim.
    pub upstream: String,
    /// The published name.
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Replaces the pinned description when given.
    #[serde(default)]
    pub description: Option<String>,
    /// The analyst vouches that the tool only reads.
    #[serde(default)]
    pub reads_only: bool,
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Every call waits for a second person (`approval: { by }`); a call of
    /// an upstream tool is judged by no condition, as it has no typed
    /// arguments a rule could read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<crate::types::McpApproval>,
}

/// What `donat mcp pin` read from the upstream, for the tools the deployment
/// publishes.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamPin {
    pub upstream: String,
    pub url: String,
    pub pinned_at: String,
    pub protocol_version: String,
    #[serde(default)]
    pub server: Option<PinnedServer>,
    #[serde(default)]
    pub tools: Vec<PinnedTool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedServer {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedTool {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub input_schema: serde_json::Value,
}

impl McpUpstream {
    /// The pinned definition of the upstream tool `upstream`.
    pub fn pinned(&self, upstream: &str) -> Option<&PinnedTool> {
        self.pin
            .as_ref()?
            .tools
            .iter()
            .find(|tool| tool.name == upstream)
    }
}

/// Read the pinned catalog of every upstream from `<dir>/mcp_upstreams/`.
pub(crate) fn load_pins(dir: &Path, upstreams: &mut [McpUpstream]) -> Result<(), LoadError> {
    for upstream in upstreams.iter_mut() {
        let path = dir.join(PIN_DIR).join(format!("{}.yaml", upstream.name));
        if !path.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|source| LoadError::Io {
            path: path.clone(),
            source,
        })?;
        let pin: UpstreamPin = serde_yaml::from_str(&text).map_err(|source| LoadError::Yaml {
            path: path.clone(),
            source,
        })?;
        upstream.pin = Some(pin);
    }
    Ok(())
}

/// Whether `name` may name an upstream: `[a-z][a-z0-9_]{0,31}`.
fn is_upstream_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// An upstream's address: https, or http for a loopback host only; no user,
/// query or fragment. It is deploy-time configuration, never a caller's.
pub fn check_url(url: &str) -> Result<(), String> {
    let refuse = || {
        format!(
            "url `{url}` must be https (or http for localhost), with no user, query or fragment"
        )
    };
    let (scheme, rest) = url.split_once("://").ok_or_else(refuse)?;
    if rest.contains(['?', '#', '@']) || rest.is_empty() {
        return Err(refuse());
    }
    let host = rest.split('/').next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(host, port)| {
        if port.bytes().all(|b| b.is_ascii_digit()) {
            host
        } else {
            rest
        }
    });
    match scheme {
        "https" => Ok(()),
        "http" if matches!(host, "localhost" | "[::1]") || host.starts_with("127.") => Ok(()),
        _ => Err(refuse()),
    }
}

/// A pinned or declared text a reviewer could not read as it is: refused.
fn visible(what: &str, text: &str) -> Result<(), String> {
    if text.chars().any(|ch| {
        crate::knowledge::is_hidden_format_character(ch)
            || (ch.is_control() && ch != '\n' && ch != '\t')
    }) {
        return Err(format!(
            "{what} contains a control, bidirectional or invisible character"
        ));
    }
    Ok(())
}

/// What is decided about `upstreams:` while `mcp.yaml` is read. `names` holds
/// the published tool names already taken.
pub(crate) fn validate_upstreams(
    upstreams: &[McpUpstream],
    names: &mut HashSet<String>,
) -> Result<(), String> {
    let mut upstream_names = HashSet::new();
    for upstream in upstreams {
        let at = format!("upstreams[{}]", upstream.name);
        if !is_upstream_name(&upstream.name) {
            return Err(format!(
                "upstream name `{}` must be a lower-case letter, then letters, digits or '_', at most 32",
                upstream.name
            ));
        }
        if !upstream_names.insert(upstream.name.as_str()) {
            return Err(format!("upstream `{}` is declared twice", upstream.name));
        }
        check_url(&upstream.url).map_err(|message| format!("{at}: {message}"))?;
        if !(1..=120).contains(&upstream.timeout_seconds) {
            return Err(format!("{at}: timeout_seconds must be 1 to 120"));
        }
        if !(1024..=DEFAULT_MAX_RESULT_BYTES).contains(&upstream.max_result_bytes) {
            return Err(format!("{at}: max_result_bytes must be 1024 to 1048576"));
        }
        if !(1..=256).contains(&upstream.max_concurrent) {
            return Err(format!("{at}: max_concurrent must be 1 to 256"));
        }
        if let Some(header) = upstream.credential.header()
            && (header.name.is_empty()
                || !header
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || header.value_from_env.is_empty())
        {
            return Err(format!(
                "{at}: credential.header names a header (letters, digits, '-') and the variable its value is read from"
            ));
        }
        if let Some(oauth2) = upstream.credential.oauth2() {
            check_oauth2(&at, oauth2)?;
        }
        if upstream.tools.is_empty() {
            return Err(format!("{at} publishes no tool"));
        }
        let Some(pin) = &upstream.pin else {
            return Err(format!(
                "{at} has no pinned catalog: run `donat mcp pin --upstream {}` and commit {PIN_DIR}/{}.yaml",
                upstream.name, upstream.name
            ));
        };
        if pin.upstream != upstream.name || pin.url != upstream.url {
            return Err(format!(
                "{PIN_DIR}/{}.yaml was pinned for another upstream or address: pin it again",
                upstream.name
            ));
        }
        for tool in &upstream.tools {
            let tool_at = format!("{at}.tools[{}]", tool.name);
            if tool.name.is_empty()
                || !tool
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(format!(
                    "{tool_at}: a published name is letters, digits and '_'"
                ));
            }
            crate::loader::reserved_tool_name(&tool.name)?;
            if !names.insert(tool.name.clone()) {
                return Err(format!("duplicate tool name '{}'", tool.name));
            }
            if tool.permissions.is_empty() {
                return Err(format!("{tool_at} must declare at least one role"));
            }
            let Some(pinned) = upstream.pinned(&tool.upstream) else {
                return Err(format!(
                    "{tool_at}: `{}` is not in {PIN_DIR}/{}.yaml: pin it again",
                    tool.upstream, upstream.name
                ));
            };
            if !pinned.input_schema.is_object() {
                return Err(format!(
                    "{tool_at}: the pinned input schema is not an object"
                ));
            }
            for (what, text) in [
                ("the description", tool.description.as_deref()),
                ("the pinned description", pinned.description.as_deref()),
                ("the title", tool.title.as_deref()),
            ] {
                if let Some(text) = text {
                    visible(&format!("{tool_at}: {what}"), text)?;
                }
            }
            visible(
                &format!("{tool_at}: the pinned input schema"),
                &pinned.input_schema.to_string(),
            )?;
        }
    }
    Ok(())
}

/// What `credential.oauth2` must say by itself: whose account, and for a
/// person's, which session variable names the person — never one that names a
/// role, which everyone acting in the role shares.
fn check_oauth2(at: &str, oauth2: &UpstreamOauth2) -> Result<(), String> {
    let field = format!("{at}.credential.oauth2");
    if oauth2.scopes.is_empty() {
        return Err(format!(
            "{field}.scopes must not be empty; a credential with no declared scopes cannot be verified against what was granted"
        ));
    }
    check_holder(
        &field,
        oauth2.holder,
        oauth2.person.as_deref(),
        oauth2.connect,
    )
}

/// Whose account an OAuth2 credential is — an upstream's `credential.oauth2`
/// or a connector instance's `config.oauth2`, written at `field` — checked by
/// itself: `connect: person` only for a person's account named by the
/// engine's own sign-in, and a person never named by a variable that names a
/// role. One function for both, so the two say the same thing.
pub(crate) fn check_holder(
    field: &str,
    holder: CredentialHolder,
    person: Option<&str>,
    connect: ConnectBy,
) -> Result<(), String> {
    let person_variable = person.unwrap_or(DEFAULT_PERSON_VARIABLE);
    if connect == ConnectBy::Person {
        // The route reads the person from the engine's own session, which
        // names them by `X-Donat-User-Id`, and writes a person's row only.
        if holder != CredentialHolder::Person {
            return Err(format!(
                "{field}.connect: person lets each person connect their own account, so it needs `holder: person`"
            ));
        }
        if !crate::knowledge::same_session_variable(person_variable, DEFAULT_PERSON_VARIABLE) {
            return Err(format!(
                "{field}.connect: person reads the person from the engine's own sign-in, which names them by `{DEFAULT_PERSON_VARIABLE}`; remove `person: {person_variable}`"
            ));
        }
    }
    match (holder, person) {
        (CredentialHolder::Deployment, Some(_)) => Err(format!(
            "{field}.person names a person, but `holder: deployment` uses one account for everyone; say `holder: person` or remove `person`"
        )),
        (CredentialHolder::Deployment, None) => Ok(()),
        (CredentialHolder::Person, _) => {
            if !crate::knowledge::is_session_variable(person_variable) {
                return Err(format!(
                    "{field}.person `{person_variable}` must be a session variable (X-Donat-…)"
                ));
            }
            if crate::knowledge::names_a_role(person_variable) {
                return Err(format!(
                    "{field}.person `{person_variable}` names a role, not a person: everyone acting in the role would share one account"
                ));
            }
            Ok(())
        }
    }
}

/// A person's account is never keyed by the tenant: `field.person` naming
/// `tenancy.yaml`'s variable would give everyone in a tenant one account.
fn check_person_is_not_the_tenant(
    metadata: &crate::Metadata,
    field: &str,
    per_person: bool,
    person_variable: &str,
) -> Result<(), String> {
    if let Some(tenancy) = &metadata.tenancy
        && per_person
        && crate::knowledge::same_session_variable(&tenancy.variable, person_variable)
    {
        return Err(format!(
            "{field}.person `{person_variable}` is the tenant of tenancy.yaml, not a person: everyone in the tenant would share one account"
        ));
    }
    Ok(())
}

/// What a connector instance's `config.oauth2` says about whose account it
/// is (ADR declarative-saas/102): the same refusals as an upstream's, checked
/// against the composition that serves it.
pub(crate) fn validate_connector_credentials(metadata: &crate::Metadata) -> Result<(), String> {
    for instance in &metadata.connectors {
        let Some(oauth2) = &instance.config.oauth2 else {
            continue;
        };
        let field = format!("connectors[{}].config.oauth2", instance.name);
        check_holder(
            &field,
            oauth2.holder,
            oauth2.person.as_deref(),
            oauth2.connect,
        )?;
        check_person_is_not_the_tenant(
            metadata,
            &field,
            oauth2.per_person(),
            oauth2.person_variable(),
        )?;
    }
    Ok(())
}

/// What `upstreams:` names, checked against the composition that serves it:
/// an upstream's name is also a connector instance name to `donat connector
/// authorize`, and a credential's person and source are read against
/// `tenancy.yaml` and the deployment's sources.
pub(crate) fn validate_upstream_references(metadata: &crate::Metadata) -> Result<(), String> {
    for upstream in &metadata.mcp.upstreams {
        if metadata
            .connectors
            .iter()
            .any(|instance| instance.name == upstream.name)
        {
            return Err(format!(
                "upstream `{}` has the name of a connector instance; the two share `donat connector authorize --instance` and must differ",
                upstream.name
            ));
        }
        let Some(oauth2) = upstream.credential.oauth2() else {
            continue;
        };
        let field = format!("upstreams[{}].credential.oauth2", upstream.name);
        check_person_is_not_the_tenant(
            metadata,
            &field,
            oauth2.per_person(),
            oauth2.person_variable(),
        )?;
        let name = credential_source(metadata, oauth2);
        // A deployment that declares no source is served from `default`,
        // which the engine adds at boot.
        if metadata.sources.is_empty() && name == "default" {
            continue;
        }
        let Some(source) = metadata.sources.iter().find(|source| source.name == name) else {
            return Err(format!(
                "{field}.source `{name}` is not a source of this deployment; the credential is kept in a Postgres source's donat.connector_credential"
            ));
        };
        if source.kind != crate::types::SourceKind::Postgres {
            return Err(format!(
                "{field}.source `{name}` is not a Postgres source; credentials are kept in Postgres"
            ));
        }
        if let Some(tenancy) = &metadata.tenancy
            && tenancy.source != name
        {
            return Err(format!(
                "{field}.source must be the tenanted source `{}`, so that erasing a tenant erases its people's credentials",
                tenancy.source
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_https_or_loopback_http() {
        assert!(check_url("https://mcp.example.com/v1/mcp").is_ok());
        assert!(check_url("http://localhost:8931/mcp").is_ok());
        assert!(check_url("http://127.0.0.1:9000/mcp").is_ok());
        assert!(check_url("http://mcp.example.com/mcp").is_err());
        assert!(check_url("https://user:pw@mcp.example.com/mcp").is_err());
        assert!(check_url("https://mcp.example.com/mcp?x=1").is_err());
        assert!(check_url("ftp://mcp.example.com").is_err());
    }

    #[test]
    fn upstream_names_are_short_lower_case_words() {
        assert!(is_upstream_name("jira"));
        assert!(is_upstream_name("wiki_2"));
        assert!(!is_upstream_name("Jira"));
        assert!(!is_upstream_name("2wiki"));
        assert!(!is_upstream_name(""));
    }
}

#[cfg(test)]
mod load_tests {
    fn deployment(mcp: &str, pin: Option<&str>) -> String {
        deployment_with(mcp, pin, &[])
    }

    fn deployment_with(mcp: &str, pin: Option<&str>, extra: &[(&str, &str)]) -> String {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "donat_upstreams_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("mcp_upstreams")).unwrap();
        std::fs::write(root.join("version.yaml"), "version: 3\n").unwrap();
        std::fs::create_dir_all(root.join("databases")).unwrap();
        std::fs::write(
            root.join("databases/databases.yaml"),
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table: { schema: public, name: pet }\n      select_permissions:\n        - role: staff\n          permission: { columns: '*', filter: {} }\n",
        )
        .unwrap();
        std::fs::write(root.join("mcp.yaml"), mcp).unwrap();
        if let Some(pin) = pin {
            std::fs::write(root.join("mcp_upstreams/jira.yaml"), pin).unwrap();
        }
        for (path, text) in extra {
            std::fs::write(root.join(path), text).unwrap();
        }
        match crate::load_metadata_dir(&root) {
            Ok(_) => "loaded".to_string(),
            Err(error) => error.to_string(),
        }
    }

    const MCP: &str = "upstreams:\n  - name: jira\n    url: https://mcp.example.com/mcp\n    transport: streamable_http\n    credential: none\n    tools:\n      - { upstream: searchIssues, name: jira_search, permissions: [staff] }\n";
    const PIN: &str = "upstream: jira\nurl: https://mcp.example.com/mcp\npinned_at: 2026-11-29T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: searchIssues\n    description: Search issues.\n    input_schema: { type: object }\n";

    #[test]
    fn an_upstream_is_served_only_as_it_was_pinned() {
        assert_eq!(deployment(MCP, Some(PIN)), "loaded");
        let said = deployment(MCP, None);
        assert!(
            said.contains("has no pinned catalog: run `donat mcp pin --upstream jira`"),
            "{said}"
        );
        let said = deployment(MCP, Some(&PIN.replace("searchIssues", "listIssues")));
        assert!(
            said.contains("`searchIssues` is not in mcp_upstreams/jira.yaml"),
            "{said}"
        );
        let said = deployment(
            MCP,
            Some(&PIN.replace("mcp.example.com", "other.example.com")),
        );
        assert!(
            said.contains("was pinned for another upstream or address"),
            "{said}"
        );
        let hidden = PIN.replace(
            "description: Search issues.",
            "description: \"Search \\u202Eissues.\"",
        );
        let said = deployment(MCP, Some(&hidden));
        assert!(
            said.contains("contains a control, bidirectional or invisible character"),
            "{said}"
        );
        let said = deployment(
            &MCP.replace("https://", "http://"),
            Some(&PIN.replace("https://", "http://")),
        );
        assert!(
            said.contains("must be https (or http for localhost)"),
            "{said}"
        );
        let said = deployment(
            &MCP.replace("name: jira_search", "name: list_calls"),
            Some(PIN),
        );
        assert!(
            said.contains("reserved for the engine's journal tools"),
            "{said}"
        );
    }

    fn oauth2(holder_lines: &str) -> String {
        MCP.replace(
            "    credential: none\n",
            &format!(
                "    credential:\n      oauth2:\n{holder_lines}        authorization_endpoint: https://auth.example.com/authorize\n        token_endpoint: https://auth.example.com/token\n        redirect_uri: https://ops.example.com/oauth/jira\n        client_id: {{ value_from_env: JIRA_CLIENT_ID }}\n        scopes: [read]\n"
            ),
        )
    }

    #[test]
    fn an_oauth2_upstream_loads_held_by_the_deployment_or_by_each_person() {
        assert_eq!(
            deployment(&oauth2("        holder: deployment\n"), Some(PIN)),
            "loaded"
        );
        assert_eq!(
            deployment(&oauth2("        holder: person\n"), Some(PIN)),
            "loaded"
        );
        assert_eq!(
            deployment(
                &oauth2("        holder: person\n        person: X-Donat-Employee-Id\n"),
                Some(PIN)
            ),
            "loaded"
        );
    }

    #[test]
    fn a_person_connects_only_their_own_account_named_by_the_engines_sign_in() {
        assert_eq!(
            deployment(
                &oauth2("        holder: person\n        connect: person\n"),
                Some(PIN)
            ),
            "loaded"
        );
        for (lines, message) in [
            (
                "        holder: deployment\n        connect: person\n",
                "upstreams[jira].credential.oauth2.connect: person lets each person connect their own account, so it needs `holder: person`",
            ),
            (
                "        holder: person\n        person: X-Donat-Employee-Id\n        connect: person\n",
                "upstreams[jira].credential.oauth2.connect: person reads the person from the engine's own sign-in, which names them by `X-Donat-User-Id`; remove `person: X-Donat-Employee-Id`",
            ),
            (
                "        holder: person\n        connect: everyone\n",
                "unknown variant `everyone`, expected `operator` or `person`",
            ),
        ] {
            let said = deployment(&oauth2(lines), Some(PIN));
            assert!(said.contains(message), "{lines}\n{said}");
        }
        // Spelled another way, the default person is still the default.
        assert_eq!(
            deployment(
                &oauth2(
                    "        holder: person\n        person: x-hasura-user-id\n        connect: person\n"
                ),
                Some(PIN)
            ),
            "loaded"
        );
    }

    #[test]
    fn a_person_credential_is_never_keyed_by_a_role_or_a_tenant() {
        for (holder, message) in [
            (
                "        holder: person\n        person: X-Donat-Role\n",
                "upstreams[jira].credential.oauth2.person `X-Donat-Role` names a role, not a person: everyone acting in the role would share one account",
            ),
            (
                "        holder: person\n        person: x-hasura-default-role\n",
                "upstreams[jira].credential.oauth2.person `x-hasura-default-role` names a role, not a person: everyone acting in the role would share one account",
            ),
            (
                "        holder: person\n        person: employee\n",
                "upstreams[jira].credential.oauth2.person `employee` must be a session variable (X-Donat-…)",
            ),
            (
                "        holder: deployment\n        person: X-Donat-User-Id\n",
                "upstreams[jira].credential.oauth2.person names a person, but `holder: deployment` uses one account for everyone; say `holder: person` or remove `person`",
            ),
            (
                "        holder: somebody\n",
                "credential.oauth2: unknown variant `somebody`, expected `deployment` or `person`",
            ),
        ] {
            let said = deployment(&oauth2(holder), Some(PIN));
            assert!(said.contains(message), "{holder}\n{said}");
        }
        let said = deployment(
            &oauth2("        holder: person\n").replace("[read]", "[]"),
            Some(PIN),
        );
        assert!(
            said.contains("upstreams[jira].credential.oauth2.scopes must not be empty"),
            "{said}"
        );
        let tenancy = "source: default\nvariable: X-Donat-Tenant-Id\nkey: tenant_id\nregistry:\n  table: { schema: public, name: pet }\n  key: id\n  status: { column: status, serving: [active] }\n";
        let said = deployment_with(
            &oauth2("        holder: person\n        person: X-Hasura-Tenant-Id\n"),
            Some(PIN),
            &[("tenancy.yaml", tenancy)],
        );
        assert!(
            said.contains("upstreams[jira].credential.oauth2.person `X-Hasura-Tenant-Id` is the tenant of tenancy.yaml, not a person: everyone in the tenant would share one account"),
            "{said}"
        );
        let said = deployment_with(
            &oauth2("        holder: person\n        source: elsewhere\n"),
            Some(PIN),
            &[],
        );
        assert!(
            said.contains("upstreams[jira].credential.oauth2.source `elsewhere` is not a source of this deployment"),
            "{said}"
        );
        let connector = "- name: jira\n  module: http\n  config: {}\n";
        let said = deployment_with(
            &oauth2("        holder: deployment\n"),
            Some(PIN),
            &[("connectors.yaml", connector)],
        );
        assert!(
            said.contains("upstream `jira` has the name of a connector instance"),
            "{said}"
        );
    }

    /// A connector instance's `config.oauth2` says whose account it is with
    /// the same fields, and is refused with the same sentences, as an
    /// upstream's (ADR declarative-saas/102).
    #[test]
    fn a_connector_instance_held_per_person_is_refused_as_an_upstream_is() {
        let connector = |holder_lines: &str| {
            format!(
                "- name: crm\n  module: http\n  config:\n    oauth2:\n{holder_lines}      authorization_endpoint: https://auth.example.com/authorize\n      token_endpoint: https://auth.example.com/token\n      redirect_uri: https://ops.example.com/connect/crm/callback\n      client_id: {{ value_from_env: CRM_CLIENT_ID }}\n      scopes: [read]\n"
            )
        };
        let load = |holder_lines: &str, extra: &[(&str, &str)]| {
            let text = connector(holder_lines);
            let mut files = vec![("connectors.yaml", text.as_str())];
            files.extend_from_slice(extra);
            deployment_with(MCP, Some(PIN), &files)
        };
        for holder in [
            "",
            "      holder: deployment\n",
            "      holder: person\n",
            "      holder: person\n      person: X-Donat-Employee-Id\n",
            "      holder: person\n      connect: person\n",
            "      holder: person\n      person: x-hasura-user-id\n      connect: person\n",
        ] {
            assert_eq!(load(holder, &[]), "loaded", "{holder}");
        }
        for (holder, message) in [
            (
                "      holder: deployment\n      connect: person\n",
                "connectors[crm].config.oauth2.connect: person lets each person connect their own account, so it needs `holder: person`",
            ),
            (
                "      holder: person\n      person: X-Donat-Employee-Id\n      connect: person\n",
                "connectors[crm].config.oauth2.connect: person reads the person from the engine's own sign-in, which names them by `X-Donat-User-Id`; remove `person: X-Donat-Employee-Id`",
            ),
            (
                "      holder: person\n      person: X-Donat-Role\n",
                "connectors[crm].config.oauth2.person `X-Donat-Role` names a role, not a person: everyone acting in the role would share one account",
            ),
            (
                "      holder: person\n      person: employee\n",
                "connectors[crm].config.oauth2.person `employee` must be a session variable (X-Donat-…)",
            ),
            (
                "      person: X-Donat-User-Id\n",
                "connectors[crm].config.oauth2.person names a person, but `holder: deployment` uses one account for everyone; say `holder: person` or remove `person`",
            ),
            (
                "      holder: somebody\n",
                "unknown variant `somebody`, expected `deployment` or `person`",
            ),
        ] {
            let said = load(holder, &[]);
            assert!(said.contains(message), "{holder}\n{said}");
        }
        let tenancy = "source: default\nvariable: X-Donat-Tenant-Id\nkey: tenant_id\nregistry:\n  table: { schema: public, name: pet }\n  key: id\n  status: { column: status, serving: [active] }\n";
        let said = load(
            "      holder: person\n      person: X-Hasura-Tenant-Id\n",
            &[("tenancy.yaml", tenancy)],
        );
        assert!(
            said.contains("connectors[crm].config.oauth2.person `X-Hasura-Tenant-Id` is the tenant of tenancy.yaml, not a person: everyone in the tenant would share one account"),
            "{said}"
        );
    }

    #[test]
    fn an_upstream_tool_waits_for_approval_without_a_condition() {
        // A role that decides, declared by a permission.
        let with_manager = |mcp: &str| {
            mcp.replace(
                "permissions: [staff] }",
                "permissions: [staff], approval: { by: [staff] } }",
            )
        };
        // The only approver is the requester's own role: never approvable.
        let said = deployment(&with_manager(MCP), Some(PIN));
        assert!(said.contains("could never be approved"), "{said}");
        let conditional = MCP.replace(
            "permissions: [staff] }",
            "permissions: [staff], approval: { by: [staff], when: { rule: big, with: {} } } }",
        );
        let said = deployment(&conditional, Some(PIN));
        assert!(
            said.contains("upstream tool `jira_search`: approval.when is judged over a saved query's typed variables"),
            "{said}"
        );
        let twice = MCP.replace(
            "      - { upstream: searchIssues, name: jira_search, permissions: [staff] }\n",
            "      - { upstream: searchIssues, name: jira_search, permissions: [staff], approval: { by: [boss] } }\n      - { upstream: searchIssues, name: jira_search_free, permissions: [staff] }\n",
        );
        let said = deployment(&twice, Some(PIN));
        assert!(
            said.contains("a call could go round the approval"),
            "{said}"
        );
        let empty = MCP.replace(
            "permissions: [staff] }",
            "permissions: [staff], approval: { by: [] } }",
        );
        assert!(deployment(&empty, Some(PIN)).contains("approval.by must name at least one role"));
    }

    /// An approved call to an upstream called with an OAuth2 account is sent
    /// with the requester's own account, or the deployment's: either may wait
    /// for approval, and the approver needs no account there (ADR
    /// api-surfaces/034).
    #[test]
    fn an_oauth2_upstream_tool_may_wait_for_approval_whoever_holds_the_account() {
        // `boss` decides: a role the deployment grants something.
        let databases = (
            "databases/databases.yaml",
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table: { schema: public, name: pet }\n      select_permissions:\n        - role: staff\n          permission: { columns: '*', filter: {} }\n        - role: boss\n          permission: { columns: '*', filter: {} }\n",
        );
        for holder in ["person", "deployment"] {
            let supervised = oauth2(&format!("        holder: {holder}\n")).replace(
                "permissions: [staff] }",
                "permissions: [staff], approval: { by: [boss] } }",
            );
            assert_eq!(
                deployment_with(&supervised, Some(PIN), &[databases]),
                "loaded",
                "holder: {holder}"
            );
        }
        // What held before still holds: no condition, and no second door.
        let conditional = oauth2("        holder: person\n").replace(
            "permissions: [staff] }",
            "permissions: [staff], approval: { by: [boss], when: { rule: big, with: {} } } }",
        );
        let said = deployment_with(&conditional, Some(PIN), &[databases]);
        assert!(
            said.contains("upstream tool `jira_search`: approval.when is judged over a saved query's typed variables"),
            "{said}"
        );
        let twice = oauth2("        holder: person\n").replace(
            "      - { upstream: searchIssues, name: jira_search, permissions: [staff] }\n",
            "      - { upstream: searchIssues, name: jira_search, permissions: [staff], approval: { by: [boss] } }\n      - { upstream: searchIssues, name: jira_search_free, permissions: [staff] }\n",
        );
        let said = deployment_with(&twice, Some(PIN), &[databases]);
        assert!(
            said.contains("a call could go round the approval"),
            "{said}"
        );
    }
}
