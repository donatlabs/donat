//! The credential runtime: what a deployment resolves once, at boot, so that a
//! declared `config.oauth2` block is something the request path can act on.
//!
//! Everything expensive or fallible about a credential — reading
//! `DONAT_CREDENTIAL_KEY`, resolving the client identity from its `SecretRef`s,
//! parsing the endpoints, proving a stored credential exists — happens here,
//! before the listener binds. What is left for the attempt is a lookup, a
//! possible refresh, and one header.
//!
//! This is deliberately not a second configuration surface. It reads the same
//! deploy-time metadata every other connector setting comes from, it is
//! constructed exactly once, and it publishes no method that creates, widens, or
//! redirects a credential. The only thing the serving binary can do to a stored
//! row is replace the two token columns at the origin the row already names,
//! which is the property
//! [[declarative-saas/decisions/041-a-credential-the-engine-writes-is-still-not-an-admin-api]]
//! turns on.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use donat_metadata::Metadata;
use futures_util::future::BoxFuture;

use super::declaration::{DeclarationError, Holder, OauthDeclaration};
use super::keys::{KeyError, SealingKey};
use super::oauth::{self, CredentialFailure, HttpTokenExchange, TokenExchange};
use super::refresh::{self, AccessToken, AppliedHeader, Attempt, RefreshOptions};
use super::store;

/// A deployment that cannot resolve its credentials does not start.
///
/// Every variant names metadata identities or an environment variable *name*.
/// No resolved value, and no stored byte, can reach one — the types make that
/// so rather than a review having to check it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialRuntimeError {
    /// The sealing key is absent or malformed. Names only the variable.
    Key(KeyError),
    /// A declared `config.oauth2` block is not usable as written.
    Declaration(DeclarationError),
    /// The source-local credential store could not be read at startup.
    StoreUnreachable,
    /// The source's database was migrated before the credential table this
    /// binary reads: the sentence names the table or columns and the step.
    StoreBehind(String),
    /// Spec 011 §7: an instance that declares OAuth2 and has no stored
    /// credential is a startup failure, not an activity failure. A deployment
    /// in this state cannot run the activities that need it, and discovering
    /// that at the first attempt is the same defect as never applying the
    /// header at all.
    MissingCredential { instance: String },
    /// The same, for an `mcp.yaml` upstream the deployment holds one account
    /// at (spec 021 §9). One held per person is never missing: nobody has to
    /// have connected for the deployment to start.
    MissingUpstreamCredential { upstream: String, source: String },
    /// The stored grant covers fewer scopes than the instance declares.
    ///
    /// `donat connector authorize` refuses to *write* a row whose grant falls
    /// short, so this is the case where the declaration widened afterwards —
    /// a deployment enabled an operation that needs a scope the stored token
    /// was never granted. Discovering that at the first activity attempt is the
    /// same defect as never applying the header at all, so it is a startup
    /// failure like the one above (spec 014 §3.1).
    ScopeShortfall {
        instance: String,
        missing: Vec<String>,
    },
}

impl fmt::Display for CredentialRuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(error) => error.fmt(formatter),
            Self::Declaration(error) => error.fmt(formatter),
            Self::StoreUnreachable => formatter.write_str(
                "the source-local connector credential store could not be read at startup",
            ),
            Self::StoreBehind(problem) => formatter.write_str(problem),
            Self::MissingCredential { instance } => write!(
                formatter,
                "connector instance `{instance}` declares `config.oauth2` but has no stored \
                 credential; run `donat connector authorize` before serving"
            ),
            Self::MissingUpstreamCredential { upstream, source } => write!(
                formatter,
                "upstream `{upstream}` is called with the deployment's own OAuth2 account, which \
                 has no stored credential; run `donat connector authorize --source {source} \
                 --instance {upstream}` before serving"
            ),
            Self::ScopeShortfall { instance, missing } => write!(
                formatter,
                "connector instance `{instance}` has a stored credential that was granted fewer \
                 scopes than it declares; missing: {}; re-run `donat connector authorize`",
                missing.join(" ")
            ),
        }
    }
}

impl std::error::Error for CredentialRuntimeError {}

impl From<KeyError> for CredentialRuntimeError {
    fn from(error: KeyError) -> Self {
        Self::Key(error)
    }
}

impl From<DeclarationError> for CredentialRuntimeError {
    fn from(error: DeclarationError) -> Self {
        Self::Declaration(error)
    }
}

