//! The three deploy-time commands.
//!
//! This is the whole authorization surface of the product. There is no HTTP
//! route that starts, completes, or displays an authorization, and there is no
//! runtime API that lists or mutates a credential — which is the same rule the
//! rest of the engine follows: configuration happens at deploy time, by an
//! operator with database access, not over the wire.
//!
//! `authorize` writes. `list` and `revoke` are the read-only companions, and
//! `revoke` only ever deletes.
//!
//! The instance a command names is a connector instance, or an `mcp.yaml`
//! upstream that declares `credential.oauth2` (spec 021 §3) — the two never
//! share a name. One held per person — an upstream, or a connector instance
//! (ADR declarative-saas/102) — is authorized, listed and revoked per person:
//! `--holder <person>`, and `--tenant <tenant>` where `tenancy.yaml` exists.

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use donat_metadata::Metadata;

use super::authorize;
use super::declaration::{Holder, OauthDeclaration};
use super::keys::SealingKey;
use super::oauth::HttpTokenExchange;
use super::store;

/// How long a token exchange run from a terminal gets.
const CLI_EXCHANGE_BUDGET: Duration = Duration::from_secs(30);

/// How long `--listen` waits for the provider to redirect the operator back.
const CLI_LISTEN_TIMEOUT: Duration = Duration::from_secs(300);

/// Which connector instance a command is about.
#[derive(Debug, Clone)]
pub struct ConnectorTarget {
    pub source: String,
    pub instance: String,
    /// The module name, when the operator spelled it. Checked against the
    /// instance's declared module rather than trusted: two names that disagree
    /// mean the operator is thinking of a different instance.
    pub connector: Option<String>,
}

/// Whose account a command is about, as the operator spelled it: nothing for
/// the deployment's, `--holder` (and `--tenant`) for one person's.
#[derive(Debug, Clone, Default)]
pub struct HolderArgs {
    pub holder: Option<String>,
    pub tenant: Option<String>,
}

