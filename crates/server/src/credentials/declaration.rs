//! The deploy-time half: what metadata declares, resolved and checked once.
//!
//! Everything here is fixed before the process opens a listener or the CLI
//! does any work. Nothing in a provider response, a process input, or an
//! operator flag can change an endpoint, a scope, or a client identity after
//! this point — which is what makes "the connector's compiled token origin" a
//! real constraint rather than a hope.

use std::fmt;
use std::time::Duration;

use donat_metadata::{ConnectorInstance, ConnectorOauth2, Metadata, SecretRef};

use super::keys::CredentialIdentity;

/// The default `refresh_skew` from spec 011 §6: an access token inside this
/// window is treated as already expired, so a token does not die in flight
/// between the check and the provider request.
pub const DEFAULT_REFRESH_SKEW: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclarationError {
    UnknownInstance {
        instance: String,
    },
    NotOauth2 {
        instance: String,
    },
    /// A URL that is not a URL, or one this engine will not send a secret to.
    BadEndpoint {
        instance: String,
        field: &'static str,
    },
    /// Named, never valued.
    MissingEnvironment {
        instance: String,
        variable: String,
    },
    NoScopes {
        instance: String,
    },
    /// One of the above, about an `mcp.yaml` upstream's `credential.oauth2`
    /// rather than a connector instance's `config.oauth2`.
    Upstream(Box<DeclarationError>),
}

impl DeclarationError {
    /// The sentence, about `owner` (`connector instance`, `upstream`) and its
    /// block `block` (`config.oauth2`, `credential.oauth2`).
    fn render(&self, owner: &str, block: &str) -> String {
        match self {
            Self::UnknownInstance { instance } => format!("no {owner} named `{instance}`"),
            Self::NotOauth2 { instance } => {
                format!("{owner} `{instance}` declares no `{block}` block")
            }
            Self::BadEndpoint { instance, field } => format!(
                "{owner} `{instance}`: `{block}.{field}` must be an https URL (http is accepted \
                 only for a loopback host)"
            ),
            Self::MissingEnvironment { instance, variable } => {
                format!("{owner} `{instance}` requires environment variable `{variable}`")
            }
            Self::NoScopes { instance } => format!(
                "{owner} `{instance}`: `{block}.scopes` must not be empty; a credential with no \
                 declared scopes cannot be verified against what was granted"
            ),
            Self::Upstream(inner) => inner.render("upstream", "credential.oauth2"),
        }
    }
}

impl fmt::Display for DeclarationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.render("connector instance", "config.oauth2"))
    }
}

impl std::error::Error for DeclarationError {}

/// A resolved, validated OAuth2 connector instance.
pub struct OauthDeclaration {
    pub source: String,
    /// The connector module.
    pub connector: String,
    /// The connector instance name.
    pub instance: String,
    pub authorization_endpoint: String,
    /// The one origin a code or refresh token is ever exchanged at.
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub refresh_skew: Duration,
    /// For an upstream or a connector instance held per person (spec 021 §3,
    /// ADR declarative-saas/102): the session variable that names the person
    /// a call is made for. `None` for one the deployment holds.
    pub person: Option<String>,
    client_id: String,
    client_secret: Option<String>,
}

impl fmt::Debug for OauthDeclaration {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OauthDeclaration")
            .field("source", &self.source)
            .field("connector", &self.connector)
            .field("instance", &self.instance)
            .field("token_endpoint", &self.token_endpoint)
            .field("scopes", &self.scopes)
            .field("client_id", &"redacted")
            .field("client_secret", &self.client_secret.is_some())
            .finish()
    }
}

impl OauthDeclaration {
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn client_secret(&self) -> Option<&str> {
        self.client_secret.as_deref()
    }

    /// The row identity for one provider account the deployment holds under
    /// this instance.
    pub fn identity(&self, subject: &str) -> CredentialIdentity {
        self.identity_for(subject, &Holder::Deployment)
    }

    /// The row identity for one provider account of `holder` under this
    /// instance.
    pub fn identity_for(&self, subject: &str, holder: &Holder) -> CredentialIdentity {
        let (holder_tenant, holder) = holder.columns();
        CredentialIdentity {
            source: self.source.clone(),
            connector: self.connector.clone(),
            instance: self.instance.clone(),
            subject: subject.to_owned(),
            token_origin: self.token_endpoint.clone(),
            holder_tenant: holder_tenant.to_owned(),
            holder: holder.to_owned(),
        }
    }