/// The resolved OAuth2 half of one deployment.
///
/// It is built once, holds no mutable state, and is shared by every attempt.
/// There is no cache of tokens in here on purpose: single flight is the
/// database row lock's job, and a per-binary cache would diverge between
/// replicas during a rolling deploy — which is exactly when two binaries run at
/// once (spec 011 §6).
pub struct CredentialRuntime {
    source: String,
    key: SealingKey,
    /// Keyed by connector *instance* name, which is what an activity names.
    declarations: BTreeMap<String, OauthDeclaration>,
    pool: deadpool_postgres::Pool,
    exchange: Arc<dyn TokenExchange>,
}

impl fmt::Debug for CredentialRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CredentialRuntime")
            .field("source", &self.source)
            .field("instances", &self.declarations.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl CredentialRuntime {
    /// Resolve every OAuth2 instance this deployment declares.
    ///
    /// `Ok(None)` means the deployment declares none, which is the common case
    /// and must not require `DONAT_CREDENTIAL_KEY`: the key is read only when
    /// something needs it.
    pub fn resolve(
        metadata: &Metadata,
        source: &str,
        pool: deadpool_postgres::Pool,
    ) -> Result<Option<Self>, CredentialRuntimeError> {
        Self::resolve_with(metadata, source, pool, &|name| {
            crate::secrets::current(name)
        })
    }

    /// [`CredentialRuntime::resolve`] with an explicit environment reader, so a
    /// test proves the resolution rules without mutating the process
    /// environment.
    pub fn resolve_with(
        metadata: &Metadata,
        source: &str,
        pool: deadpool_postgres::Pool,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, CredentialRuntimeError> {
        if !metadata
            .connectors
            .iter()
            .any(|instance| instance.config.oauth2.is_some())
        {
            return Ok(None);
        }
        let declarations = OauthDeclaration::resolve_all(metadata, source, read_env)?;
        let key = match read_env(super::keys::CREDENTIAL_KEY_ENV) {
            Some(raw) => SealingKey::from_base64(&raw)?,
            None => return Err(CredentialRuntimeError::Key(KeyError::Missing)),
        };
        Ok(Some(Self {
            source: source.to_owned(),
            key,
            declarations: declarations
                .into_iter()
                .map(|declaration| (declaration.instance.clone(), declaration))
                .collect(),
            pool,
            exchange: Arc::new(HttpTokenExchange::new()),
        }))
    }

    /// Resolve every `mcp.yaml` upstream that declares `credential.oauth2`,
    /// one runtime per source their credentials are kept in, each holding
    /// the upstreams of that source keyed by upstream name.
    ///
    /// `pool_of` opens the pool of a source. An empty answer means no upstream
    /// declares OAuth2, and needs no sealing key.
    pub fn resolve_upstreams_with(
        metadata: &Metadata,
        pool_of: &dyn Fn(&str) -> Result<deadpool_postgres::Pool, CredentialRuntimeError>,
        read_env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Vec<Self>, CredentialRuntimeError> {
        let declarations = OauthDeclaration::resolve_all_upstreams(metadata, read_env)?;
        if declarations.is_empty() {
            return Ok(Vec::new());
        }
        let mut by_source: BTreeMap<String, BTreeMap<String, OauthDeclaration>> = BTreeMap::new();
        for declaration in declarations {
            by_source
                .entry(declaration.source.clone())
                .or_default()
                .insert(declaration.instance.clone(), declaration);
        }
        let mut runtimes = Vec::new();
        for (source, declarations) in by_source {
            let key = match read_env(super::keys::CREDENTIAL_KEY_ENV) {
                Some(raw) => SealingKey::from_base64(&raw)?,
                None => return Err(CredentialRuntimeError::Key(KeyError::Missing)),
            };
            runtimes.push(Self {
                pool: pool_of(&source)?,
                source,
                key,
                declarations,
                exchange: Arc::new(HttpTokenExchange::new()),
            });
        }
        Ok(runtimes)
    }

    /// Whether the instance (or upstream) `instance` is held per person.
    pub fn per_person(&self, instance: &str) -> bool {
        self.declarations
            .get(instance)
            .is_some_and(OauthDeclaration::per_person)
    }

    /// The session variable naming the person a per-person `instance` is
    /// used for.
    pub fn person_variable(&self, instance: &str) -> Option<&str> {
        self.declarations.get(instance)?.person.as_deref()
    }

    /// The pool of the source the credentials are kept in.
    pub fn pool(&self) -> &deadpool_postgres::Pool {
        &self.pool
    }

    /// The source the credentials are kept in.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The resolved declaration of `instance`, for the routes a person
    /// connects their own account through (ADR api-surfaces/033): the same
    /// endpoints, client and scopes the operator's command uses.
    pub(crate) fn declaration(&self, instance: &str) -> Option<&OauthDeclaration> {
        self.declarations.get(instance)
    }

    /// The sealing key, for a value kept beside a credential — a pending
    /// connection's PKCE verifier.
    pub(crate) fn key(&self) -> &SealingKey {
        &self.key
    }

    /// The token endpoint client.
    pub(crate) fn exchange(&self) -> &dyn TokenExchange {
        self.exchange.as_ref()
    }

    /// Replace the token endpoint client. Tests use this so no test in this
    /// workspace ever reaches a real provider.
    pub fn with_exchange(mut self, exchange: Arc<dyn TokenExchange>) -> Self {
        self.exchange = exchange;
        self
    }

    /// Whether this instance's provider request carries an OAuth2 credential.
    pub fn declares(&self, instance: &str) -> bool {
        self.declarations.contains_key(instance)
    }

    /// The instances this runtime resolved, in declaration order.
    pub fn instances(&self) -> impl Iterator<Item = &str> {
        self.declarations.keys().map(String::as_str)
    }

    /// Prove every declared instance has a credential to use (spec 011 §7).
    ///
    /// An upstream held per person is not checked: nobody has to have
    /// connected for the deployment to start (spec 021 §9). Only rows the
    /// deployment holds answer for the others.
    pub async fn validate_stored_credentials(&self) -> Result<(), CredentialRuntimeError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|_| CredentialRuntimeError::StoreUnreachable)?;
        // A database migrated before the holder columns cannot answer the
        // statement below; say which step mends it, not that it failed.
        if let Some(problem) = super::schema::database_problem(&**client, &self.source)
            .await
            .map_err(|_| CredentialRuntimeError::StoreUnreachable)?
        {
            return Err(CredentialRuntimeError::StoreBehind(problem));
        }
        let stored = store::list(&**client, &self.source)
            .await
            .map_err(|_| CredentialRuntimeError::StoreUnreachable)?;
        for (instance, declaration) in &self.declarations {
            if declaration.per_person() {
                continue;
            }
            let Some(credential) = stored.iter().find(|credential| {
                &credential.instance == instance
                    && credential.connector == declaration.connector
                    && credential.holder.is_empty()
                    && credential.holder_tenant.is_empty()
            }) else {
                if declaration.connector == donat_metadata::upstreams::CREDENTIAL_CONNECTOR {
                    return Err(CredentialRuntimeError::MissingUpstreamCredential {
                        upstream: instance.clone(),
                        source: self.source.clone(),
                    });
                }
                return Err(CredentialRuntimeError::MissingCredential {
                    instance: instance.clone(),
                });
            };
            // What was *granted* has to cover what is declared. The scope names
            // are the deployment's own metadata and the provider's answer to
            // it, so the message can name them; no token value is involved.
            let missing =
                oauth::scope_shortfall(&declaration.scopes, Some(credential.scopes.as_slice()));
            if !missing.is_empty() {
                return Err(CredentialRuntimeError::ScopeShortfall {
                    instance: instance.clone(),
                    missing,
                });
            }
        }
        Ok(())
    }

    /// Run one provider attempt under a live `Authorization` header.
    ///
    /// This is a thin routing layer over [`refresh::with_access_token`] and
    /// deliberately reimplements none of it: the fast path, the row lock, the
    /// single forced refresh, the one replay, and the wipe of the applied
    /// header are all that function's, so there is exactly one description of
    /// how a credential is used.
    ///
    /// What this layer *does* own is the pooled connection, and it owns it for
    /// the token exchange only. Holding one across the provider request would
    /// couple a bounded pool to an unbounded external call: with
    /// `max_connections: 16` the seventeenth concurrent OAuth2 activity would
    /// wait on a checkout that has no timeout of its own, past its own deadline,
    /// for a connection nobody is using. The checkout is bounded by the
    /// attempt's budget for the same reason.
    pub async fn with_authorization<T>(
        &self,
        instance: &str,
        budget: Duration,
        scheme: &'static str,
        attempt: impl for<'a> FnMut(
            &'a AppliedHeader,
        ) -> BoxFuture<'a, Result<Attempt<T>, CredentialFailure>>,
    ) -> Result<T, CredentialFailure> {
        self.with_authorization_as(instance, &Holder::Deployment, budget, scheme, attempt)
            .await
    }

    /// [`CredentialRuntime::with_authorization`] with the account of
    /// `holder`: the deployment's, or one person's in one tenant (spec 021
    /// §3). The holder only chooses the row; it is never a permission input.
    pub async fn with_authorization_as<T>(
        &self,
        instance: &str,
        holder: &Holder,
        budget: Duration,
        scheme: &'static str,
        attempt: impl for<'a> FnMut(
            &'a AppliedHeader,
        ) -> BoxFuture<'a, Result<Attempt<T>, CredentialFailure>>,
    ) -> Result<T, CredentialFailure> {
        let declaration = self
            .declarations
            .get(instance)
            .ok_or(oauth::INSTANCE_NOT_DECLARED)?;
        // A per-person declaration is never used as the deployment's account,
        // nor a deployment's as a person's.
        if declaration.per_person() != matches!(holder, Holder::Person { .. }) {
            return Err(oauth::NO_CREDENTIAL);
        }
        let tokens = PooledTokens {
            runtime: self,
            declaration,
            holder,
            budget,
        };
        refresh::with_access_token(&tokens, scheme, attempt).await
    }

    /// One pooled connection, checked out inside the attempt's own budget.
    ///
    /// `deadpool`'s wait timeout is a deployment setting and defaults to none,
    /// so without this bound a saturated pool turns into an unbounded wait that
    /// no deadline in this call graph can interrupt.
    async fn checkout(
        &self,
        budget: Duration,
    ) -> Result<deadpool_postgres::Client, CredentialFailure> {
        match tokio::time::timeout(budget, self.pool.get()).await {
            Ok(Ok(client)) => Ok(client),
            Ok(Err(_)) | Err(_) => Err(oauth::DATABASE_UNAVAILABLE),
        }
    }

    /// The one provider account this instance holds.
    ///
    /// It is read per use rather than pinned at boot, so re-authorizing an
    /// instance takes effect without a restart. Spec 011 §9 keeps one instance
    /// to one account; more than one stored subject is therefore an operator
    /// error the attempt must name rather than pick between.
    async fn subject(
        &self,
        client: &tokio_postgres::Client,
        declaration: &OauthDeclaration,
        holder: &Holder,
    ) -> Result<String, CredentialFailure> {
        let (holder_tenant, holder) = holder.columns();
        let mut subjects = store::subjects_of(
            client,
            &self.source,
            &declaration.connector,
            &declaration.instance,
            holder_tenant,
            holder,
        )
        .await
        .map_err(|_| oauth::DATABASE_UNAVAILABLE)?;
        match subjects.len() {
            0 => Err(oauth::NO_CREDENTIAL),
            1 => Ok(subjects.remove(0)),
            _ => Err(oauth::AMBIGUOUS_CREDENTIAL),
        }
    }
}