async fn connect(database_url: &str) -> Result<tokio_postgres::Client> {
    let (client, connection) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to the source database")?;
    // The connection task ends when the client is dropped at the end of the
    // command; a CLI process exits immediately afterwards.
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

fn load_metadata(metadata_dir: &Path) -> Result<Metadata> {
    donat_metadata::load_metadata_dir(metadata_dir)
        .with_context(|| format!("failed to load metadata from {}", metadata_dir.display()))
}

fn resolve(metadata: &Metadata, target: &ConnectorTarget) -> Result<OauthDeclaration> {
    let read_env = |name: &str| std::env::var(name).ok();
    if let Some(upstream) = metadata
        .mcp
        .upstreams
        .iter()
        .find(|upstream| upstream.name == target.instance)
    {
        let oauth2 = upstream.credential.oauth2().ok_or_else(|| {
            anyhow!(
                "upstream `{}` declares no `credential.oauth2` block; only an OAuth2 credential \
                 is authorized here",
                upstream.name
            )
        })?;
        let source = donat_metadata::upstreams::credential_source(metadata, oauth2);
        if source != target.source {
            bail!(
                "upstream `{}` keeps its credentials in source `{source}`, not `{}`; pass \
                 `--source {source}`",
                upstream.name,
                target.source
            );
        }
        if let Some(connector) = &target.connector
            && connector != donat_metadata::upstreams::CREDENTIAL_CONNECTOR
        {
            bail!(
                "`{}` is an upstream of mcp.yaml, kept under connector `mcp`, not `{connector}`",
                upstream.name
            );
        }
        return Ok(OauthDeclaration::resolve_upstream(
            metadata,
            source,
            &upstream.name,
            &read_env,
        )?);
    }
    let declaration =
        OauthDeclaration::resolve(metadata, &target.source, &target.instance, &read_env)?;
    if let Some(connector) = &target.connector
        && connector != &declaration.connector
    {
        bail!(
            "connector instance `{}` uses module `{}`, not `{connector}`",
            declaration.instance,
            declaration.connector
        );
    }
    Ok(declaration)
}

/// The holder a command acts for, checked against the declaration: a
/// per-person upstream needs `--holder` (and `--tenant` with tenancy), and
/// nothing else takes either.
///
/// The tenant is kept as the tenant registry spells the key, so one tenant has
/// one spelling in the table whatever the operator typed — which is also how a
/// call finds it, and how `donat tenancy erase` removes it.
async fn holder(
    client: &tokio_postgres::Client,
    tenancy: Option<&donat_metadata::TenancyMetadata>,
    declaration: &OauthDeclaration,
    args: &HolderArgs,
) -> Result<Holder> {
    if !declaration.per_person() {
        if args.holder.is_some() || args.tenant.is_some() {
            bail!(
                "`{}` uses one account for the whole deployment; `--holder` and `--tenant` are \
                 for an upstream or a connector instance declared with `holder: person`",
                declaration.instance
            );
        }
        return Ok(Holder::Deployment);
    }
    let Some(person) = args
        .holder
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    else {
        bail!(
            "`{}` is used with each person's own account: pass `--holder <person>`, the value of \
             `{}` in that person's session",
            declaration.instance,
            declaration.person.as_deref().unwrap_or_default()
        );
    };
    let tenant = match (tenancy, args.tenant.as_deref().map(str::trim)) {
        (_, Some("")) => bail!(
            "`--tenant` is empty; name the person's tenant, or leave it out where the deployment \
             declares no tenancy"
        ),
        (None, None) => String::new(),
        (None, Some(_)) => {
            bail!("this deployment declares no tenancy, so `--tenant` names nothing")
        }
        (Some(tenancy), None) => bail!(
            "this deployment is tenanted: pass `--tenant <tenant>`, the value of `{}` in that \
             person's session",
            tenancy.variable
        ),
        (Some(tenancy), Some(tenant)) => {
            let catalog = donat_catalog::introspect(client)
                .await
                .context("reading the tenant registry's catalog")?;
            let gate = crate::mcp::tenant_gate::ServingGate::resolve(tenancy, &catalog)
                .map_err(anyhow::Error::msg)?;
            client
                .query_one(
                    &format!("SELECT {}", gate.registry_spelling("$1::text")),
                    &[&tenant],
                )
                .await
                .context("reading the tenant registry")?
                .get(0)
        }
    };
    Ok(Holder::Person {
        tenant,
        person: person.to_owned(),
    })
}

/// `donat connector authorize`.
///
/// It prints a URL, waits, and writes one sealed row. It prints the subject,
/// the granted scopes, and the expiry; it prints no token, and neither does
/// any error it can produce.
pub async fn authorize(
    database_url: &str,
    metadata_dir: &Path,
    target: &ConnectorTarget,
    subject: Option<&str>,
    holder_args: &HolderArgs,
    listen: Option<u16>,
) -> Result<()> {
    let key = SealingKey::from_env()?;
    let metadata = load_metadata(metadata_dir)?;
    let declaration = resolve(&metadata, target)?;
    // The holder is resolved on a connection of its own, closed before the
    // person signs in: nothing holds the database open while a browser waits.
    let holder = {
        let client = connect(database_url).await?;
        holder(
            &client,
            metadata.tenancy.as_ref(),
            &declaration,
            holder_args,
        )
        .await?
    };

    let request = authorize::begin(&declaration);
    if let Holder::Person { person, .. } = &holder {
        println!(
            "This authorizes `{}` for `{person}` only: the person signs in with their own \
             account at the URL below.\n",
            declaration.instance
        );
    }
    println!("Open this URL, approve the access, and come back:\n");
    println!("  {}\n", request.url);

    let redirected_url = match listen {
        Some(port) => {
            println!(
                "Waiting on http://127.0.0.1:{port} for the provider to redirect you back \
                 (loopback only, one request)…"
            );
            authorize::capture_redirect(&declaration, port, CLI_LISTEN_TIMEOUT).await?
        }
        None => {
            print!("Paste the full address you were redirected to: ");
            std::io::stdout().flush().ok();
            let mut line = String::new();
            std::io::stdin()
                .lock()
                .read_line(&mut line)
                .context("reading the pasted redirect")?;
            line
        }
    };

    let redirected = authorize::parse_redirect(&declaration, &request, &redirected_url)?;
    let exchange = HttpTokenExchange::new();
    let mut client = connect(database_url).await?;
    let written = authorize::complete_for(
        &mut client,
        &key,
        &declaration,
        &exchange,
        &redirected,
        subject,
        &holder,
        CLI_EXCHANGE_BUDGET,
    )
    .await?;

    println!("\nauthorized");
    println!("  connector      {}", declaration.connector);
    println!("  instance       {}", declaration.instance);
    if let Holder::Person { tenant, person } = &holder {
        println!("  holder         {person}");
        if !tenant.is_empty() {
            println!("  tenant         {tenant}");
        }
    }
    println!("  subject        {}", written.subject);
    println!("  scopes         {}", written.scopes.join(" "));
    println!("  access expires {}", written.access_expires_at);
    println!(
        "  refresh token  {}",
        if written.has_refresh_token {
            "stored"
        } else {
            "not issued by the provider; re-authorize before the access token expires"
        }
    );
    Ok(())
}

/// The `Authorization` value `donat mcp pin` lists an OAuth2 upstream with:
/// the deployment's stored token, or — for an upstream held per person — the
/// token of the person `--holder` names (and `--tenant`, spelled as the tenant
/// registry spells the key). Refreshed when it has expired, through the same
/// path a call takes. Nothing of it is printed.
pub async fn pin_authorization(
    database_url: &str,
    metadata_dir: &Path,
    upstream: &donat_metadata::upstreams::McpUpstream,
    source: Option<&str>,
    holder_args: &HolderArgs,
) -> Result<String> {
    let key = SealingKey::from_env()?;
    // The pinned catalogs this command writes are what the whole deployment
    // needs to load, so `tenancy.yaml` is read beside `mcp.yaml` on its own.
    let tenancy = donat_metadata::load_tenancy(metadata_dir)?;
    let oauth2 = upstream.credential.oauth2().ok_or_else(|| {
        anyhow!(
            "upstream `{}` declares no `credential.oauth2`",
            upstream.name
        )
    })?;
    let derived = donat_metadata::upstreams::credential_source_with(tenancy.as_ref(), oauth2);
    if let Some(source) = source
        && source != derived
    {
        bail!(
            "upstream `{}` keeps its credentials in source `{derived}`, not `{source}`; pass \
             `--source {derived}` or leave it out",
            upstream.name
        );
    }
    let source = derived;
    let declaration =
        OauthDeclaration::for_upstream(source, upstream, &|name| std::env::var(name).ok())?;
    let mut client = connect(database_url).await?;
    let holder = holder(&client, tenancy.as_ref(), &declaration, holder_args).await?;
    let (holder_tenant, holder_name) = holder.columns();
    let mut subjects = store::subjects_of(
        &client,
        source,
        &declaration.connector,
        &declaration.instance,
        holder_tenant,
        holder_name,
    )
    .await
    .context("reading the credential store")?;
    if subjects.len() != 1 {
        bail!(
            "`{}` holds {} stored credential(s) for that holder in source `{source}`; run \
             `donat connector authorize` first",
            upstream.name,
            subjects.len()
        );
    }
    let subject = subjects.remove(0);
    let token = super::refresh::access_token_for(
        &mut client,
        &key,
        &declaration,
        &declaration.identity_for(&subject, &holder),
        &HttpTokenExchange::new(),
        super::refresh::RefreshOptions::default(),
    )
    .await
    .map_err(|failure| anyhow!("{failure}"))?;
    let header = token
        .authorization_header("Bearer")
        .map_err(|failure| anyhow!("{failure}"))?;
    Ok(header.expose().to_owned())
}

/// `donat connector credentials list`.
///
/// Read-only, and there is no column here a secret could hide in. It exits
/// non-zero when an instance that declares OAuth2 has no credential, because
/// that deployment cannot run the activities that need it and should not be
/// discovered at the first attempt. An upstream held per person is listed per
/// person and never missing: nobody has to have connected.
pub async fn list(database_url: &str, metadata_dir: Option<&Path>, source: &str) -> Result<()> {
    let client = connect(database_url).await?;
    let stored = store::list(&client, source)
        .await
        .context("reading the credential store")?;

    if stored.is_empty() {
        println!("no stored credentials for source `{source}`");
    }
    for credential in &stored {
        println!("{} / {}", credential.connector, credential.instance);
        if credential.holder.is_empty() {
            println!("  holder         the deployment");
        } else {
            println!("  holder         {}", credential.holder);
            if !credential.holder_tenant.is_empty() {
                println!("  tenant         {}", credential.holder_tenant);
            }
        }
        println!("  subject        {}", credential.subject);
        println!("  scopes         {}", credential.scopes.join(" "));
        println!("  token origin   {}", credential.token_origin);
        println!("  access expires {}", credential.access_expires_at);
        println!(
            "  rotated        {} ({}x)",
            credential.rotated_at, credential.rotation_count
        );
        if let Some(reason) = &credential.unusable_reason {
            println!("  UNUSABLE       {reason} — re-authorize this instance");
        }
    }

    // Metadata is optional for a listing, and required to answer "is anything
    // missing". Without it the command reports what is stored and says nothing
    // about what should be.
    let Some(metadata_dir) = metadata_dir else {
        return Ok(());
    };
    let metadata = load_metadata(metadata_dir)?;
    let held = |connector: &str, instance: &str| {
        stored.iter().any(|credential| {
            credential.connector == connector
                && credential.instance == instance
                && credential.holder.is_empty()
                && credential.holder_tenant.is_empty()
        })
    };
    let mut missing: Vec<&str> = metadata
        .connectors
        .iter()
        // One held per person is never missing: nobody has to have connected.
        .filter(|instance| {
            instance
                .config
                .oauth2
                .as_ref()
                .is_some_and(|oauth2| !oauth2.per_person())
        })
        .filter(|instance| !held(&instance.module, &instance.name))
        .map(|instance| instance.name.as_str())
        .collect();
    missing.extend(
        metadata
            .mcp
            .upstreams
            .iter()
            .filter(|upstream| {
                upstream.credential.oauth2().is_some_and(|oauth2| {
                    !oauth2.per_person()
                        && donat_metadata::upstreams::credential_source(&metadata, oauth2) == source
                })
            })
            .filter(|upstream| {
                !held(
                    donat_metadata::upstreams::CREDENTIAL_CONNECTOR,
                    &upstream.name,
                )
            })
            .map(|upstream| upstream.name.as_str()),
    );
    if missing.is_empty() {
        return Ok(());
    }
    for instance in &missing {
        eprintln!(
            "connector instance `{instance}` declares OAuth2 but has no credential in source \
             `{source}`; run `donat connector authorize`"
        );
    }
    bail!(
        "{} configured connector instance(s) have no credential",
        missing.len()
    );
}

/// `donat connector credentials revoke`.
///
/// Tells the provider first, when it publishes a revocation endpoint, then
/// deletes the row. A provider that refuses is reported and the row still
/// goes: an operator revoking a credential wants it out of the deployment
/// whatever the provider does with its own copy.
///
/// For an upstream held per person, `--holder` (and `--tenant`) names whose
/// row; `--subject` may then be left out, since one person holds one account.
pub async fn revoke(
    database_url: &str,
    metadata_dir: &Path,
    target: &ConnectorTarget,
    subject: Option<&str>,
    holder_args: &HolderArgs,
) -> Result<()> {
    let key = SealingKey::from_env()?;
    let metadata = load_metadata(metadata_dir)?;
    let declaration = resolve(&metadata, target)?;
    let client = connect(database_url).await?;
    let holder = holder(
        &client,
        metadata.tenancy.as_ref(),
        &declaration,
        holder_args,
    )
    .await?;

    let subject = match subject {
        Some(subject) => subject.to_owned(),
        None => {
            let (holder_tenant, holder_name) = holder.columns();
            let mut held = store::subjects_of(
                &client,
                &declaration.source,
                &declaration.connector,
                &declaration.instance,
                holder_tenant,
                holder_name,
            )
            .await
            .context("reading the credential store")?;
            match (held.len(), &holder) {
                (1, _) => held.remove(0),
                (0, Holder::Person { person, .. }) => bail!(
                    "`{}` holds no credential for `{person}` in source `{}`",
                    declaration.instance,
                    declaration.source
                ),
                _ => bail!("pass `--subject <account>`: which provider account to revoke"),
            }
        }
    };
    let identity = declaration.identity_for(&subject, &holder);

    let row = store::read(&client, &identity)
        .await
        .context("reading the credential store")?
        .ok_or_else(|| {
            anyhow!(
                "connector instance `{}` has no credential for subject `{subject}` in source `{}`",
                declaration.instance,
                declaration.source
            )
        })?;

    if declaration.revocation_endpoint.is_some()
        && let Some(sealed) = &row.refresh_token_sealed
    {
        let refresh = key.open(&identity, sealed)?;
        let token = refresh.expose_str()?;
        match authorize::revoke_at_provider(&declaration, token, CLI_EXCHANGE_BUDGET).await {
            Ok(()) => println!("provider revocation accepted"),
            Err(failure) => eprintln!("provider revocation failed ({failure}); deleting anyway"),
        }
    }

    let deleted = store::delete(&client, &identity)
        .await
        .context("deleting the credential")?;
    if deleted {
        match &holder {
            Holder::Deployment => println!(
                "revoked {} / {} for subject {subject}",
                declaration.connector, declaration.instance
            ),
            Holder::Person { person, .. } => println!(
                "revoked {} / {} for {person} (subject {subject})",
                declaration.connector, declaration.instance
            ),
        }
    }
    Ok(())
}