    /// Whether each person's own account is used, rather than one the
    /// deployment holds.
    pub fn per_person(&self) -> bool {
        self.person.is_some()
    }

    /// Resolve one `mcp.yaml` upstream's `credential.oauth2`, as connector
    /// `mcp` and instance = the upstream's name. `source` is the source its
    /// credential is kept in.
    pub fn resolve_upstream(
        metadata: &Metadata,
        source: &str,
        upstream: &str,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, DeclarationError> {
        let declared = metadata
            .mcp
            .upstreams
            .iter()
            .find(|candidate| candidate.name == upstream)
            .ok_or_else(|| {
                DeclarationError::Upstream(Box::new(DeclarationError::UnknownInstance {
                    instance: upstream.to_owned(),
                }))
            })?;
        Self::for_upstream(source, declared, read_env)
    }

    /// [`OauthDeclaration::resolve_upstream`] for an upstream already in
    /// hand — `donat mcp pin` reads `mcp.yaml` alone, before the pinned
    /// catalog the full metadata needs exists.
    pub fn for_upstream(
        source: &str,
        declared: &donat_metadata::upstreams::McpUpstream,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, DeclarationError> {
        let upstream = declared.name.as_str();
        let oauth2 = declared.credential.oauth2().ok_or_else(|| {
            DeclarationError::Upstream(Box::new(DeclarationError::NotOauth2 {
                instance: upstream.to_owned(),
            }))
        })?;
        Self::from_declared(
            source,
            upstream,
            donat_metadata::upstreams::CREDENTIAL_CONNECTOR,
            &oauth2.as_connector_oauth2(),
            read_env,
        )
        .map_err(|error| DeclarationError::Upstream(Box::new(error)))
    }

    /// Every OAuth2 upstream in the metadata, each with the source its
    /// credential is kept in, in declaration order.
    pub fn resolve_all_upstreams(
        metadata: &Metadata,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Vec<Self>, DeclarationError> {
        metadata
            .mcp
            .upstreams
            .iter()
            .filter_map(|upstream| {
                let oauth2 = upstream.credential.oauth2()?;
                let source = donat_metadata::upstreams::credential_source(metadata, oauth2);
                Some(Self::resolve_upstream(
                    metadata,
                    source,
                    &upstream.name,
                    read_env,
                ))
            })
            .collect()
    }

    /// Resolve one named instance, reading its secrets through `read_env`.
    pub fn resolve(
        metadata: &Metadata,
        source: &str,
        instance: &str,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, DeclarationError> {
        let declared = metadata
            .connectors
            .iter()
            .find(|candidate| candidate.name == instance)
            .ok_or_else(|| DeclarationError::UnknownInstance {
                instance: instance.to_owned(),
            })?;
        let oauth2 =
            declared
                .config
                .oauth2
                .as_ref()
                .ok_or_else(|| DeclarationError::NotOauth2 {
                    instance: instance.to_owned(),
                })?;
        Self::from_parts(source, declared, oauth2, read_env)
    }

    /// Every OAuth2 instance in the metadata, in declaration order.
    pub fn resolve_all(
        metadata: &Metadata,
        source: &str,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Vec<Self>, DeclarationError> {
        metadata
            .connectors
            .iter()
            .filter_map(|declared| {
                declared
                    .config
                    .oauth2
                    .as_ref()
                    .map(|oauth2| Self::from_parts(source, declared, oauth2, read_env))
            })
            .collect()
    }

    fn from_parts(
        source: &str,
        declared: &ConnectorInstance,
        oauth2: &ConnectorOauth2,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, DeclarationError> {
        Self::from_declared(source, &declared.name, &declared.module, oauth2, read_env)
    }

    fn from_declared(
        source: &str,
        instance: &str,
        connector: &str,
        oauth2: &ConnectorOauth2,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, DeclarationError> {
        let instance = instance.to_owned();
        for (field, raw) in [
            ("authorization_endpoint", &oauth2.authorization_endpoint),
            ("token_endpoint", &oauth2.token_endpoint),
        ] {
            if !secret_bearing_endpoint_is_acceptable(raw) {
                return Err(DeclarationError::BadEndpoint { instance, field });
            }
        }
        if let Some(revocation) = &oauth2.revocation_endpoint
            && !secret_bearing_endpoint_is_acceptable(revocation)
        {
            return Err(DeclarationError::BadEndpoint {
                instance,
                field: "revocation_endpoint",
            });
        }
        if url::Url::parse(&oauth2.redirect_uri).is_err() {
            return Err(DeclarationError::BadEndpoint {
                instance,
                field: "redirect_uri",
            });
        }
        if oauth2.scopes.is_empty() {
            return Err(DeclarationError::NoScopes { instance });
        }

        let client_id = read_secret(&instance, &oauth2.client_id, read_env)?;
        let client_secret = match &oauth2.client_secret {
            Some(reference) => Some(read_secret(&instance, reference, read_env)?),
            None => None,
        };

        Ok(Self {
            source: source.to_owned(),
            connector: connector.to_owned(),
            instance,
            authorization_endpoint: oauth2.authorization_endpoint.clone(),
            token_endpoint: oauth2.token_endpoint.clone(),
            revocation_endpoint: oauth2.revocation_endpoint.clone(),
            redirect_uri: oauth2.redirect_uri.clone(),
            scopes: oauth2.scopes.clone(),
            refresh_skew: oauth2
                .refresh_skew_seconds
                .map(Duration::from_secs)
                .unwrap_or(DEFAULT_REFRESH_SKEW),
            person: oauth2
                .per_person()
                .then(|| oauth2.person_variable().to_owned()),
            client_id,
            client_secret,
        })
    }
}

/// Whose account a credential row is: the deployment's, or one person's in
/// one tenant (spec 021 §3). A holder grants nothing — which tools a role may
/// call is `permissions:` — it only decides which upstream account a call is
/// made as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    Deployment,
    Person {
        /// As the tenant registry spells the key; empty without tenancy.
        tenant: String,
        person: String,
    },
}

impl Holder {
    /// `(holder_tenant, holder)` as the columns hold them.
    pub fn columns(&self) -> (&str, &str) {
        match self {
            Holder::Deployment => ("", ""),
            Holder::Person { tenant, person } => (tenant, person),
        }
    }
}

fn read_secret(
    instance: &str,
    reference: &SecretRef,
    read_env: &dyn Fn(&str) -> Option<String>,
) -> Result<String, DeclarationError> {
    read_env(&reference.value_from_env)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| DeclarationError::MissingEnvironment {
            instance: instance.to_owned(),
            variable: reference.value_from_env.clone(),
        })
}

/// An endpoint this engine is willing to send a client secret or a refresh
/// token to.
///
/// [[026-connector-egress-is-a-network-concern]] removed the engine's
/// reachability policy, and this is not one coming back: it says nothing about
/// which hosts are allowed. It says a bearer credential does not travel in
/// clear text. Loopback is the exception, because a test stub and a local
/// development provider have no certificate and never leave the machine.
fn secret_bearing_endpoint_is_acceptable(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    match url.scheme() {
        "https" => true,
        "http" => matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(oauth2: &str) -> Metadata {
        let yaml = format!(
            r#"
version: 3
connectors:
  - name: acme-main
    module: acme
    config:
      endpoint_identity: acme
      credential_identity: acme-oauth
{oauth2}
"#
        );
        serde_yaml::from_str(&yaml).expect("connector metadata parses")
    }

    const GOOD: &str = r#"      oauth2:
        authorization_endpoint: https://provider.example/oauth/authorize
        token_endpoint: https://provider.example/oauth/token
        redirect_uri: https://deploy.example/callback
        client_id:
          value_from_env: ACME_CLIENT_ID
        client_secret:
          value_from_env: ACME_CLIENT_SECRET
        scopes: [read, write]
"#;

    fn env(name: &str) -> Option<String> {
        match name {
            "ACME_CLIENT_ID" => Some("client-id".to_owned()),
            "ACME_CLIENT_SECRET" => Some("client-secret".to_owned()),
            _ => None,
        }
    }

    #[test]
    fn a_declared_instance_resolves_its_secrets_and_defaults() {
        let metadata = metadata(GOOD);
        let declaration = OauthDeclaration::resolve(&metadata, "default", "acme-main", &env)
            .expect("the declaration resolves");
        assert_eq!(declaration.connector, "acme");
        assert_eq!(declaration.instance, "acme-main");
        assert_eq!(declaration.client_id(), "client-id");
        assert_eq!(declaration.client_secret(), Some("client-secret"));
        assert_eq!(declaration.refresh_skew, DEFAULT_REFRESH_SKEW);
        assert_eq!(
            declaration.identity("acct_1").token_origin,
            "https://provider.example/oauth/token"
        );
    }

    /// A connector instance held per person names the variable its person
    /// is read by, and keys its rows by that person (ADR
    /// declarative-saas/102); one the deployment holds names none.
    #[test]
    fn a_connector_instance_says_whose_account_it_uses() {
        let person = metadata(&GOOD.replace(
            "        scopes: [read, write]\n",
            "        scopes: [read, write]\n        holder: person\n",
        ));
        let declaration = OauthDeclaration::resolve(&person, "default", "acme-main", &env)
            .expect("the declaration resolves");
        assert!(declaration.per_person());
        assert_eq!(declaration.person.as_deref(), Some("X-Donat-User-Id"));
        let holder = Holder::Person {
            tenant: String::new(),
            person: "alice".to_owned(),
        };
        assert!(
            declaration
                .identity_for("acct_1", &holder)
                .is_held_by_a_person()
        );

        let deployment = metadata(GOOD);
        let declaration = OauthDeclaration::resolve(&deployment, "default", "acme-main", &env)
            .expect("the declaration resolves");
        assert!(!declaration.per_person());
        assert_eq!(declaration.person, None);
    }

    #[test]
    fn a_resolved_declaration_never_prints_its_client_credentials() {
        let metadata = metadata(GOOD);
        let declaration = OauthDeclaration::resolve(&metadata, "default", "acme-main", &env)
            .expect("the declaration resolves");
        let rendered = format!("{declaration:?}");
        assert!(!rendered.contains("client-id"), "{rendered}");
        assert!(!rendered.contains("client-secret"), "{rendered}");
    }

    #[test]
    fn a_missing_variable_is_named_and_its_value_is_not() {
        let metadata = metadata(GOOD);
        let error = OauthDeclaration::resolve(&metadata, "default", "acme-main", &|name| {
            (name == "ACME_CLIENT_ID").then(|| "client-id".to_owned())
        })
        .expect_err("a missing client secret must fail");
        assert_eq!(
            error,
            DeclarationError::MissingEnvironment {
                instance: "acme-main".to_owned(),
                variable: "ACME_CLIENT_SECRET".to_owned(),
            }
        );
    }

    #[test]
    fn a_cleartext_endpoint_is_refused_unless_it_is_loopback() {
        let plain = metadata(
            r#"      oauth2:
        authorization_endpoint: https://provider.example/oauth/authorize
        token_endpoint: http://provider.example/oauth/token
        redirect_uri: https://deploy.example/callback
        client_id:
          value_from_env: ACME_CLIENT_ID
        scopes: [read]
"#,
        );
        assert_eq!(
            OauthDeclaration::resolve(&plain, "default", "acme-main", &env)
                .expect_err("a cleartext token endpoint must fail"),
            DeclarationError::BadEndpoint {
                instance: "acme-main".to_owned(),
                field: "token_endpoint",
            }
        );

        let loopback = metadata(
            r#"      oauth2:
        authorization_endpoint: http://127.0.0.1:9/authorize
        token_endpoint: http://127.0.0.1:9/token
        redirect_uri: http://127.0.0.1:9/callback
        client_id:
          value_from_env: ACME_CLIENT_ID
        scopes: [read]
"#,
        );
        OauthDeclaration::resolve(&loopback, "default", "acme-main", &env)
            .expect("a loopback stub is allowed");
    }

    #[test]
    fn an_instance_without_scopes_or_without_oauth_is_refused() {
        let no_scopes = metadata(
            r#"      oauth2:
        authorization_endpoint: https://provider.example/oauth/authorize
        token_endpoint: https://provider.example/oauth/token
        redirect_uri: https://deploy.example/callback
        client_id:
          value_from_env: ACME_CLIENT_ID
        scopes: []
"#,
        );
        assert_eq!(
            OauthDeclaration::resolve(&no_scopes, "default", "acme-main", &env)
                .expect_err("an empty scope list must fail"),
            DeclarationError::NoScopes {
                instance: "acme-main".to_owned()
            }
        );

        let none = metadata("");
        assert_eq!(
            OauthDeclaration::resolve(&none, "default", "acme-main", &env)
                .expect_err("a non-OAuth instance must fail"),
            DeclarationError::NotOauth2 {
                instance: "acme-main".to_owned()
            }
        );
        assert_eq!(
            OauthDeclaration::resolve(&none, "default", "missing", &env)
                .expect_err("an unknown instance must fail"),
            DeclarationError::UnknownInstance {
                instance: "missing".to_owned()
            }
        );
        assert!(
            OauthDeclaration::resolve_all(&none, "default", &env)
                .expect("metadata without OAuth resolves")
                .is_empty()
        );
    }

    fn upstream_metadata(holder: &str) -> Metadata {
        let mut metadata: Metadata = serde_yaml::from_str("version: 3\n").expect("parses");
        metadata.mcp = serde_yaml::from_str(&format!(
            r#"
upstreams:
  - name: jira
    url: https://mcp.example.com/mcp
    transport: streamable_http
    credential:
      oauth2:
        holder: {holder}
        authorization_endpoint: https://provider.example/oauth/authorize
        token_endpoint: https://provider.example/oauth/token
        redirect_uri: https://deploy.example/callback
        client_id: {{ value_from_env: ACME_CLIENT_ID }}
        scopes: [read]
    tools:
      - {{ upstream: search, name: jira_search, permissions: [staff] }}
"#
        ))
        .expect("mcp.yaml parses");
        metadata
    }

    #[test]
    fn an_upstream_resolves_as_connector_mcp_and_says_whose_account_it_uses() {
        let person = upstream_metadata("person");
        let declaration = OauthDeclaration::resolve_upstream(&person, "default", "jira", &env)
            .expect("the upstream resolves");
        assert_eq!(declaration.connector, "mcp");
        assert_eq!(declaration.instance, "jira");
        assert_eq!(declaration.person.as_deref(), Some("X-Donat-User-Id"));
        let holder = Holder::Person {
            tenant: "acme".to_owned(),
            person: "alice".to_owned(),
        };
        let identity = declaration.identity_for("acct_1", &holder);
        assert_eq!(
            (identity.holder_tenant.as_str(), identity.holder.as_str()),
            ("acme", "alice")
        );
        assert!(!declaration.identity("acct_1").is_held_by_a_person());

        let deployment = upstream_metadata("deployment");
        let all = OauthDeclaration::resolve_all_upstreams(&deployment, &env)
            .expect("the upstreams resolve");
        assert_eq!(all.len(), 1);
        assert!(!all[0].per_person());
        assert_eq!(all[0].source, "default");
    }

    #[test]
    fn an_upstream_refusal_names_the_upstream_and_its_credential_block() {
        let metadata = upstream_metadata("person");
        let error = OauthDeclaration::resolve_upstream(&metadata, "default", "jira", &|_| None)
            .expect_err("a missing client id must fail");
        assert_eq!(
            error.to_string(),
            "upstream `jira` requires environment variable `ACME_CLIENT_ID`"
        );
        let error = OauthDeclaration::resolve_upstream(&metadata, "default", "wiki", &env)
            .expect_err("an unknown upstream must fail");
        assert_eq!(error.to_string(), "no upstream named `wiki`");
        let mut plain = upstream_metadata("person");
        if let donat_metadata::upstreams::UpstreamCredential::Oauth2(credential) =
            &mut plain.mcp.upstreams[0].credential
        {
            credential.oauth2.token_endpoint = "http://provider.example/token".to_owned();
        }
        assert_eq!(
            OauthDeclaration::resolve_upstream(&plain, "default", "jira", &env)
                .expect_err("a cleartext endpoint must fail")
                .to_string(),
            "upstream `jira`: `credential.oauth2.token_endpoint` must be an https URL (http is \
             accepted only for a loopback host)"
        );
    }
}