/// The pool-backed half of one attempt's credential.
///
/// It exists so a connection's life is one token acquisition rather than one
/// whole provider attempt: each `acquire` checks a connection out, resolves the
/// account, runs the fast path or the locked exchange, and gives the connection
/// back before the caller touches the provider.
struct PooledTokens<'a> {
    runtime: &'a CredentialRuntime,
    declaration: &'a OauthDeclaration,
    holder: &'a Holder,
    budget: Duration,
}

impl refresh::AccessTokenSource for PooledTokens<'_> {
    fn acquire(&self, force: bool) -> BoxFuture<'_, Result<AccessToken, CredentialFailure>> {
        self.acquire_with(force, None)
    }

    fn acquire_after_refusal(
        &self,
        refused_rotation: i64,
    ) -> BoxFuture<'_, Result<AccessToken, CredentialFailure>> {
        self.acquire_with(true, Some(refused_rotation))
    }
}

impl PooledTokens<'_> {
    fn acquire_with(
        &self,
        force: bool,
        refused_rotation: Option<i64>,
    ) -> BoxFuture<'_, Result<AccessToken, CredentialFailure>> {
        Box::pin(async move {
            let mut client = self.runtime.checkout(self.budget).await?;
            let subject = self
                .runtime
                .subject(&client, self.declaration, self.holder)
                .await?;
            refresh::access_token_for(
                &mut client,
                &self.runtime.key,
                self.declaration,
                &self.declaration.identity_for(&subject, self.holder),
                self.runtime.exchange.as_ref(),
                RefreshOptions {
                    budget: self.budget,
                    force,
                    refused_rotation,
                    ..RefreshOptions::default()
                },
            )
            .await
            // `client` is dropped here, which is what returns it to the pool:
            // the provider request the caller is about to make runs with no
            // connection checked out at all.
        })
    }
}
