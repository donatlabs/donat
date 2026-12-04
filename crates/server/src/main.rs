//! HTTP entry point. The serving surface is data-plane only:
//! `/v1/graphql` (+ws), `/v1alpha1/graphql`, `/v1/relay`, `/v1beta1/relay`,
//! `/v1/connectors/{instance}/webhooks`, `/healthz`, `/readyz`, `/v1/version`.
//! There is NO runtime admin/management API
//! (no `/v1/query` run_sql, no metadata mutation): schema is applied with
//! the `migrate` subcommand, metadata is loaded from YAML at boot.
//!
//! Launch forms:
//! - serve: `donat --database-url <url> [--metadata-dir <dir>] [--port N]`
//! - migrate (DDL): `donat migrate --migrations-dir <dir>`
//! - validate (metadata vs DB): `donat validate --metadata-dir <dir>`
//! - inspect (read-only): `donat process inspect --source <s> --instance <id>`
//! - authorize (deploy-time OAuth2): `donat connector authorize --source <s>
//!   --instance <i>`, with `donat connector credentials list|revoke` beside it.
//!   Obtaining a provider token is a command an operator runs, never a route
//!   the engine serves — see
//!   `knowledgebase/declarative-saas/decisions/041-*`.

// The binary builds its router from the library's module tree rather than
// declaring a second copy of it. A second copy compiled the same files again
// with only the binary's reachability, so everything the integration tests
// reach through the library facade was reported dead here.
use donat_server::{
    codegen, connector_webhook, connectors, cron, events, gql, mcp, migrate, processes, rest, scim,
    state, validate, ws,
};

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{any, get, post},
};
use clap::Parser;
use serde_json::{Value, json};

use state::{AppState, Engine, SharedState, ensure_default_source};

/// Which API surfaces are mounted in the router. Selected at deploy time by
/// `DONAT_GRAPHQL_ENABLED_APIS` / `--enabled-apis` (see ADR
/// `api-surfaces/decisions/003-enabled-apis-flag.md`). A disabled surface's
/// routes are simply not registered (so requests get a plain 404); there is
/// no per-request gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EnabledApis {
    graphql: bool,
    rest: bool,
    mcp: bool,
}

/// Parse the enabled-apis list flag.
///
/// - `None` (flag absent: neither CLI nor env set) => default = all three on.
/// - `Some(s)` => exactly the recognized, comma-separated tokens listed
///   (case-insensitive, trimmed): `graphql`, `rest`, `mcp`. Unknown tokens are
///   warned about and ignored (not fatal). An explicitly empty value enables no
///   data API (warned about).
fn parse_enabled_apis(raw: Option<&str>) -> EnabledApis {
    let raw = match raw {
        None => {
            return EnabledApis {
                graphql: true,
                rest: true,
                mcp: true,
            };
        }
        Some(s) => s,
    };

    let mut apis = EnabledApis {
        graphql: false,
        rest: false,
        mcp: false,
    };
    for token in raw.split(',') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        match token.to_ascii_lowercase().as_str() {
            "graphql" => apis.graphql = true,
            "rest" => apis.rest = true,
            "mcp" => apis.mcp = true,
            other => {
                tracing::warn!(token = %other, "ignoring unknown enabled-apis token");
            }
        }
    }
    if !apis.graphql && !apis.rest && !apis.mcp {
        tracing::warn!(
            "DONAT_GRAPHQL_ENABLED_APIS selects no data API; all data surfaces (graphql/rest/mcp) are disabled"
        );
    }
    apis
}

#[derive(Parser, Debug)]
#[command(
    name = "donat",
    version = donat_server::version(),
    about = "GraphQL engine over Postgres (Donat v2-compatible)",
    // `help` is ours: it describes the integration surface, not the flags.
    // clap would otherwise claim the name for a second usage printer, which is
    // what `--help` already is — and `donat <subcommand> --help` still reaches
    // the per-subcommand usage that the generated subcommand would have given.
    disable_help_subcommand = true
)]
struct Args {
    /// Donat v2 metadata directory (version: 3 format). Optional.
    #[arg(long, env = "DONAT_METADATA_DIR")]
    metadata_dir: Option<PathBuf>,

    /// Where the metadata comes from: `dir` (the metadata directory) or
    /// `database` (the deployment's current release in `donat_config`,
    /// knowledgebase/platform/decisions/010). `database` takes the place of
    /// every metadata directory flag; giving both is refused.
    #[arg(long, env = "DONAT_CONFIG_SOURCE", default_value = "dir")]
    config_source: ConfigSource,

    /// Set when the metadata came from the current release: who that release
    /// lets edit the draft, and in which database (spec 022 phase 2).
    #[arg(skip)]
    editing: Option<donat_server::config_store::Editing>,

    /// Postgres connection string.
    #[arg(long, env = "DONAT_DATABASE_URL")]
    database_url: Option<String>,

    /// Donat-compatible alias; also the default source's database.
    #[arg(long)]
    metadata_database_url: Option<String>,

    #[arg(long, env = "DONAT_PORT", default_value_t = 8080)]
    port: u16,

    /// Comma-separated list of API surfaces to expose: `graphql`, `rest`,
    /// `mcp` (case-insensitive). Absent => all three. Unknown tokens are
    /// ignored with a warning.
    #[arg(long, env = "DONAT_GRAPHQL_ENABLED_APIS")]
    enabled_apis: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Donat-compatible serve subcommand.
    Serve(ServeArgs),
    /// Apply versioned SQL schema migrations (DDL), then exit.
    Migrate(MigrateArgs),
    /// Validate YAML metadata against the database, then exit.
    Validate(ValidateArgs),
    /// Describe this binary's integration surface: connectors, their
    /// operations, and the local capabilities. Reads no database.
    Help(HelpArgs),
    /// Generate Go row structs from the catalog for the embedded SDK.
    Codegen(CodegenArgs),
    /// Dump `{metadata, catalog}` JSON for the embedded wasm-core host (core_init).
    DumpCoreConfig(DumpCoreConfigArgs),
    /// Read-only diagnostics for one durable Process instance.
    #[command(subcommand)]
    Process(ProcessCommand),
    /// Deploy-time connector credential lifecycle (OAuth2).
    #[command(subcommand)]
    Connector(ConnectorCommand),
    /// Derive the schema `tenancy.yaml` implies, instead of writing it.
    #[command(subcommand)]
    Tenancy(TenancyCommand),
    /// What agents stored through `store_query`: list, forget, dump.
    #[command(subcommand)]
    Memory(MemoryCommand),
    /// Calls that waited for a person's approval: list, forget.
    #[command(subcommand)]
    Approvals(ApprovalsCommand),
    /// The chats people bound to be told what waits for them: forget.
    #[command(subcommand)]
    Notifications(NotificationsCommand),
    /// A company's existing MCP servers: pin what a published tool says.
    #[command(subcommand)]
    Mcp(McpCommand),
    /// Read a declared Postgres source's catalog and write a tracking file
    /// for every table it does not yet track, with relationships from the
    /// foreign keys and no permissions. Reads the shape, never a row.
    Introspect(IntrospectArgs),
    /// Run an application's `*_test.yaml` files against a fresh stand each.
    Test(TestArgs),
    /// Deploy-time side of the engine's own login: the first users.
    #[command(subcommand)]
    Auth(AuthCommand),
    /// A deployment's configuration kept in its own database
    /// (knowledgebase/platform/decisions/010): the first release and its
    /// editor, and what is current.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// The applier: decide the releases editors publish — check each one as
    /// `validate` and `migrate --metadata-dir` would, then make it current or
    /// refuse it with the reason. Runs beside `serve`, outside the request
    /// path, with the database role that may deploy (ADR platform/010).
    Apply(ApplyArgs),
}

#[derive(clap::Args, Debug)]
struct ApplyArgs {
    /// Decide the release waiting now, if any, and exit.
    #[arg(long)]
    once: bool,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum ConfigSource {
    Dir,
    Database,
}

/// With `--config-source database`, write the current release into a private
/// directory and make it the metadata directory of whichever command runs, so
/// every reader the loader has works unchanged. The directory lives as long
/// as the returned guard.
async fn materialize_config_source(
    args: &mut Args,
) -> anyhow::Result<Option<donat_server::config_store::PrivateDir>> {
    use donat_server::config_store;
    if args.config_source == ConfigSource::Dir {
        return Ok(None);
    }
    // The commands that read their metadata from the current release. Every
    // other one is refused rather than quietly reading a directory instead.
    let command = match &args.command {
        None | Some(Command::Serve(_)) => "serve",
        Some(Command::Validate(_)) => "validate",
        Some(Command::Migrate(_)) => "migrate",
        Some(Command::DumpCoreConfig(_)) => "dump-core-config",
        // These read no metadata at all — the first person, this binary's
        // surface, the store itself, an application's own stand — so the
        // source is nothing to them, wherever the environment sets it.
        Some(
            Command::Auth(_)
            | Command::Help(_)
            | Command::Config(_)
            | Command::Test(_)
            | Command::Apply(_),
        ) => {
            return Ok(None);
        }
        Some(_) => anyhow::bail!(
            "--config-source database is read by serve, validate, migrate and \
             dump-core-config; this command reads a metadata directory (unset \
             DONAT_CONFIG_SOURCE for it)"
        ),
    };
    let named_elsewhere = args.metadata_dir.is_some()
        || match &args.command {
            Some(Command::Migrate(m)) => m.metadata_dir.is_some(),
            Some(Command::Validate(v)) => v.metadata_dir.is_some(),
            Some(Command::DumpCoreConfig(d)) => d.metadata_dir.is_some(),
            _ => false,
        };
    if named_elsewhere {
        anyhow::bail!(
            "--config-source database reads the metadata from the database; \
             do not also give a metadata directory (--metadata-dir or DONAT_METADATA_DIR)"
        );
    }
    let database_url =
        resolve_global_database_url(args, &|name| std::env::var(name))?.ok_or_else(|| {
            anyhow::anyhow!(
                "--config-source database needs the database: --database-url, \
                 --metadata-database-url or DONAT_DATABASE_URL"
            )
        })?;
    // `migrate` creates the store, and `config init` its first release, after
    // it: until both exist it applies the SQL migrations alone, as it would
    // with no metadata directory.
    let current = match config_store::current_release(&database_url).await {
        Ok(Some(current)) => current,
        Ok(None) if command == "migrate" => {
            tracing::warn!(
                "no current release yet: migrating the schema only; run `donat config init` next"
            );
            return Ok(None);
        }
        Err(error) if command == "migrate" => {
            tracing::warn!(%error, "no configuration store yet: migrating the schema only");
            return Ok(None);
        }
        Ok(None) => anyhow::bail!(config_store::NO_CURRENT_RELEASE),
        Err(error) => return Err(error),
    };
    // A release in the database is the whole configuration: it composes
    // nothing from a directory outside itself.
    if current
        .documents
        .iter()
        .any(|document| document.path == "extends.yaml")
    {
        anyhow::bail!(
            "release {} has extends.yaml: a release kept in the database composes nothing \
             outside itself",
            current.number
        );
    }
    tracing::debug!(command, "metadata from the current release");
    let dir = config_store::PrivateDir::new("donat-release")?;
    config_store::write_dir(dir.path(), &current.documents)?;
    if let Some(stored) = &current.stored_digest {
        tracing::warn!(
            release = current.number,
            stored = %stored,
            computed = %current.digest,
            "release {} does not match the digest stored with it: its documents were changed after it was made",
            current.number
        );
    }
    tracing::info!(release = current.number, digest = %current.digest, "serving release {}", current.number);
    let editors = config_store::editors(&current.documents)
        .with_context(|| format!("release {}", current.number))?;
    if let Some(problem) = editors_problem(current.number, &editors) {
        anyhow::bail!(problem);
    }
    args.editing = Some(config_store::Editing {
        database_url: database_url.clone(),
        release: current.number,
        editors,
    });
    let path = dir.path().to_path_buf();
    args.metadata_dir = Some(path.clone());
    match &mut args.command {
        Some(Command::Migrate(m)) => m.metadata_dir = Some(path),
        Some(Command::Validate(v)) => v.metadata_dir = Some(path),
        _ => {}
    }
    Ok(Some(dir))
}

/// Why a release's editors cannot edit it, if they cannot: an editor is a
/// role a verified session grants, and the role a request nobody
/// authenticated runs as would hand the configuration to anyone.
fn editors_problem(release: i64, editors: &[String]) -> Option<String> {
    let anonymous = std::env::var("DONAT_GRAPHQL_UNAUTHORIZED_ROLE").ok();
    donat_server::config_store::anonymous_editor(release, editors, anonymous.as_deref())
}

/// What the applier makes of a queued release.
enum Verdict {
    /// Checked and deployed: make it current.
    Apply(Vec<String>),
    /// What stops it being served, said on the release.
    Refuse(String),
    /// Nothing about the release: a database that could not be reached, say.
    /// Nothing is decided, and it is looked at again.
    Retry(String),
}

/// The applier's loop: decide every queued release, then wait for the next
/// one to be published (or, with `--once`, stop). One applier at a time: the
/// lock is held for as long as this process runs.
async fn run_apply_command(args: &Args, apply: &ApplyArgs) -> anyhow::Result<()> {
    use donat_server::config_store::{self, apply as applier, draft};
    let database_url =
        resolve_global_database_url(args, &|name| std::env::var(name))?.ok_or_else(|| {
            anyhow::anyhow!("donat apply needs the database: --database-url or DONAT_DATABASE_URL")
        })?;
    let _lock = applier::hold_applier_lock(&database_url).await?;
    let stopping = stop_signal();
    tokio::pin!(stopping);
    let mut listener = None;
    let mut dropped_said = std::collections::HashSet::new();
    loop {
        if !apply.once && listener.is_none() {
            listener = Some(config_store::listen(&database_url, draft::QUEUED_CHANNEL).await?);
        }
        // The secrets the editors keep, as the serving processes hold them:
        // a release may read one (a connected database's address).
        if let Ok(key) = donat_server::credentials::SealingKey::from_env() {
            match config_store::secret::open_all(&database_url, &key).await {
                Ok((opened, _)) => {
                    config_store::secret::hold(opened);
                }
                Err(error) => {
                    tracing::warn!(error = %format!("{error:#}"), "could not read the kept secrets")
                }
            }
        }
        // Columns the current release drops that were kept while the release
        // before it was served: dropped now that it is not.
        finish_drops(args, &database_url, &mut dropped_said).await;
        let mut retry = None;
        while let Some((number, documents)) = applier::queued(&database_url).await? {
            match check_and_deploy(args, &database_url, number, &documents).await {
                Verdict::Apply(notes) => {
                    applier::decide(&database_url, number, None).await?;
                    if !notes.is_empty() {
                        applier::note(&database_url, number, &notes.join("\n")).await?;
                    }
                    tracing::info!(release = number, "release {number} applied");
                }
                Verdict::Refuse(reason) => {
                    tracing::warn!(release = number, %reason, "release {number} refused");
                    applier::decide(&database_url, number, Some(&reason)).await?;
                }
                Verdict::Retry(reason) => {
                    tracing::warn!(release = number, %reason, "release {number} not decided; looking again");
                    retry = Some(reason);
                    break;
                }
            }
        }
        if apply.once {
            return match retry {
                Some(reason) => Err(anyhow::anyhow!(
                    "the queued release was not decided: {reason}"
                )),
                None => Ok(()),
            };
        }
        let notifications = &mut listener.as_mut().expect("listening").notifications;
        tokio::select! {
            heard = notifications.recv() => {
                if heard.is_none() {
                    tracing::warn!("the database stopped telling the applier about releases; listening again");
                    listener = None;
                }
            }
            // A notification missed while reconnecting, or a release left to
            // look at again, is found on the next look.
            _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
            _ = &mut stopping => return Ok(()),
        }
    }
}

/// SIGTERM or Ctrl-C: the applier stops between releases, never inside one.
async fn stop_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async { match terminate.as_mut() { Some(t) => { t.recv().await; } None => std::future::pending().await } } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Check a queued release for every Postgres source, and — only when nothing
/// stops it — deploy its processes and event triggers. A deployment that fails
/// part-way puts back what the current release deployed, so what is served
/// keeps matching the database, and the release is refused.
async fn check_and_deploy(
    args: &Args,
    database_url: &str,
    number: i64,
    documents: &[donat_server::config_store::Document],
) -> Verdict {
    let checked = match check_release(args, database_url, number, documents).await {
        Ok(checked) => checked,
        Err(verdict) => return verdict,
    };
    let Err(problem) = deploy_release(&checked).await else {
        return Verdict::Apply(checked.notes);
    };
    // Put back the current release's deployment.
    let restored = async {
        let current = donat_server::config_store::current_release(database_url)
            .await?
            .ok_or_else(|| anyhow::anyhow!("no current release"))?;
        let current =
            match check_release(args, database_url, current.number, &current.documents).await {
                Ok(checked) => checked,
                Err(_) => anyhow::bail!("the current release no longer checks"),
            };
        deploy_release(&current).await.map_err(anyhow::Error::msg)
    }
    .await;
    if let Err(error) = restored {
        tracing::error!(error = %format!("{error:#}"), "could not put back the current release's processes and event triggers after release {number} failed to deploy");
    }
    Verdict::Refuse(problem)
}

/// Drop what the current release drops and could not drop while the release
/// before it was served. Its count is checked again; a column whose values
/// changed since is kept, and said once.
async fn finish_drops(
    args: &Args,
    database_url: &str,
    said: &mut std::collections::HashSet<String>,
) {
    use donat_server::config_store::{self, schema};
    let finished = async {
        let Some(current) = config_store::current_release(database_url).await? else {
            return anyhow::Ok(());
        };
        if !current.documents.iter().any(|d| {
            d.content.contains("drop_columns")
                || d.content.contains("drop_tables")
                || d.content.contains("required")
        }) {
            return Ok(());
        }
        let dir = config_store::PrivateDir::new("donat-finish")?;
        config_store::write_dir(dir.path(), &current.documents)?;
        let metadata = donat_metadata::load_metadata_dir(dir.path())?;
        let names = schema::names_used(&metadata);
        for source in metadata
            .sources
            .iter()
            .filter(|source| source.kind == donat_metadata::SourceKind::Postgres)
        {
            let selection = resolve_metadata_source(args, dir.path().to_path_buf(), Some(&source.name), &|name| {
                donat_server::secrets::current(name).ok_or(std::env::VarError::NotPresent)
            })?;
            // Columns and tables apart: a table kept for a reason does not
            // keep the columns the release drops, nor the other way round.
            let mut columns_only = source.clone();
            columns_only.drop_tables.clear();
            let mut tables_only = source.clone();
            tables_only.tables.clear();
            for part in [columns_only, tables_only] {
                let drops = match schema::plan_for(&selection.database_url, &part, None, &names).await? {
                    schema::Applied::Done { steps, .. } => steps
                        .into_iter()
                        .filter(|step| schema::destroys(step) || schema::makes_required(step))
                        .collect(),
                    schema::Applied::Refused(found) => {
                        for problem in found {
                            if said.insert(problem.clone()) {
                                tracing::warn!(release = current.number, %problem, "what the release drops is kept");
                            }
                        }
                        Vec::new()
                    }
                    schema::Applied::Retry(_) => Vec::new(),
                };
                // One at a time: a drop the database refuses (a foreign key
                // from another table) keeps that one only, said once.
                for step in drops {
                    match schema::execute(&selection.database_url, std::slice::from_ref(&step)).await? {
                        schema::Applied::Done { .. } => {
                            tracing::info!(release = current.number, "{}", schema::shown(&step));
                        }
                        schema::Applied::Refused(found) => {
                            for problem in found {
                                if said.insert(problem.clone()) {
                                    tracing::warn!(release = current.number, %problem, "what the release drops is kept");
                                }
                            }
                        }
                        schema::Applied::Retry(_) => {}
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    if let Err(error) = finished {
        tracing::warn!(error = %format!("{error:#}"), "could not finish the current release's drops; looking again later");
    }
}

/// The metadata of the release being served, if there is one.
async fn serving_metadata(args: &Args) -> anyhow::Result<Option<donat_metadata::Metadata>> {
    use donat_server::config_store;
    let Some(database_url) = resolve_global_database_url(args, &|name| std::env::var(name))? else {
        return Ok(None);
    };
    let Some(current) = config_store::current_release(&database_url).await? else {
        return Ok(None);
    };
    let dir = config_store::PrivateDir::new("donat-serving")?;
    config_store::write_dir(dir.path(), &current.documents)?;
    // A served release that does not load is not "nothing served": the
    // applier looks again rather than drop a column it might read.
    donat_metadata::load_metadata_dir(dir.path())
        .map(Some)
        .map_err(|error| anyhow::anyhow!("release {} does not load: {error}", current.number))
}

/// A release that checked: its files, its metadata, and its Postgres sources.
struct CheckedRelease {
    _dir: donat_server::config_store::PrivateDir,
    metadata: donat_metadata::Metadata,
    sources: Vec<MetadataSourceSelection>,
    /// What is worth saying on an applied release: an index not built.
    notes: Vec<String>,
}

/// What stops a release from being served, as `validate` finds it for each of
/// its Postgres sources — or, when a source cannot be reached at all, that it
/// must be looked at again.
async fn check_release(
    args: &Args,
    store_url: &str,
    number: i64,
    documents: &[donat_server::config_store::Document],
) -> Result<CheckedRelease, Verdict> {
    use donat_server::config_store;
    if documents
        .iter()
        .any(|document| document.path == "extends.yaml")
    {
        return Err(Verdict::Refuse(format!(
            "release {number} has extends.yaml: a release kept in the database composes nothing outside itself"
        )));
    }
    match config_store::editors(documents) {
        Err(error) => return Err(Verdict::Refuse(format!("{error:#}"))),
        Ok(editors) if editors.is_empty() => {
            return Err(Verdict::Refuse(
                "configuration.yaml names no editor: nobody could change it again".into(),
            ));
        }
        Ok(editors) => {
            if let Some(problem) = editors_problem(number, &editors) {
                return Err(Verdict::Refuse(problem));
            }
        }
    }
    let dir = config_store::PrivateDir::new("donat-apply")
        .map_err(|e| Verdict::Retry(format!("{e:#}")))?;
    config_store::write_dir(dir.path(), documents).map_err(|e| Verdict::Retry(format!("{e:#}")))?;
    let metadata = donat_metadata::load_metadata_dir(dir.path())
        .map_err(|error| Verdict::Refuse(format!("the release does not load: {error}")))?;
    // What would stop serving whatever the database holds, first: nothing
    // is changed in the database for a release refused anyway.
    let mut problems = metadata_env_problems(dir.path());
    problems.extend(serve_session_problems(dir.path()));
    if let Ok(metadata) = donat_metadata::load_metadata_dir(dir.path()) {
        problems.extend(
            donat_server::state::start_up_refusals(&metadata)
                .into_iter()
                .map(|problem| format!("serve would refuse to start: {problem}")),
        );
    }
    // The release's data changes: which still run, or why it is refused —
    // said before anything in the database changes.
    let data_changes = match config_store::data_change::pending(store_url, documents).await {
        Ok(Ok(pending)) => pending,
        Ok(Err(refusals)) => {
            problems.extend(refusals);
            Vec::new()
        }
        Err(error) => return Err(Verdict::Retry(format!("{error:#}"))),
    };
    if !problems.is_empty() {
        return Err(Verdict::Refuse(problems.join("\n")));
    }
    let postgres: Vec<&donat_metadata::Source> = metadata
        .sources
        .iter()
        .filter(|source| source.kind == donat_metadata::SourceKind::Postgres)
        .collect();
    let mut sources = Vec::new();
    for source in &postgres {
        let selection = resolve_metadata_source(
            args,
            dir.path().to_path_buf(),
            Some(&source.name),
            // A database the editors connected is named by a kept secret.
            &|name| donat_server::secrets::current(name).ok_or(std::env::VarError::NotPresent),
        )
        .map_err(|error| Verdict::Refuse(format!("source `{}`: {error:#}", source.name)))?;
        sources.push(selection);
    }
    // What the release being served declares: a column it still reads is
    // not dropped from under it.
    let serving = match serving_metadata(args).await {
        Ok(serving) => serving.map(|metadata| config_store::schema::names_used(&metadata)),
        Err(error) => {
            return Err(Verdict::Retry(format!(
                "reading the release being served: {error:#}"
            )));
        }
    };
    let publishing = config_store::schema::names_used(&metadata);
    // The declared schema (spec 022 phase 4), planned for every source before
    // any is changed: a refusal anywhere changes nothing anywhere.
    use config_store::schema::{self, Applied};
    let mut plans = Vec::new();
    let mut drop_plans = Vec::new();
    let mut counts = Vec::new();
    let mut refusals = Vec::new();
    let mut notes = Vec::new();
    for (source, selection) in postgres.iter().zip(&sources) {
        match schema::plan_for(
            &selection.database_url,
            source,
            serving.as_deref(),
            &publishing,
        )
        .await
        {
            Ok(Applied::Done { steps, notes: said }) => {
                notes.extend(said);
                // What destroys data runs last, once the release has checked;
                // a column made required, once the release is served — here
                // it is only counted.
                let (drops, steps): (Vec<String>, Vec<String>) =
                    steps.into_iter().partition(|step| schema::destroys(step));
                let (required, steps): (Vec<String>, Vec<String>) = steps
                    .into_iter()
                    .partition(|step| schema::makes_required(step));
                plans.push((selection, steps));
                drop_plans.push((selection, drops));
                counts.push((selection, required));
            }
            Ok(Applied::Refused(found)) => refusals.extend(found),
            Ok(Applied::Retry(reason)) => return Err(Verdict::Retry(reason)),
            Err(error) => {
                return Err(Verdict::Retry(format!(
                    "source `{}`: {error:#}",
                    source.name
                )));
            }
        }
    }
    if !refusals.is_empty() {
        return Err(Verdict::Refuse(refusals.join("\n")));
    }
    // Additive steps first: a release refused after them leaves a table or a
    // column the serving release does not read.
    for (selection, steps) in &plans {
        match schema::execute(&selection.database_url, steps).await {
            Ok(Applied::Done {
                steps: done,
                notes: said,
            }) => {
                notes.extend(said);
                for step in &done {
                    tracing::info!(release = number, source = %selection.source_name, "{}", schema::shown(step));
                }
            }
            Ok(Applied::Refused(found)) => return Err(Verdict::Refuse(found.join("\n"))),
            Ok(Applied::Retry(reason)) => return Err(Verdict::Retry(reason)),
            Err(error) => {
                return Err(Verdict::Retry(format!(
                    "source `{}`: {error:#}",
                    selection.source_name
                )));
            }
        }
    }
    for selection in &sources {
        match validate::check_source_consistency(
            &selection.database_url,
            &selection.metadata_dir,
            &selection.source_name,
        )
        .await
        {
            Ok(found) => problems.extend(found),
            // Not the release's fault: the source could not be read.
            Err(error) => {
                return Err(Verdict::Retry(format!(
                    "source `{}`: {error:#}",
                    selection.source_name
                )));
            }
        }
    }
    if !problems.is_empty() {
        return Err(Verdict::Refuse(problems.join("\n")));
    }
    // The release checked: its data changes, once each, as the role that
    // cannot reach the store — after the schema they fill.
    match config_store::data_change::run(store_url, number, &data_changes).await {
        Ok(config_store::data_change::Ran::Done(ran)) => {
            for path in ran {
                tracing::info!(release = number, "data change {path} ran");
                notes.push(format!("data change `{path}` ran"));
            }
        }
        Ok(config_store::data_change::Ran::Refused(why)) => return Err(Verdict::Refuse(why)),
        Err(error) => return Err(Verdict::Retry(format!("{error:#}"))),
    }
    // Columns made required: counted now, the data changes having run; made
    // required once this release is served.
    for (selection, required) in &counts {
        for step in required {
            let Some(count) = schema::count_only(step) else {
                continue;
            };
            match schema::execute(&selection.database_url, std::slice::from_ref(&count)).await {
                Ok(Applied::Done { .. }) => notes.push(format!(
                    "{} once this release is served",
                    schema::shown(step)
                )),
                Ok(Applied::Refused(found)) => return Err(Verdict::Refuse(found.join("\n"))),
                Ok(Applied::Retry(reason)) => return Err(Verdict::Retry(reason)),
                Err(error) => return Err(Verdict::Retry(format!("{error:#}"))),
            }
        }
    }
    // Then, the release checked, what destroys data: the columns it drops.
    for (selection, drops) in &drop_plans {
        match schema::execute(&selection.database_url, drops).await {
            Ok(Applied::Done { steps: done, .. }) => {
                for step in &done {
                    tracing::info!(release = number, source = %selection.source_name, "{}", schema::shown(step));
                }
            }
            Ok(Applied::Refused(found)) => return Err(Verdict::Refuse(found.join("\n"))),
            Ok(Applied::Retry(reason)) => return Err(Verdict::Retry(reason)),
            Err(error) => {
                return Err(Verdict::Retry(format!(
                    "source `{}`: {error:#}",
                    selection.source_name
                )));
            }
        }
    }
    Ok(CheckedRelease {
        _dir: dir,
        metadata,
        sources,
        notes,
    })
}

/// What `migrate --metadata-dir` deploys for each source of a checked release:
/// its processes and the triggers its event triggers read from.
async fn deploy_release(release: &CheckedRelease) -> Result<(), String> {
    for selection in &release.sources {
        // A database the deployment only reads has none of the engine's
        // schema, and nothing is deployed in it.
        let needs_engine = release
            .metadata
            .sources
            .iter()
            .find(|source| source.name == selection.source_name)
            .is_some_and(|source| {
                processes::engine_schema_need(&release.metadata, source).is_some()
            });
        // One that never had the engine's schema is only read: nothing to
        // deploy or retire. One that had it is reconciled, so what is no
        // longer declared there is taken away.
        if !needs_engine {
            match donat_server::config_store::schema::has_engine_schema(&selection.database_url)
                .await
            {
                Ok(false) => continue,
                Ok(true) => {}
                Err(error) => {
                    return Err(format!("source `{}`: {error:#}", selection.source_name));
                }
            }
        }
        let deployed = async {
            let deployment = validate::compile_source_process_deployment(
                &selection.database_url,
                &selection.metadata_dir,
                &selection.source_name,
            )
            .await?;
            processes::reconcile(
                &selection.source_name,
                &selection.database_url,
                &deployment.source_catalog,
                &deployment.processes,
            )
            .await?;
            let mut metadata = release.metadata.clone();
            metadata
                .sources
                .retain(|source| source.name == selection.source_name);
            events::reconcile(&selection.database_url, &metadata).await?;
            anyhow::Ok(())
        }
        .await;
        if let Err(error) = deployed {
            return Err(format!("source `{}`: {error:#}", selection.source_name));
        }
    }
    Ok(())
}

/// The deploy-time side of configuration kept in the database. Somebody has
/// to name the first editor, as somebody creates the first person; after that
/// the configuration is written by that role, not by a file.
#[derive(clap::Subcommand, Debug)]
enum ConfigCommand {
    /// Write the first release — this database as the one source, no tables
    /// yet, `--editor` as the role that edits the configuration — and make it
    /// current. Running it again changes nothing.
    Init(ConfigInitArgs),
    /// Say which release is current: its number, digest, documents and editors.
    Show,
    /// Bring a metadata directory in: the first release when there is none
    /// (it must name an editor, or `--editor` does), otherwise the draft, for
    /// an editor to publish. Its SQL migrations are run as before, by
    /// `donat migrate`.
    Import(ConfigImportArgs),
    /// A data change left `started` (the applier stopped while it ran):
    /// once a person has checked whether it changed the data, forget it, so
    /// the release that carries it runs it again — or remove it from the
    /// draft first if it did.
    DataChange(ConfigDataChangeArgs),
    /// Write the current release into a new directory, as a metadata
    /// directory: for review, for a backup, for a repository.
    Export(ConfigExportArgs),
}

#[derive(clap::Args, Debug)]
struct ConfigImportArgs {
    /// The metadata directory to bring in.
    #[arg(long)]
    metadata_dir: PathBuf,
    /// A role to edit the configuration, added to configuration.yaml's
    /// editors (required when the directory names none).
    #[arg(long)]
    editor: Option<String>,
    /// Who ran it, for the journal.
    #[arg(long, default_value = "deploy")]
    actor: String,
    /// Bring it in only as the first release: when a release is already
    /// current, change nothing — not even the draft. What a deploy that
    /// seeds a deployment runs on every upgrade.
    #[arg(long)]
    first_only: bool,
}

#[derive(clap::Args, Debug)]
struct ConfigDataChangeArgs {
    /// The data change, as its path in the release (`data/001-fill.sql`).
    #[arg(long)]
    forget: String,
}

#[derive(clap::Args, Debug)]
struct ConfigExportArgs {
    /// The directory to write; it must not hold any of the files.
    #[arg(long)]
    out: PathBuf,
}

#[derive(clap::Args, Debug)]
struct ConfigInitArgs {
    /// The role that edits this deployment's configuration.
    #[arg(long)]
    editor: String,
    /// The name of the Postgres source this database becomes.
    #[arg(long, default_value = "default")]
    source: String,
    /// Who ran it, for the journal.
    #[arg(long, default_value = "deploy")]
    actor: String,
}

/// The people a deployment lets in, created from where the database already
/// is.
///
/// Somebody has to be first, and an HTTP route that creates a user would be a
/// management API — which this engine does not have. So the first operator is
/// invited here, by whoever already holds the database access every other
/// deploy-time step requires. Everybody after that is a row a role was granted
/// a permission to insert.
#[derive(clap::Subcommand, Debug)]
enum AuthCommand {
    /// Create a user, or find the one with that address. Running it again
    /// changes nothing, so a stand can run it on every start.
    User(AuthInviteArgs),
    /// Create a user (or find one by address) and print a one-time link at
    /// which they choose their password. Every run is a new link.
    Invite(AuthInviteArgs),
    /// Give an existing user a password read from standard input, ending
    /// every session they hold. Whoever runs this knows the password, so the
    /// user must change it at their next sign-in unless
    /// `--no-change-required` says it is already their own.
    SetPassword(AuthSetPasswordArgs),
    /// Issue an access key for an existing user — typically a service
    /// account, a user with a role and no password — and print it once. A
    /// program presents it as a bearer and acts as that user, under the role
    /// their row holds. Needs the serving engine's `DONAT_AUTH_*` settings;
    /// `--metadata-dir` as well for a user who belongs to a tenant.
    Key(AuthKeyArgs),
    /// Revoke a user's access key of this name now.
    RevokeKey(AuthRevokeKeyArgs),
    /// Stop a user signing in and end the sessions, keys and connected
    /// applications they hold, without deleting the row.
    Block(AuthEmailArgs),
    /// Let a blocked user sign in again. What the block ended stays ended:
    /// they sign in anew, and a service account is issued a new key.
    Unblock(AuthEmailArgs),
    /// Delete a user, with their sessions, keys, devices and connected
    /// applications. `--confirm` repeats the address. Prints the user id, for
    /// `donat memory forget --subject` and `donat approvals forget --subject`.
    Delete(AuthDeleteArgs),
}

#[derive(clap::Args, Debug)]
struct AuthEmailArgs {
    #[arg(long)]
    email: String,
}

#[derive(clap::Args, Debug)]
struct AuthDeleteArgs {
    #[arg(long)]
    email: String,
    /// The same address again: deleting a person cannot be undone.
    #[arg(long)]
    confirm: String,
}

#[derive(clap::Args, Debug)]
struct AuthKeyArgs {
    #[arg(long)]
    email: String,
    /// What the key is called, so it can be told apart and revoked by name.
    #[arg(long)]
    name: String,
    /// How long the key lives: 1 to 365 days, 90 unless given.
    #[arg(long, allow_negative_numbers = true)]
    expires_in_days: Option<i64>,
    /// When a live key of this name exists, issue nothing and succeed: a
    /// deploy script may run the command every time.
    #[arg(long, conflicts_with = "replace")]
    if_missing: bool,
    /// When a live key of this name exists, revoke it and issue a new one.
    #[arg(long)]
    replace: bool,
}

#[derive(clap::Args, Debug)]
struct AuthRevokeKeyArgs {
    #[arg(long)]
    email: String,
    #[arg(long)]
    name: String,
}

#[derive(clap::Args, Debug)]
struct AuthInviteArgs {
    #[arg(long)]
    email: String,
    /// The role their sessions are issued for. Must be one the metadata
    /// declares, or they will be refused when they sign in.
    #[arg(long)]
    role: Option<String>,
    /// The `user_id` to create them under, when the application's own tables
    /// already key on one. Generated otherwise.
    #[arg(long)]
    user_id: Option<String>,
    /// The tenant they belong to, on a deployment that declares tenancy.
    #[arg(long)]
    tenant: Option<String>,
    /// How long a new invitation link is good for: `1h`, `30m`, `7d`, or
    /// seconds (a minute to ninety days; seven days without it). Running
    /// the command again while a link is still good prints that link. Only
    /// `invite` reads it.
    #[arg(long)]
    expires_in: Option<String>,
}

#[derive(clap::Args, Debug)]
struct AuthSetPasswordArgs {
    #[arg(long)]
    email: String,
    /// The password is the user's own — a stand setting its operator's
    /// password from its own environment — and they are not asked to change
    /// it when they sign in.
    #[arg(long)]
    no_change_required: bool,
}

/// The operator's side of what agents remember.
///
/// A pair an agent stored is served to the person it was stored for and to
/// nobody else, and no role reads the table it is kept in. There is no
/// management API to list or remove one over HTTP, and there will not be:
/// that would be an endpoint with authority over other people's rows. So the
/// operator runs these here, with the database access every other
/// deploy-time step already requires.
///
/// `list` reads. `forget` removes rows and changes nothing else. `dump`
/// writes files and touches no row: it is the only way a pair reaches anyone
/// but its writer, and only after a person has reviewed and committed what
/// it wrote — a dumped file does not load until its reviewer has replaced
/// the `source` the dump gave it.
#[derive(clap::Subcommand, Debug)]
enum MemoryCommand {
    /// Print stored pairs, the most recently stored first. Read-only.
    List(MemoryListArgs),
    /// Remove pairs by id, everything one person stored, or what expired.
    Forget(MemoryForgetArgs),
    /// Write stored pairs as knowledge example files, for review.
    Dump(MemoryDumpArgs),
}

#[derive(clap::Args, Debug)]
struct MemoryListArgs {
    /// Metadata source whose database holds the stored pairs.
    #[arg(long)]
    source: String,
    /// Only pairs stored as this role.
    #[arg(long)]
    role: Option<String>,
    /// Only pairs stored by this person.
    #[arg(long)]
    subject: Option<String>,
    /// Only pairs stored in this tenant.
    #[arg(long)]
    tenant: Option<String>,
    #[arg(long, default_value_t = 20)]
    limit: i64,
    #[arg(long, default_value_t = 0)]
    offset: i64,
    /// Also the calls a later store replaced, which no tool serves.
    #[arg(long)]
    include_superseded: bool,
    /// Also what each call was made with. It may hold a person's data.
    #[arg(long)]
    with_arguments: bool,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct MemoryForgetArgs {
    /// Metadata source whose database holds the stored pairs.
    #[arg(long)]
    source: String,
    /// A pair to remove, by the id `list` prints. Repeatable.
    #[arg(long)]
    id: Vec<uuid::Uuid>,
    /// Remove everything this person stored, the facts their agents
    /// remembered and the questions they asked that went unanswered, in every
    /// role and tenant.
    #[arg(long)]
    subject: Option<String>,
    /// Repeat the subject. A bare flag would be too easy to paste.
    #[arg(long)]
    confirm: Option<String>,
    /// Remove what has expired, and the replaced calls nothing can serve:
    /// what the engine's sweep removes. For a database no engine sweeps — a
    /// deployment that no longer lets any role store. Also the unanswered
    /// questions older than their days.
    #[arg(long)]
    expired: bool,
    /// With --expired: remove unanswered questions older than this many days
    /// rather than what `context.unanswered.retention_days` declares (90 when
    /// the block is gone).
    #[arg(long)]
    unanswered_days: Option<u32>,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct MemoryDumpArgs {
    /// Metadata source whose database holds the stored pairs.
    #[arg(long)]
    source: String,
    /// Where to write one example file per question: a directory to review
    /// them in, or the deployment's `knowledge/examples`. A file a person
    /// wrote or reviewed is never rewritten — the stored call goes beside it
    /// — and a dumped file does not load until its `source: stored query`
    /// has been replaced by the reviewer's own, so a deployment with an
    /// unreviewed dump in it does not start.
    #[arg(long)]
    out: PathBuf,
    /// Only pairs stored as this role.
    #[arg(long)]
    role: Option<String>,
    /// Only pairs stored by this person.
    #[arg(long)]
    subject: Option<String>,
    /// Only pairs stored in this tenant.
    #[arg(long)]
    tenant: Option<String>,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

/// The operator's side of calls that waited for a person's approval.
///
/// A request is kept with the session of the person who asked, and served to
/// that person and to the approvers of their tenant, and to nobody else. No
/// role reads the table, and there is no management API over HTTP to list or
/// remove one: that would be an endpoint with authority over other people's
/// requests. So the operator runs these here, with the database access every
/// other deploy-time step already requires. Neither decides a request.
#[derive(clap::Subcommand, Debug)]
enum ApprovalsCommand {
    /// Print requests, the most recent first. Read-only.
    List(ApprovalsListArgs),
    /// Remove everything one person asked, or sweep what expired.
    Forget(ApprovalsForgetArgs),
}

/// A person binds their own chat to be told what waits for them (spec 023);
/// nobody's address is in metadata, and no role reads the table. The operator
/// removes a person's bindings here, as part of their erasure.
#[derive(clap::Subcommand, Debug)]
enum NotificationsCommand {
    /// Remove everything notifications keep about one person.
    Forget(NotificationsForgetArgs),
}

#[derive(clap::Args, Debug)]
struct NotificationsForgetArgs {
    /// Metadata source whose database holds the bindings.
    #[arg(long)]
    source: String,
    /// Remove this person's bindings, codes and deliveries, in every role and
    /// tenant.
    #[arg(long)]
    subject: String,
    /// Repeat the subject. A bare flag would be too easy to paste.
    #[arg(long)]
    confirm: Option<String>,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct ApprovalsListArgs {
    /// Metadata source whose database holds the requests.
    #[arg(long)]
    source: String,
    /// Only requests asked as this role.
    #[arg(long)]
    role: Option<String>,
    /// Only requests this person asked.
    #[arg(long)]
    subject: Option<String>,
    /// Only requests asked in this tenant.
    #[arg(long)]
    tenant: Option<String>,
    /// Only requests in this status: pending, executed, rejected, failed or
    /// expired.
    #[arg(long)]
    status: Option<String>,
    #[arg(long, default_value_t = 20)]
    limit: i64,
    #[arg(long, default_value_t = 0)]
    offset: i64,
    /// Also what each call was asked with. It may hold a person's data.
    #[arg(long)]
    arguments: bool,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct ApprovalsForgetArgs {
    /// Metadata source whose database holds the requests.
    #[arg(long)]
    source: String,
    /// Remove everything this person asked, in every role and tenant, and
    /// clear their name from every request they decided.
    #[arg(long)]
    subject: Option<String>,
    /// Repeat the subject. A bare flag would be too easy to paste.
    #[arg(long)]
    confirm: Option<String>,
    /// With --subject: only in this tenant, as the registry spells its key.
    /// The same subject in another tenant is left alone.
    #[arg(long)]
    tenant: Option<String>,
    /// Mark what waited past its expiry expired, and remove what was decided
    /// or expired more than 30 days ago: what the engine's sweep does. For a
    /// database no engine sweeps — a deployment that no longer declares
    /// approval:.
    #[arg(long)]
    expired: bool,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

/// The tenancy migration, derived.
///
/// `tenancy.yaml` is short and the migration under it is not, and every line
/// of it follows from the declaration plus the catalogue. Deriving it removes
/// the class of mistake a hand-written one carries: a column scoped to a store
/// while something keyed by it is still scoped to the deployment.
///
/// This writes a file; it does not apply one. The serving binary runs no DDL,
/// and a schema change nobody read is the opposite of a deploy gate.
#[derive(clap::Subcommand, Debug)]
enum TenancyCommand {
    /// Write the migration the declaration implies.
    Plan(TenancyPlanArgs),
    /// Report what differs, write nothing, exit non-zero if anything does.
    Check(TenancyCheckArgs),
    /// Read one tenant's rows out, before removing it or on request. The
    /// export includes the calls kept for approval, each with the whole
    /// session its requester asked under — every variable a token or an
    /// authentication hook put in it, credentials included. Treat it as such.
    Export(TenancyExportArgs),
    /// Remove one tenant. Refuses while the registry still serves it.
    Erase(TenancyEraseArgs),
}

#[derive(clap::Args, Debug)]
struct TenancyExportArgs {
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    #[arg(long)]
    source: Option<String>,
    /// The tenant to read out.
    #[arg(long)]
    tenant: String,
    /// Where to write one JSON file per table that has rows.
    #[arg(long)]
    out: PathBuf,
}

#[derive(clap::Args, Debug)]
struct TenancyEraseArgs {
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    #[arg(long)]
    source: Option<String>,
    /// The tenant to remove.
    #[arg(long)]
    tenant: String,
    /// Repeat the tenant id. A flag that is merely present is a flag that gets
    /// pasted; this one has to be typed.
    #[arg(long)]
    confirm: String,
}

#[derive(clap::Args, Debug)]
struct TenancyPlanArgs {
    /// Metadata directory (defaults to --metadata-dir).
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    /// Metadata source (defaults to the only one).
    #[arg(long)]
    source: Option<String>,
    /// Where to write the migration.
    #[arg(long, default_value = "migrations")]
    out: PathBuf,
    /// The version stamp for the file name. Defaults to the current time.
    #[arg(long)]
    stamp: Option<String>,
    /// The tenant every row already in the database belongs to. Required where
    /// a tracked table is not empty, because the key cannot be `NOT NULL`
    /// without one — which is what turning a single-tenant deployment into a
    /// tenanted one always needs.
    #[arg(long)]
    backfill: Option<String>,
}

#[derive(clap::Args, Debug)]
struct TenancyCheckArgs {
    /// Metadata directory (defaults to --metadata-dir).
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    /// Metadata source (defaults to the only one).
    #[arg(long)]
    source: Option<String>,
}

/// `donat test`: the application's tests are declarations too.
///
/// A `*_test.yaml` sits beside the metadata file it exercises; `donat.test.yaml`
/// at the application root says what the engine needs to boot it. Every test
/// case gets a fresh database, the engine's and the application's migrations,
/// and this same binary serving the metadata — so what passes here is what
/// deploys. Where Postgres is and where the engine's migrations live are the
/// machine's business and come from flags or the environment.
#[derive(clap::Args, Debug)]
struct TestArgs {
    /// Application root: the directory holding `donat.test.yaml`.
    #[arg(long, default_value = ".")]
    app_dir: PathBuf,
    /// Admin Postgres connection; each test creates and drops a database on it.
    #[arg(long, env = "DONAT_TEST_DATABASE_URL")]
    database_url: Option<String>,
    /// The engine's own migrations (`/usr/share/donat/migrations` in the image).
    #[arg(long, env = "DONAT_ENGINE_MIGRATIONS_DIR")]
    engine_migrations_dir: Option<PathBuf>,
    /// Run only the cases whose `<file>::<name>` contains this text.
    #[arg(long)]
    filter: Option<String>,
    /// Where engine logs go (one per test case).
    #[arg(long, default_value = "target/app-test-logs")]
    log_dir: PathBuf,
    /// Also write a JUnit XML report here, for CI annotations.
    #[arg(long)]
    junit: Option<PathBuf>,
    /// Test cases to run at once (each is its own database and engine);
    /// default one per core.
    #[arg(long, short = 'j', env = "DONAT_TEST_JOBS")]
    jobs: Option<usize>,
}

impl TestArgs {
    fn resolve(&self) -> anyhow::Result<(donat_testkit::AppTestConfig, donat_testkit::RunConfig)> {
        let app_dir = self
            .app_dir
            .canonicalize()
            .with_context(|| format!("application root {}", self.app_dir.display()))?;
        let app = donat_testkit::AppTestConfig::load(&app_dir)?;
        let admin_database_url = self
            .database_url
            .clone()
            .or_else(|| std::env::var("PG_URL").ok())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no Postgres to test on: pass --database-url or set DONAT_TEST_DATABASE_URL"
                )
            })?;
        let engine_binary = std::env::current_exe().context("locating this binary")?;
        let engine_migrations_dir = match &self.engine_migrations_dir {
            Some(dir) => dir.clone(),
            None => default_engine_migrations_dir(&engine_binary).ok_or_else(|| {
                anyhow::anyhow!(
                    "cannot find the engine's migrations: pass --engine-migrations-dir or set \
                     DONAT_ENGINE_MIGRATIONS_DIR"
                )
            })?,
        };
        Ok((
            app,
            donat_testkit::RunConfig {
                engine_binary,
                engine_migrations_dir,
                admin_database_url,
                log_dir: self.log_dir.clone(),
                filter: self.filter.clone(),
                jobs: self.jobs,
            },
        ))
    }
}

/// The image ships the engine's migrations beside the binary; a development
/// checkout has them at the workspace root, two levels above `target/debug`.
fn default_engine_migrations_dir(engine_binary: &Path) -> Option<PathBuf> {
    let shipped = PathBuf::from("/usr/share/donat/migrations");
    if shipped.is_dir() {
        return Some(shipped);
    }
    engine_binary
        .ancestors()
        .map(|dir| dir.join("migrations"))
        .find(|dir| dir.is_dir())
}

/// The OAuth2 credential lifecycle, and the reason it is a CLI.
///
/// A refresh token is the one credential the engine has to write rather than
/// read, and obtaining the first one needs a human at a browser. Doing that
/// over HTTP would mean an endpoint that accepts a provider `code` and stores
/// a credential — a management API, which this engine does not have and will
/// not grow. So the operator runs it here, with the same database access every
/// other deploy-time step already requires.
#[derive(clap::Subcommand, Debug)]
enum ConnectorCommand {
    /// Obtain and store the first token for one connector instance.
    Authorize(ConnectorAuthorizeArgs),
    /// Read-only credential inventory, and revocation.
    #[command(subcommand)]
    Credentials(CredentialsCommand),
}

#[derive(clap::Subcommand, Debug)]
enum CredentialsCommand {
    /// List stored credentials for a source. No secrets; exits non-zero when a
    /// configured instance has none.
    List(CredentialsListArgs),
    /// Revoke at the provider (when it declares an endpoint) and delete.
    Revoke(CredentialsRevokeArgs),
}

#[derive(clap::Args, Debug)]
struct ConnectorAuthorizeArgs {
    /// Metadata source holding this connector's credentials.
    #[arg(long)]
    source: String,
    /// The connector instance name (`name:` in metadata).
    #[arg(long)]
    instance: String,
    /// The connector module, checked against the instance's declaration.
    #[arg(long)]
    connector: Option<String>,
    /// The provider's own account identifier, when its token response does not
    /// carry one.
    #[arg(long)]
    subject: Option<String>,
    /// For an `mcp.yaml` upstream or a connector instance held per person:
    /// the person this account is used for — the value of its `person`
    /// session variable in their session. The person signs in at the printed
    /// URL themselves.
    #[arg(long)]
    holder: Option<String>,
    /// With `--holder`, in a tenanted deployment: the person's tenant.
    #[arg(long)]
    tenant: Option<String>,
    /// Capture the redirect with a one-shot listener on `127.0.0.1:<port>`
    /// instead of pasting it. Never binds a public address.
    #[arg(long)]
    listen: Option<u16>,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct CredentialsListArgs {
    #[arg(long)]
    source: String,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct CredentialsRevokeArgs {
    #[arg(long)]
    source: String,
    #[arg(long)]
    instance: String,
    #[arg(long)]
    connector: Option<String>,
    /// Which provider account to revoke. May be left out with `--holder`: one
    /// person holds one account.
    #[arg(long, required_unless_present = "holder")]
    subject: Option<String>,
    /// For an `mcp.yaml` upstream or a connector instance held per person:
    /// whose credential.
    #[arg(long)]
    holder: Option<String>,
    /// With `--holder`, in a tenanted deployment: the person's tenant.
    #[arg(long)]
    tenant: Option<String>,
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

/// The two read-only diagnostics
/// [[002-durable-process-operational-contracts]] permits.
///
/// There is deliberately nothing here that cancels, retries, replays or
/// otherwise changes an instance: doing that from a CLI would be the
/// permission bypass the whole engine is built to refuse. Recovery stays an
/// explicit declared command, called as any other caller calls one.
#[derive(clap::Subcommand, Debug)]
enum ProcessCommand {
    /// Print one instance's journal — state, events, activities, transitions.
    Inspect(ProcessInstanceArgs),
    /// Check that one instance's recorded history is internally consistent.
    /// Exits non-zero when it is not.
    VerifyHistory(ProcessInstanceArgs),
}

#[derive(clap::Args, Debug)]
struct ProcessInstanceArgs {
    /// Metadata source the instance belongs to.
    #[arg(long)]
    source: String,
    /// The instance id.
    #[arg(long)]
    instance: uuid::Uuid,
    /// Metadata directory used to resolve the source's database.
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
struct MigrateArgs {
    /// Directory of `V{n}__name.sql` migration files.
    #[arg(long, default_value = "migrations")]
    migrations_dir: PathBuf,
    /// If given, also reconcile table event-trigger DDL (per-table Postgres
    /// triggers) from this metadata directory after applying SQL migrations.
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    /// Metadata source to migrate. Valid only with a metadata directory.
    #[arg(long)]
    source: Option<String>,
    /// Apply the SQL migrations and nothing else: no metadata check, no
    /// Process revisions, no event-trigger DDL. With a metadata directory the
    /// migrations go to the selected source's own database, resolved from its
    /// `connection_info` as `validate` resolves it — which is how a second
    /// Postgres source gets its schema before its metadata is deployed.
    #[arg(long)]
    schema_only: bool,
    /// Change nothing: print the migrations this run would apply and every
    /// version already applied under another name, and exit non-zero if
    /// there is one. Run it against the database (or a copy of it) before an
    /// upgrade.
    #[arg(long)]
    check: bool,
}

#[derive(clap::Args, Debug)]
struct ValidateArgs {
    /// Metadata directory to validate (defaults to --metadata-dir).
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    /// Metadata source to validate.
    #[arg(long)]
    source: Option<String>,
    /// The metadata is served by a program that embeds the engine and hands
    /// it each session itself, not by `donat serve`: do not check how `serve`
    /// would resolve sessions (`DONAT_GRAPHQL_JWT_SECRET`, the auth hook, the
    /// unauthorized role, `DONAT_AUTH_*`), which such a program never reads.
    #[arg(long)]
    embedded: bool,
}

#[derive(clap::Args, Debug)]
struct HelpArgs {
    /// What to read: nothing for the contents, `connectors`, `capabilities`,
    /// or a name — `donat help github` finds the connector by itself.
    #[arg(value_name = "TOPIC")]
    topic: Vec<String>,
    /// `text` (the default) or `markdown`, which prints the same content as a
    /// document to redirect into a file.
    #[arg(long, default_value = "text")]
    format: String,
}

#[derive(clap::Args, Debug)]
struct CodegenArgs {
    /// `go` is the only target today.
    #[arg(value_parser = ["go"])]
    target: String,
    /// Metadata directory (defaults to --metadata-dir).
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    /// Output directory for the generated file.
    #[arg(long, default_value = "gen")]
    out: PathBuf,
    /// Go package name for the generated file.
    #[arg(long, default_value = "donat_gen")]
    package: String,
}

#[derive(clap::Args, Debug)]
struct DumpCoreConfigArgs {
    /// Metadata directory (defaults to --metadata-dir).
    #[arg(long)]
    metadata_dir: Option<PathBuf>,
    /// Output file for the `{metadata, catalog}` JSON.
    #[arg(long, default_value = "core-config.json")]
    out: PathBuf,
    /// Do not write: compare the existing file with what would be written and
    /// exit non-zero if they differ. For CI, where a snapshot that has drifted
    /// from its metadata is a defect rather than a thing to fix silently.
    #[arg(long)]
    check: bool,
}

#[derive(clap::Args, Debug)]
struct ServeArgs {
    #[arg(long)]
    server_port: Option<u16>,
    /// Accepted for compatibility; ignored.
    #[arg(long)]
    enable_telemetry: Option<String>,
    #[arg(long, default_value_t = false)]
    stringify_numeric_types: bool,
    /// CLI override of `--enabled-apis` (wins over the global flag / env).
    #[arg(long)]
    enabled_apis: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeploymentSelection {
    RefineryOnly {
        database_url: String,
        migrations_dir: PathBuf,
    },
    MetadataSource {
        metadata_dir: PathBuf,
        source_name: String,
        database_url: String,
        migrations_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataSourceSelection {
    pub metadata_dir: PathBuf,
    pub source_name: String,
    pub database_url: String,
}

pub(crate) fn resolve_migrate_selection(
    global: &Args,
    cli: &MigrateArgs,
    read_env: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> anyhow::Result<DeploymentSelection> {
    let metadata_dir = cli
        .metadata_dir
        .clone()
        .or_else(|| global.metadata_dir.clone());

    let Some(metadata_dir) = metadata_dir else {
        if cli.source.is_some() {
            anyhow::bail!("--source requires --metadata-dir");
        }
        let database_url = resolve_global_database_url(global, &read_env)?.ok_or_else(|| {
            anyhow::anyhow!("--database-url or --metadata-database-url is required")
        })?;
        return Ok(DeploymentSelection::RefineryOnly {
            database_url,
            migrations_dir: cli.migrations_dir.clone(),
        });
    };

    let selected = resolve_metadata_source(global, metadata_dir, cli.source.as_deref(), &read_env)?;
    if cli.schema_only {
        return Ok(DeploymentSelection::RefineryOnly {
            database_url: selected.database_url,
            migrations_dir: cli.migrations_dir.clone(),
        });
    }
    Ok(DeploymentSelection::MetadataSource {
        metadata_dir: selected.metadata_dir,
        source_name: selected.source_name,
        database_url: selected.database_url,
        migrations_dir: Some(cli.migrations_dir.clone()),
    })
}

pub(crate) fn resolve_validate_selection(
    global: &Args,
    cli: &ValidateArgs,
    read_env: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> anyhow::Result<MetadataSourceSelection> {
    let metadata_dir = cli
        .metadata_dir
        .clone()
        .or_else(|| global.metadata_dir.clone())
        .ok_or_else(|| anyhow::anyhow!("validate needs --metadata-dir"))?;
    resolve_metadata_source(global, metadata_dir, cli.source.as_deref(), &read_env)
}

/// Which database holds the instance's journal.
///
/// A Process journal is source-local, so the source has to be named. With a
/// metadata directory the source's own URL is used, exactly as `validate`
/// resolves it; without one the global URL is the only candidate, and it is
/// only usable when the deployment has a single source anyway.
pub(crate) fn resolve_process_source_url(
    global: &Args,
    cli: &ProcessInstanceArgs,
) -> anyhow::Result<String> {
    if let Some(metadata_dir) = cli
        .metadata_dir
        .clone()
        .or_else(|| global.metadata_dir.clone())
    {
        let selection =
            resolve_metadata_source(global, metadata_dir, Some(&cli.source), &|name| {
                std::env::var(name)
            })?;
        return Ok(selection.database_url);
    }
    resolve_global_database_url(global, &|name| std::env::var(name))?.ok_or_else(|| {
        anyhow::anyhow!(
            "reading a Process journal needs --metadata-dir (to resolve the source's database) \
             or --database-url"
        )
    })
}

fn resolve_metadata_source(
    global: &Args,
    metadata_dir: PathBuf,
    requested_source: Option<&str>,
    read_env: &impl Fn(&str) -> Result<String, std::env::VarError>,
) -> anyhow::Result<MetadataSourceSelection> {
    use donat_metadata::{DatabaseUrl, SourceKind};

    let metadata = donat_metadata::load_metadata_dir(&metadata_dir).map_err(|error| {
        anyhow::anyhow!(
            "failed to load metadata from {}: {error}",
            metadata_dir.display()
        )
    })?;

    let source = match requested_source {
        Some(source_name) => metadata
            .sources
            .iter()
            .find(|source| source.name == source_name)
            .ok_or_else(|| anyhow::anyhow!("source `{source_name}` was not found in metadata"))?,
        None => {
            let mut postgres_sources = metadata
                .sources
                .iter()
                .filter(|source| source.kind == SourceKind::Postgres);
            let source = postgres_sources
                .next()
                .ok_or_else(|| anyhow::anyhow!("metadata contains no Postgres source"))?;
            if postgres_sources.next().is_some() {
                anyhow::bail!(
                    "metadata contains multiple Postgres sources; pass --source explicitly"
                );
            }
            source
        }
    };

    if source.kind != SourceKind::Postgres {
        anyhow::bail!("source `{}` is not Postgres", source.name);
    }

    let database_url = match source
        .configuration
        .connection_info
        .as_ref()
        .map(|connection| &connection.database_url)
    {
        Some(DatabaseUrl::Url(url)) => url.clone(),
        Some(DatabaseUrl::FromEnv { from_env }) => read_env(from_env)
            .map_err(|_| anyhow::anyhow!("source `{}` requires environment variable `{from_env}`", source.name))?,
        None => resolve_global_database_url(global, read_env)?.ok_or_else(|| {
            anyhow::anyhow!(
                "source `{}` has no connection URL and --database-url or --metadata-database-url is required",
                source.name
            )
        })?,
    };

    Ok(MetadataSourceSelection {
        metadata_dir,
        source_name: source.name.clone(),
        database_url,
    })
}

fn resolve_global_database_url(
    global: &Args,
    read_env: &impl Fn(&str) -> Result<String, std::env::VarError>,
) -> anyhow::Result<Option<String>> {
    if let Some(url) = &global.database_url {
        return Ok(Some(url.clone()));
    }
    if let Some(url) = &global.metadata_database_url {
        return Ok(Some(url.clone()));
    }
    if let Some(url) = read_optional_env("DONAT_DATABASE_URL", read_env)? {
        return Ok(Some(url));
    }
    read_optional_env("DONAT_GRAPHQL_DATABASE_URL", read_env)
}

fn read_optional_env(
    name: &str,
    read_env: &impl Fn(&str) -> Result<String, std::env::VarError>,
) -> anyhow::Result<Option<String>> {
    match read_env(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            anyhow::bail!("environment variable `{name}` is not valid Unicode")
        }
    }
}

/// `donat introspect`: the arguments.
#[derive(clap::Args, Debug)]
struct IntrospectArgs {
    /// The metadata directory whose `databases.yaml` declares the source.
    #[arg(long)]
    metadata_dir: PathBuf,
    /// The source, by its name in `databases.yaml`. Its connection URL is
    /// read from the environment variable its declaration names, as `serve`
    /// reads it.
    #[arg(long)]
    source: String,
    /// A schema to read; repeat for several. Default: every schema but the
    /// engine's own.
    #[arg(long = "schema")]
    schemas: Vec<String>,
    /// Write what was found — tables, columns, keys, comments, the planner's
    /// row estimate — as JSON to this file.
    #[arg(long)]
    summary: Option<PathBuf>,
    /// Write nothing; exit non-zero when the database has tables the source
    /// does not track, or the source tracks tables the database lacks.
    #[arg(long)]
    check: bool,
}

async fn run_introspect_command(args: &Args, cli: &IntrospectArgs) -> anyhow::Result<()> {
    // The connection is resolved by loading the directory, which needs the
    // source's tables file to be where introspect may write it.
    donat_server::introspect::prepare(&donat_server::introspect::Options {
        metadata_dir: &cli.metadata_dir,
        source: &cli.source,
        database_url: "",
        schemas: &cli.schemas,
        summary: cli.summary.as_deref(),
        check: cli.check,
    })?;
    let selected =
        resolve_metadata_source(args, cli.metadata_dir.clone(), Some(&cli.source), &|name| {
            std::env::var(name)
        })?;
    let outcome = donat_server::introspect::run(&donat_server::introspect::Options {
        metadata_dir: &selected.metadata_dir,
        source: &cli.source,
        database_url: &selected.database_url,
        schemas: &cli.schemas,
        summary: cli.summary.as_deref(),
        check: cli.check,
    })
    .await?;
    if cli.check {
        for table in &outcome.untracked {
            println!("untracked: {table}");
        }
        for table in &outcome.missing {
            println!("missing: {table}");
        }
        if !outcome.untracked.is_empty() || !outcome.missing.is_empty() {
            anyhow::bail!(
                "source `{}` differs from its database: {} untracked, {} missing",
                cli.source,
                outcome.untracked.len(),
                outcome.missing.len()
            );
        }
        println!(
            "source `{}` tracks every table its database has",
            cli.source
        );
        return Ok(());
    }
    if outcome.written.is_empty() {
        println!(
            "source `{}` already tracks every table; nothing written",
            cli.source
        );
    } else {
        for path in &outcome.written {
            println!("wrote {}", path.display());
        }
        println!(
            "{} table(s) tracked with no permissions: grant each role what it may see",
            outcome.untracked.len()
        );
    }
    for table in &outcome.missing {
        println!("missing: {table} is tracked but the database no longer has it");
    }
    Ok(())
}

#[derive(clap::Subcommand, Debug)]
enum McpCommand {
    /// List an upstream's tools once, with the deployment's credential, and
    /// write what each published tool says to `mcp_upstreams/<upstream>.yaml`
    /// for review. `--check` writes nothing and exits non-zero on drift.
    Pin {
        /// The metadata directory whose `mcp.yaml` declares the upstream.
        #[arg(long)]
        metadata_dir: std::path::PathBuf,
        /// The upstream, by its name in `mcp.yaml`.
        #[arg(long)]
        upstream: String,
        #[arg(long)]
        check: bool,
        /// For an OAuth2 upstream: the source whose credential store holds
        /// the token it is listed with. Derived as the engine derives it —
        /// `credential.oauth2.source`, else the tenanted source, else
        /// `default` — and checked when given.
        #[arg(long)]
        source: Option<String>,
        /// For an upstream held per person: list it as this person, who has
        /// connected with `donat connector authorize --holder`.
        #[arg(long)]
        holder: Option<String>,
        /// With `--holder`, in a tenanted deployment: the person's tenant, as
        /// the tenant registry spells its key.
        #[arg(long)]
        tenant: Option<String>,
    },
}

async fn run_mcp_command(args: &Args, command: &McpCommand) -> anyhow::Result<()> {
    let McpCommand::Pin {
        metadata_dir,
        upstream,
        check,
        source,
        holder,
        tenant,
    } = command;
    let upstreams = donat_metadata::load_upstreams(metadata_dir)?;
    let Some(declared) = upstreams
        .iter()
        .find(|candidate| &candidate.name == upstream)
    else {
        anyhow::bail!("mcp.yaml declares no upstream `{upstream}`");
    };
    // An OAuth2 upstream is listed with a stored token, read from the
    // credential store of `--source`: `mcp.yaml` alone is read here, since
    // the full metadata needs the pinned catalog this command writes.
    let authorization = match declared.credential.oauth2() {
        None => None,
        Some(_) => {
            let database_url = resolve_global_database_url(args, &|name| std::env::var(name))?
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "`{upstream}` is listed with a stored OAuth2 token: set DONAT_DATABASE_URL \
                         to the database its credential is kept in"
                    )
                })?;
            Some(
                donat_server::credentials::cli::pin_authorization(
                    &database_url,
                    metadata_dir,
                    declared,
                    source.as_deref(),
                    &donat_server::credentials::cli::HolderArgs {
                        holder: holder.clone(),
                        tenant: tenant.clone(),
                    },
                )
                .await?,
            )
        }
    };
    let (initialized, listed) =
        donat_server::mcp_gateway_list_tools(declared, authorization.as_deref())
            .await
            .map_err(anyhow::Error::msg)?;
    let mut tools = Vec::new();
    for published in &declared.tools {
        let Some(found) = listed.iter().find(|tool| {
            tool.get("name").and_then(serde_json::Value::as_str)
                == Some(published.upstream.as_str())
        }) else {
            anyhow::bail!("`{upstream}` has no tool `{}`", published.upstream);
        };
        tools.push(donat_metadata::upstreams::PinnedTool {
            name: published.upstream.clone(),
            description: found
                .get("description")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            input_schema: found
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({ "type": "object" })),
        });
    }
    let path = metadata_dir
        .join(donat_metadata::upstreams::PIN_DIR)
        .join(format!("{upstream}.yaml"));
    if *check {
        let pinned: donat_metadata::upstreams::UpstreamPin =
            serde_yaml::from_str(&std::fs::read_to_string(&path)?)?;
        let mut drift = Vec::new();
        for tool in &tools {
            match pinned.tools.iter().find(|old| old.name == tool.name) {
                None => drift.push(format!("added: {}", tool.name)),
                Some(old)
                    if old.description != tool.description
                        || old.input_schema != tool.input_schema =>
                {
                    drift.push(format!("changed: {}", tool.name))
                }
                Some(_) => {}
            }
        }
        for old in &pinned.tools {
            if !tools.iter().any(|tool| tool.name == old.name) {
                drift.push(format!("removed: {}", old.name));
            }
        }
        if drift.is_empty() {
            println!("{upstream}: the pinned catalog matches");
            return Ok(());
        }
        for line in &drift {
            println!("{line}");
        }
        anyhow::bail!(
            "{upstream}: the pinned catalog has drifted; pin it again and review the difference"
        );
    }
    let pin = donat_metadata::upstreams::UpstreamPin {
        upstream: upstream.clone(),
        url: declared.url.clone(),
        pinned_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        protocol_version: initialized
            .get("protocolVersion")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string(),
        server: initialized.get("serverInfo").and_then(|info| {
            Some(donat_metadata::upstreams::PinnedServer {
                name: info.get("name")?.as_str()?.to_string(),
                version: info
                    .get("version")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
            })
        }),
        tools,
    };
    std::fs::create_dir_all(path.parent().expect("the pin has a directory"))?;
    let yaml = serde_yaml::to_string(&pin)?;
    std::fs::write(
        &path,
        format!(
            "# Written by `donat mcp pin --upstream {upstream}` — review it before committing.\n# A published tool is served with exactly this description and schema until\n# the file is written again.\n{yaml}"
        ),
    )?;
    println!("{}: pinned {} tool(s)", path.display(), pin.tools.len());
    Ok(())
}

fn main() -> anyhow::Result<()> {
    // A credential whose variable holds a secret reference is read from the
    // store first, before the runtime starts any thread and before anything
    // reads the environment (ADR operations/012).
    let references = resolve_secret_references()?;
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(references))
}

/// Replace every environment variable whose value is a secret reference with
/// the secret, or refuse to start naming each one that could not be read.
/// Returns the references read (variable → reference): what `serve` reads
/// again when `DONAT_SECRETS_REFRESH_SECONDS` asks (ADR operations/014).
fn resolve_secret_references() -> anyhow::Result<std::collections::BTreeMap<String, String>> {
    let vars = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
    let references = donat_server::secrets::references(vars);
    if references.is_empty() {
        return Ok(references);
    }
    let reader = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let resolved = reader.block_on(donat_server::secrets::resolve(
        &donat_server::secrets::ProcessEnvironment,
        &references,
    ));
    // The runtime that read them is gone, and with it every thread it ran.
    drop(reader);
    match resolved {
        Ok(secrets) => {
            for (name, value) in secrets {
                // SAFETY: no other thread exists yet — the reading runtime has
                // been dropped and the engine's has not been built — so nothing
                // can read the environment while it is written.
                unsafe { std::env::set_var(name, value) };
            }
            Ok(references)
        }
        Err(problems) => anyhow::bail!(
            "these secret references could not be read: {}",
            problems.join("; ")
        ),
    }
}

async fn run(secret_references: std::collections::BTreeMap<String, String>) -> anyhow::Result<()> {
    init_logging(std::env::var("DONAT_LOG_FORMAT").ok().as_deref());

    let mut args = Args::parse();
    // `config init` and `config show` read the database themselves; every
    // other command may be told to take its metadata from the current release.
    let _release_dir = if matches!(args.command, Some(Command::Config(_))) {
        None
    } else {
        materialize_config_source(&mut args).await?
    };
    // Serving from the database: the secrets the editors keep are held before
    // anything reads a credential or opens a source, so a database connected
    // through the configuration is reached from the first request.
    if let Some(editing) = &args.editing
        && let Ok(key) = donat_server::credentials::SealingKey::from_env()
    {
        let (opened, unopened) =
            donat_server::config_store::secret::open_all(&editing.database_url, &key).await?;
        for variable in unopened {
            tracing::error!(%variable, "a kept secret did not open under DONAT_CREDENTIAL_KEY; it is not used");
        }
        donat_server::config_store::secret::hold(opened);
    }
    let args = args;
    let serve = match &args.command {
        Some(Command::Serve(serve)) => Some(serve),
        _ => None,
    };

    // Deploy-time subcommands: do their job and exit (no server, no
    // request-path mutation surface).
    match &args.command {
        Some(Command::Migrate(m)) if m.check => {
            let (database_url, migrations_dir) =
                match resolve_migrate_selection(&args, m, |name| std::env::var(name))? {
                    DeploymentSelection::RefineryOnly {
                        database_url,
                        migrations_dir,
                    } => (database_url, Some(migrations_dir)),
                    DeploymentSelection::MetadataSource {
                        database_url,
                        migrations_dir,
                        ..
                    } => (database_url, migrations_dir),
                };
            let Some(migrations_dir) = migrations_dir else {
                anyhow::bail!("--check needs --migrations-dir: it checks migrations");
            };
            let plan = migrate::check_migrate(&database_url, &migrations_dir).await?;
            for (version, name) in &plan.pending {
                println!("would apply V{version}__{name}");
            }
            if plan.pending.is_empty() {
                println!("nothing to apply");
            }
            for problem in &plan.diverged {
                println!("refused: {problem}");
            }
            if !plan.diverged.is_empty() {
                std::process::exit(1);
            }
            return Ok(());
        }
        Some(Command::Migrate(m)) => {
            match resolve_migrate_selection(&args, m, |name| std::env::var(name))? {
                DeploymentSelection::RefineryOnly {
                    database_url,
                    migrations_dir,
                } => {
                    migrate::run_migrate(&database_url, &migrations_dir).await?;
                }
                DeploymentSelection::MetadataSource {
                    metadata_dir,
                    source_name,
                    database_url,
                    migrations_dir,
                } => {
                    if let Some(migrations_dir) = migrations_dir {
                        migrate::run_migrate(&database_url, &migrations_dir).await?;
                    }

                    // Metadata compilation happens after schema migrations but
                    // before metadata-owned DDL. A rejected candidate cannot
                    // partially change event/process deployment state.
                    let problems = validate::check_source_consistency(
                        &database_url,
                        &metadata_dir,
                        &source_name,
                    )
                    .await?;
                    require_consistent_metadata(&problems)?;

                    let deployment = validate::compile_source_process_deployment(
                        &database_url,
                        &metadata_dir,
                        &source_name,
                    )
                    .await?;
                    processes::reconcile(
                        &source_name,
                        &database_url,
                        &deployment.source_catalog,
                        &deployment.processes,
                    )
                    .await?;

                    let mut metadata = donat_metadata::load_metadata_dir(&metadata_dir)?;
                    metadata.sources.retain(|source| source.name == source_name);
                    events::reconcile(&database_url, &metadata).await?;
                    tracing::info!(
                        dir = %metadata_dir.display(),
                        source = %source_name,
                        "source metadata reconciled"
                    );
                }
            }
            return Ok(());
        }
        // The runner drives blocking Postgres and HTTP clients, which refuse
        // to run on a tokio worker thread; a plain thread has no runtime
        // context and behaves as it does in a test binary.
        Some(Command::Test(t)) => {
            let (app, run) = t.resolve()?;
            let metadata_dir = app.metadata.clone();
            let report = std::thread::spawn(move || donat_testkit::runner::run_all(&app, &run))
                .join()
                .map_err(|_| anyhow::anyhow!("the test runner panicked"))??;
            report.write(&mut std::io::stdout(), &metadata_dir)?;
            if let Some(path) = &t.junit {
                let mut file = std::fs::File::create(path)
                    .with_context(|| format!("creating {}", path.display()))?;
                report.write_junit(&mut file, &metadata_dir)?;
            }
            if report.cases.is_empty() {
                anyhow::bail!(
                    "no test case ran under {} (no `*_test.yaml`, or --filter matched none)",
                    metadata_dir.display()
                );
            }
            if report.failed() > 0 {
                std::process::exit(1);
            }
            return Ok(());
        }
        Some(Command::Validate(v)) => {
            let selected = resolve_validate_selection(&args, v, |name| std::env::var(name))?;
            let mut problems = validate::check_source_consistency(
                &selected.database_url,
                &selected.metadata_dir,
                &selected.source_name,
            )
            .await?;
            // What the metadata names in the environment, against the prefix
            // this deployment allows it (`DONAT_METADATA_ENV_PREFIX`); the
            // same walk `serve` refuses on. Embedded too: a host that gives
            // its metadata a prefix means it for every way it is served.
            problems.extend(metadata_env_problems(&selected.metadata_dir));
            // Whatever `serve` would refuse about how sessions are resolved,
            // through the call `serve` makes. Reported beside the metadata's
            // own problems, so one run names everything.
            if v.embedded
                && let Ok(metadata) = donat_metadata::load_metadata_dir(&selected.metadata_dir)
                && let Some(refusal) = donat_storage::embedded_refusal(&metadata)
            {
                problems.push(format!("storage configuration: {refusal}"));
            }
            if !v.embedded {
                problems.extend(serve_session_problems(&selected.metadata_dir));
                // Where `serve` would push metrics and spans, checked the
                // way `serve` reads it (ADR operations/013).
                problems.extend(
                    donat_server::otlp::problems(&donat_server::secrets::ProcessEnvironment)
                        .await
                        .into_iter()
                        .map(|problem| format!("serve would refuse to start: {problem}")),
                );
                // How often `serve` would read its secret references again
                // (ADR operations/014).
                if let Err(problem) = donat_server::secrets::refresh::interval_from_env() {
                    problems.push(format!("serve would refuse to start: {problem}"));
                }
            }
            // Advisories, not inconsistencies: printed, and the exit code is
            // the problems' alone.
            if let Ok(metadata) = donat_metadata::load_metadata_dir(&selected.metadata_dir) {
                // A trigger that starts a process whose request is made with
                // the account of the person who started it: no trigger is a
                // person, so every run would be refused (ADR
                // declarative-saas/102). `validate` says so; the engine and
                // `migrate` still accept it, and each run's `on_error` routes
                // the refusal.
                problems.extend(donat_metadata::invoke_targets_without_a_person(&metadata));
                let apis = parse_enabled_apis(args.enabled_apis.as_deref());
                for warning in
                    donat_server::mcp::supervised_write_routes(&metadata, apis.graphql, apis.rest)
                {
                    eprintln!("{warning}");
                }
                for warning in donat_server::notifications::advisories(&metadata) {
                    eprintln!("{warning}");
                }
            }
            require_consistent_metadata(&problems)?;
            return Ok(());
        }
        // Reads the compiled declarations and nothing else: no database, no
        // metadata directory, no network. It answers the same on a laptop with
        // no deployment as it does in production, which is the point of it.
        Some(Command::Help(h)) => {
            let format = match h.format.as_str() {
                "text" => donat_server::help::Format::Text,
                "markdown" | "md" => donat_server::help::Format::Markdown,
                other => anyhow::bail!("unknown --format `{other}`; use `text` or `markdown`"),
            };
            let topic = donat_server::help::Topic::parse(&h.topic)?;
            print!("{}", donat_server::help::render(&topic, format)?);
            return Ok(());
        }
        Some(Command::Codegen(c)) => {
            let dir = c
                .metadata_dir
                .clone()
                .or_else(|| args.metadata_dir.clone())
                .ok_or_else(|| anyhow::anyhow!("codegen needs --metadata-dir"))?;
            let database_url = resolve_global_database_url(&args, &|name| std::env::var(name))?
                .ok_or_else(|| anyhow::anyhow!("codegen needs --database-url"))?;
            codegen::run_codegen(&database_url, &dir, &c.out, &c.package).await?;
            return Ok(());
        }
        Some(Command::DumpCoreConfig(d)) => {
            let dir = d
                .metadata_dir
                .clone()
                .or_else(|| args.metadata_dir.clone())
                .ok_or_else(|| anyhow::anyhow!("dump-core-config needs --metadata-dir"))?;
            let database_url = resolve_global_database_url(&args, &|name| std::env::var(name))?
                .ok_or_else(|| anyhow::anyhow!("dump-core-config needs --database-url"))?;
            if d.check {
                codegen::check_core_config(&database_url, &dir, &d.out).await?;
            } else {
                codegen::dump_core_config(&database_url, &dir, &d.out).await?;
            }
            return Ok(());
        }
        Some(Command::Process(command)) => {
            let (instance_args, verify) = match command {
                ProcessCommand::Inspect(args) => (args, false),
                ProcessCommand::VerifyHistory(args) => (args, true),
            };
            let database_url = resolve_process_source_url(&args, instance_args)?;
            let history = processes::diagnostics::inspect(
                &database_url,
                &instance_args.source,
                instance_args.instance,
            )
            .await?;
            if !verify {
                println!("{}", serde_json::to_string_pretty(&history)?);
                return Ok(());
            }
            let findings = processes::diagnostics::verify(&history);
            if findings.is_empty() {
                println!(
                    "instance {} in source {} has a consistent history",
                    instance_args.instance, instance_args.source
                );
                return Ok(());
            }
            for finding in &findings {
                eprintln!("{}: {}", finding.code, finding.detail);
            }
            anyhow::bail!(
                "instance {} has {} history inconsistency(ies)",
                instance_args.instance,
                findings.len()
            );
        }
        Some(Command::Connector(command)) => {
            return run_connector_command(&args, command).await;
        }
        Some(Command::Tenancy(command)) => {
            return run_tenancy_command(&args, command).await;
        }
        Some(Command::Auth(command)) => {
            return run_auth_command(&args, command).await;
        }
        Some(Command::Config(command)) => {
            return run_config_command(&args, command).await;
        }
        Some(Command::Apply(apply)) => {
            return run_apply_command(&args, apply).await;
        }
        Some(Command::Memory(command)) => {
            return run_memory_command(&args, command).await;
        }
        Some(Command::Approvals(command)) => {
            return run_approvals_command(&args, command).await;
        }
        Some(Command::Notifications(command)) => {
            return run_notifications_command(&args, command).await;
        }
        Some(Command::Mcp(command)) => {
            return run_mcp_command(&args, command).await;
        }
        Some(Command::Introspect(introspect)) => {
            return run_introspect_command(&args, introspect).await;
        }
        _ => {}
    }

    let database_url = resolve_global_database_url(&args, &|name| std::env::var(name))?
        .ok_or_else(|| anyhow::anyhow!("--database-url or --metadata-database-url is required"))?;
    let port = serve.and_then(|s| s.server_port).unwrap_or(args.port);
    // CLI override (serve) wins over the global flag / env. `None` (truly
    // unset) => default all surfaces on.
    let enabled_apis = parse_enabled_apis(
        serve
            .and_then(|s| s.enabled_apis.clone())
            .or(args.enabled_apis)
            .as_deref(),
    );
    let stringify_numerics = serve.map(|s| s.stringify_numeric_types).unwrap_or(false);
    let allowlist_enabled = std::env::var("DONAT_GRAPHQL_ENABLE_ALLOWLIST")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    // How a request comes to carry a session. A configuration the engine
    // cannot honour stops the boot here, and `validate` refuses it through
    // this same call, so the deploy gate cannot pass what this would refuse.
    let sessions = donat_server::session_resolution::SessionResolution::from_env()?;
    // Where metrics and spans are pushed, if anywhere (ADR operations/013).
    // A malformed address or a header reference that cannot be read stops
    // the boot here, and `validate` refuses it through the same call.
    let mut otlp_refreshable = Vec::new();
    let otlp = donat_server::otlp::from_env(&donat_server::secrets::ProcessEnvironment)
        .await
        .map_err(|problems| {
            anyhow::anyhow!(
                "the OTLP exporter is misconfigured: {}",
                problems.join("; ")
            )
        })?
        .map(|config| {
            otlp_refreshable = config.refreshable_headers();
            donat_server::otlp::Exporter::new(&config).map(|exporter| {
                (
                    std::sync::Arc::new(exporter),
                    config.interval,
                    config.propagate,
                )
            })
        })
        .transpose()
        .map_err(anyhow::Error::msg)?;
    // Whether secret references are read again while serving, and how often
    // (ADR operations/014). `validate` refuses a bad value through this call.
    let secrets_refresh =
        donat_server::secrets::refresh::interval_from_env().map_err(anyhow::Error::msg)?;
    let infer_function_permissions = std::env::var("DONAT_GRAPHQL_INFER_FUNCTION_PERMISSIONS")
        .map(|v| !v.eq_ignore_ascii_case("false"))
        .unwrap_or(true);

    let mut metadata = match &args.metadata_dir {
        Some(dir) if dir.exists() => {
            let md = donat_metadata::load_metadata_dir(dir)?;
            // Refused here as the applier refuses a release and a serving
            // process refuses to swap or restart onto one.
            let refused: Vec<String> = donat_server::state::start_up_refusals(&md)
                .into_iter()
                // An unset address is said below, with the kept secrets held.
                .filter(|problem| !problem.contains("reads its address from"))
                .collect();
            if !refused.is_empty() {
                anyhow::bail!("{}", refused.join("\n"));
            }
            tracing::info!(dir = %dir.display(), "metadata loaded");
            md
        }
        _ => donat_metadata::Metadata {
            version: 3,
            permissions: Default::default(),
            limits: Default::default(),
            sources: vec![],
            inherited_roles: vec![],
            query_collections: vec![],
            allowlist: vec![],
            remote_schemas: vec![],
            actions: vec![],
            custom_types: Default::default(),
            cron_triggers: vec![],
            rest_endpoints: vec![],
            commands: vec![],
            rules: Default::default(),
            connectors: vec![],
            processes: vec![],
            mcp: Default::default(),
            storage: Default::default(),
            templates: vec![],
            media: Default::default(),
            ingest_schemas: vec![],
            recurrence: Default::default(),
            tenancy: None,
            iam: None,
            quotas: None,
            scim: None,
            notifications: None,
            cubes: Vec::new(),
            knowledge: Default::default(),
        },
    };

    // What the metadata names in the environment, against the prefix this
    // deployment allows it. A host serving declarations it did not write
    // sets `DONAT_METADATA_ENV_PREFIX`; a declaration that reaches past it
    // stops the boot here, naming the path, before anything is resolved.
    let mut outside_scope = donat_server::metadata_env::problems_from_env(&metadata);
    // And what it asks of its connection, against the ceiling the host set
    // (`DONAT_POOL_MAX_CONNECTIONS_CEILING`).
    outside_scope.extend(donat_server::pool_ceiling::problems_from_env(&metadata));
    if !outside_scope.is_empty() {
        anyhow::bail!("{}", outside_scope.join("\n"));
    }

    // What the metadata asks of a session that this configuration cannot
    // give: a tenant no token can carry, a role every unauthenticated request
    // runs as that may store, approve or read the journal.
    if let Some(problem) = sessions.refusal_for(&metadata) {
        anyhow::bail!("{problem}");
    }
    let donat_server::session_resolution::SessionResolution {
        auth,
        jwt,
        auth_hook,
        unauthorized_role,
    } = sessions;

    // A person connecting their own upstream account signs in to the engine
    // first, and comes back to the engine's own callback (ADR
    // api-surfaces/033).
    if let Some(problem) =
        donat_server::connect::boot_problem(&metadata, auth.as_ref().map(|auth| &auth.config))
    {
        anyhow::bail!("{problem}");
    }
    // Every notice links to the panel: somewhere has to say where it is.
    if let Some(problem) =
        donat_server::notifications::boot_problem(&metadata, auth.as_ref().map(|auth| &auth.config))
    {
        anyhow::bail!("{problem}");
    }

    // A release kept in the database never serves a connected source from the
    // deployment's own database for want of its address.
    if args.editing.is_some() {
        let unresolved = donat_server::state::unresolved_source_variables(&metadata);
        if !unresolved.is_empty() {
            anyhow::bail!("{}", unresolved.join("\n"));
        }
    }
    ensure_default_source(&mut metadata);

    // What the refresh loop would read to no effect: references the engine
    // consumed once, above or below, before it serves.
    let read_once =
        donat_server::secrets::refresh::read_once_at_start_up(&secret_references, &metadata);

    // Connector configuration is fully validated before this process opens a
    // listener. The immutable registry retains runtime credentials privately;
    // errors contain static metadata or variable names only, never values.
    let connectors = {
        let mut registry = connectors::ConnectorRegistry::build(&metadata)?;
        // The OAuth2 half resolves here too: the sealing key, the client
        // identity behind each declared instance, and the proof that every one
        // of them already holds a stored credential (spec 011 §7). A deployment
        // that declares `config.oauth2` and cannot use it must not serve.
        registry
            .attach_credentials(&metadata, &database_url)
            .await?;
        // And the OAuth2 credentials of `mcp.yaml`'s upstreams (spec 021 §3):
        // a deployment-held one must be stored before serving; one held per
        // person needs nobody to have connected yet.
        registry
            .attach_upstream_credentials(&metadata, &database_url)
            .await?;
        Arc::new(registry)
    };

    // File attachments resolve their backends and secrets here, before the
    // listener binds: a missing credential must stop the boot, not surface as
    // a failed upload later.
    let storage = Arc::new(donat_storage::StorageRegistry::build(&metadata)?);
    // A `local` backend's directory is checked here, where it is served from,
    // and not in `validate`, which runs where the volume may not be mounted.
    storage.check_directories()?;

    if let Some(jwt) = &jwt {
        jwt.spawn_refresher(reqwest::Client::new());
    }
    let state: SharedState = Arc::new(AppState {
        configuration: std::sync::RwLock::new(args.editing.clone()),
        rate_limiter: Default::default(),
        call_journal: Default::default(),
        engine: tokio::sync::RwLock::new(Arc::new(Engine::bootstrap_checked(metadata)?)),
        connectors,
        default_url: database_url,
        unauthorized_role,
        auth,
        stringify_numerics,
        infer_function_permissions,
        jwt,
        auth_hook,
        http: reqwest::Client::new(),
        allowlist_enabled,
        subscription_permits: Arc::new(tokio::sync::Semaphore::new(
            std::env::var("DONAT_GRAPHQL_MAX_ACTIVE_SUBSCRIPTIONS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(1_000),
        )),
        subscription_poll_permits: Arc::new(tokio::sync::Semaphore::new(
            std::env::var("DONAT_GRAPHQL_MAX_CONCURRENT_SUBSCRIPTION_POLLS")
                .ok()
                .and_then(|value| value.parse().ok())
                .filter(|value: &usize| *value > 0)
                .unwrap_or(16),
        )),
        storage,
        external_base_url: std::env::var("DONAT_EXTERNAL_URL")
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string(),
    });

    // The database may still be starting; retry the first sync.
    {
        let mut attempt = 0;
        loop {
            match state.sync_sources().await {
                Ok(()) => break,
                // Only a database that may still come up is waited for;
                // metadata it refused is said at once.
                Err(e) if attempt < 30 && donat_server::state::is_database_not_ready(&e) => {
                    attempt += 1;
                    tracing::warn!(attempt, error = %e, "database not ready, retrying");
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err(e) => anyhow::bail!("cannot initialize sources: {e}"),
            }
        }
    }
    {
        let engine = state.engine.read().await;
        tracing::info!(
            sources = engine.metadata.sources.len(),
            tables = engine
                .catalogs
                .values()
                .map(|catalog| catalog.tables.len())
                .sum::<usize>(),
            schema_compiled = engine.compiled.is_some(),
            "initialized"
        );
    }

    // Background delivery of cron (scheduled) triggers. No-op unless the
    // metadata declares any (then the `donat` catalog must exist — apply
    // `migrate` before serving).
    // Stopping happens in two phases (readiness first, then the listener), and
    // one tracker says when the background work has finished. Both are handed
    // to each loop rather than kept in `AppState`: only this function starts
    // them, and only this function waits.
    let shutdown = donat_server::shutdown::Shutdown::new();
    let workers = tokio_util::task::TaskTracker::new();
    donat_server::shutdown::on_signal(shutdown.clone(), donat_server::shutdown::readiness_delay());

    cron::spawn(state.clone(), shutdown.stopping.clone(), &workers);
    // Background delivery of table event triggers. The per-table Postgres
    // triggers that capture events are created by `migrate --metadata-dir`.
    events::spawn(state.clone(), shutdown.stopping.clone(), &workers);
    // Durable Process workers retain the exact Engine snapshot published by
    // sync_sources; polling only wakes source-local journal transactions.
    processes::spawn(state.clone(), shutdown.stopping.clone(), &workers).await?;
    // Reclaiming storage is the only file I/O the engine does outside a
    // request: a mutation stores an id, and the bytes it orphans are collected
    // here, on the deployment's own schedule.
    donat_server::files::spawn(state.clone(), shutdown.stopping.clone(), &workers);
    // Serving from the database: follow the current release, and swap to a
    // new one the applier makes current without a restart.
    donat_server::config_store::follow::spawn(state.clone(), shutdown.clone(), &workers);
    // What agents stored expires. Reads never serve an expired pair; this
    // removes it, and runs only where a role may store.
    donat_server::mcp::spawn_stored_query_sweep(state.clone(), shutdown.stopping.clone(), &workers)
        .await;
    // Calls that waited for a person expire after seven days and are kept
    // thirty days after a decision. Every statement already treats a lapsed
    // request as expired; this writes it down and removes the history, and
    // runs only where some tool declares `approval:`.
    donat_server::mcp::spawn_approval_sweep(state.clone(), shutdown.stopping.clone(), &workers)
        .await;
    // Every call is journalled where `journal:` declares it: the queue is
    // written on a timer and once more as the deployment stops, and calls
    // older than the declared days are removed.
    donat_server::journal::spawn(state.clone(), shutdown.stopping.clone(), &workers).await;
    donat_server::journal::spawn_sweep(state.clone(), shutdown.stopping.clone(), &workers).await;
    // Questions agents could not answer are kept the declared days.
    donat_server::mcp::spawn_unanswered_sweep(state.clone(), shutdown.stopping.clone(), &workers)
        .await;
    // What the deployment owes people is sent, and kept 30 days, where
    // `notifications.yaml` declares it.
    donat_server::notifications::spawn(state.clone(), shutdown.stopping.clone(), &workers).await;
    // Metrics and spans pushed to the deployment's collector, when it names
    // one: on a timer, and once more after the last request of a stop is
    // answered (`requests_answered`, cancelled by the drain below).
    let requests_answered = tokio_util::sync::CancellationToken::new();
    if let Some((exporter, interval, propagate)) = &otlp {
        tracing::info!(target: "donat::otlp", interval_seconds = interval.as_secs(), propagate = *propagate, "pushing metrics and spans over OTLP");
        // An outbound call made inside a traced request tells the callee its
        // client span (`traceparent`), unless the deployment said not to.
        if *propagate {
            donat_server::otlp::trace::enable_propagation();
        }
        donat_server::otlp::spawn(
            exporter.clone(),
            *interval,
            donat_server::shutdown::drain_grace(),
            shutdown.stopping.clone(),
            requests_answered.clone(),
            &workers,
        );
    }
    // Secret references read again on a timer, when the deployment asks
    // (ADR operations/014): a credential read where it is used takes the
    // value last read on its next use.
    if let Some(interval) = secrets_refresh {
        let mut references = secret_references.clone();
        for (variable, reference, value) in &otlp_refreshable {
            donat_server::secrets::refresh::store().seed(variable, value.clone());
            references.insert(variable.clone(), reference.clone());
        }
        if references.is_empty() {
            tracing::warn!(
                target: "donat::secrets",
                "{} is set but no variable is a secret reference: nothing is read again",
                donat_server::secrets::refresh::REFRESH_VARIABLE
            );
        } else {
            if interval.as_secs() < donat_server::secrets::refresh::RECOMMENDED_MINIMUM_SECONDS {
                tracing::warn!(
                    target: "donat::secrets",
                    interval_seconds = interval.as_secs(),
                    "secret references are read again more often than once a minute: every pass signs in to each store and reads every reference"
                );
            }
            if !read_once.is_empty() {
                tracing::info!(
                    target: "donat::secrets",
                    variables = %read_once.join(", "),
                    "these secret references are read once, at start-up: a change to them takes a restart"
                );
            }
            donat_server::secrets::refresh::spawn(
                references,
                read_once.into_iter().collect(),
                interval,
                shutdown.stopping.clone(),
                &workers,
            );
        }
    }
    workers.close();
    // Liveness/readiness/version are not data APIs — always mounted.
    let mut app = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", {
            let shutdown = shutdown.clone();
            get(move || readyz(shutdown.clone()))
        })
        .route("/v1/version", get(version))
        // Connector ingress is a provider-facing deployment surface, not one
        // of the optional GraphQL/REST/MCP data APIs. It remains signed and
        // declaration-bound even when all data APIs are disabled — and it does
        // durable database work, so it carries the deadline the data surfaces
        // carry rather than being the one unbounded way in.
        .merge(bounded_router(connector_webhook::router()));
    // Reporting a caller back to itself needs no login, and a browser needs
    // it whether or not this engine serves one.
    app = app.route("/auth/session", bounded(get(donat_server::auth::whoami)));
    // The login is not a data API: it is mounted whenever it is configured,
    // including on a deployment that serves no GraphQL at all, because a
    // browser has to be able to obtain a session before any surface will
    // answer it.
    if let Some(auth) = &state.auth {
        use donat_server::auth;
        app = app
            .route("/auth/providers", bounded(get(auth::providers)))
            .route(
                "/auth/logout",
                bounded(get(auth::logout).post(auth::logout_post)),
            )
            .route(
                "/auth/logout/everywhere",
                small(post(auth::logout_everywhere)),
            )
            .route("/auth/applications", bounded(get(auth::applications)))
            .route(
                "/auth/applications/{id}",
                bounded(axum::routing::delete(auth::end_application)),
            )
            // A person's access keys, for programs that act as them without
            // a browser. Only the person at their own browser manages them.
            .route(
                "/auth/keys",
                small(get(auth::keys::list_keys).post(auth::keys::create)),
            )
            .route(
                "/auth/keys/{id}",
                bounded(axum::routing::delete(auth::keys::revoke_key)),
            )
            .route(
                "/auth/keys/{id}/rotate",
                small(post(auth::keys::rotate_key)),
            );
        if auth.config.password.is_some() {
            app = app
                .route("/auth/login", small(post(auth::login)))
                .route("/auth/signup", small(post(auth::signup)))
                .route("/auth/recovery", small(post(auth::recovery)))
                .route(
                    "/auth/invitation/{id}",
                    small(get(auth::invitation).post(auth::accept_invitation)),
                )
                .route("/auth/password", small(post(auth::change_password)));
        }
        if auth.config.sso.is_some() {
            app = app
                .route("/sso/login", bounded(get(auth::sso::login)))
                .route("/sso/callback", bounded(get(auth::sso::callback)));
        }
        // The authorization server exists for clients of `/mcp`: it is how an
        // agent's client turns a `401` there into a session a person
        // approved. A deployment that serves no MCP has nobody to hand a
        // session to this way.
        if enabled_apis.mcp {
            use auth::oauth;
            app = app
                .route(
                    "/.well-known/oauth-protected-resource",
                    bounded(get(oauth::protected_resource)),
                )
                .route(
                    "/.well-known/oauth-protected-resource/mcp",
                    bounded(get(oauth::protected_resource)),
                )
                .route(
                    "/.well-known/oauth-authorization-server",
                    bounded(get(oauth::authorization_server)),
                )
                .route("/oauth/register", small(post(oauth::register)))
                .route(
                    "/oauth/authorize",
                    small(get(oauth::authorize).post(oauth::approve)),
                )
                .route("/oauth/client", bounded(get(oauth::describe)))
                .route("/oauth/token", small(post(oauth::token)))
                .route("/oauth/revoke", small(post(oauth::revoke)))
                // The device grant (RFC 8628): a client with no browser shows
                // the person a code to type into the panel's `/device` page.
                .route(
                    "/oauth/device_authorization",
                    small(post(auth::device::authorize)),
                )
                .route(
                    "/oauth/device",
                    small(get(auth::device::describe).post(auth::device::decide)),
                );
        }
    }
    // A person connecting their own account at a company MCP server (ADR
    // api-surfaces/033). Only where an upstream declares `connect: person`,
    // which the boot has already held to the engine's own login: elsewhere
    // these paths are a plain 404, and no route accepts a code.
    if state.auth.is_some()
        && donat_server::connect::declared(&state.engine_snapshot().await.metadata)
    {
        use donat_server::connect;
        app = app
            .route(
                "/connect/{upstream}",
                bounded(get(connect::ask)).merge(small(post(connect::start))),
            )
            .route(
                "/connect/{upstream}/callback",
                bounded(get(connect::callback)),
            )
            .route(
                "/connect/{upstream}/disconnect",
                small(post(connect::disconnect)),
            );
    }
    // Data APIs are mounted only when enabled (deploy-time flag); a disabled
    // surface's routes are simply absent => plain 404.
    // Every request-response surface carries a deadline; the websocket
    // upgrades deliberately do not, because a subscription is supposed to
    // outlive it. `bounded` is applied before `.get(..)` adds the upgrade, so
    // only the POST handler registered so far is wrapped — the composition
    // `request_deadline_bounds_only_registered_methods` locks that down.
    if enabled_apis.graphql {
        app = app
            .route("/v1/graphql", bounded(post(graphql)).get(ws::upgrade))
            .route(
                "/v1alpha1/graphql",
                bounded(post(graphql_legacy)).get(ws::upgrade),
            )
            .route("/v1/relay", bounded(post(relay)).get(ws::upgrade_relay))
            .route(
                "/v1beta1/relay",
                bounded(post(relay)).get(ws::upgrade_relay),
            );
    }
    if enabled_apis.rest {
        app = app.route("/api/rest/{*path}", bounded(any(rest::dispatch)));
    }
    // An identity provider's provisioning (ADR api-surfaces/032). Answered
    // only where `scim.yaml` is declared, and only to the role it names.
    app = app.route("/scim/v2/{*path}", bounded(any(scim::dispatch)));
    if enabled_apis.mcp {
        app = app.route(
            "/mcp",
            bounded(
                any(mcp::method_not_allowed)
                    .post(mcp::dispatch)
                    .get(mcp::get_not_allowed)
                    .delete(mcp::delete_not_allowed),
            )
            .layer(DefaultBodyLimit::max(mcp::MCP_MAX_REQUEST_BYTES)),
        );
    }
    // File attachments are a data-plane surface: the URLs these routes answer
    // are minted by GraphQL, so they follow the GraphQL flag.
    if enabled_apis.graphql
        && let Some(files) = donat_server::files::router(&state)
    {
        app = app.merge(files);
    }
    tracing::info!(
        graphql = enabled_apis.graphql,
        rest = enabled_apis.rest,
        mcp = enabled_apis.mcp,
        "enabled API surfaces"
    );
    // The UI, when a deployment names a directory for it. A fallback
    // rather than a route, so nothing above can be shadowed by it, and it
    // grants nothing — see `donat_server::panel`, which is also where the list
    // of paths that stay the engine's lives.
    if let Some(dir) = donat_server::panel::configured() {
        tracing::info!(target: "donat::panel", %dir, "serving the UI");
        app = donat_server::panel::serve(app, &dir);
    }

    // Outermost, so it also catches a panic raised inside the layers above,
    // and so every log line a request produces — including the panic — carries
    // the request's own span.
    //
    // The span a request is traced under sits between them: it sees the
    // route template (it runs after routing) and the 500 a panic became, and
    // records nothing unless the deployment pushes to a collector.
    let app = app
        .layer(tower_http::catch_panic::CatchPanicLayer::custom(
            panic_response,
        ))
        .layer(axum::middleware::from_fn(
            donat_server::otlp::trace::trace_request,
        ))
        .layer(axum::middleware::from_fn(with_request_id))
        .with_state(state.clone());

    // What the engine counts is served on a port of its own, for the
    // deployment's scraper and never beside the API: it stops listening when
    // the stop begins, like the API does.
    if let Some(metrics_port) =
        donat_server::telemetry::metrics_port().map_err(anyhow::Error::msg)?
    {
        let metrics_addr = SocketAddr::from(([0, 0, 0, 0], metrics_port));
        let metrics_listener = tokio::net::TcpListener::bind(metrics_addr).await?;
        tracing::info!(addr = %metrics_addr, "serving metrics");
        let stopping = shutdown.stopping.clone();
        workers.spawn(async move {
            let served = axum::serve(metrics_listener, donat_server::telemetry::router())
                .with_graceful_shutdown(async move { stopping.cancelled().await })
                .await;
            if let Err(error) = served {
                tracing::warn!(%error, "the metrics listener stopped");
            }
        });
    }

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    tracing::info!(%addr, "listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    // `with_connect_info` because the login needs the caller's address:
    // failed sign-ins are counted per peer as well as per account, or one
    // address could try every account in turn (see `donat_server::auth`).
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown({
        let stopping = shutdown.stopping.clone();
        async move { stopping.cancelled().await }
    });

    // Once the listener closes, the requests in flight and the background
    // workers (told at the same moment) share one grace period, then the
    // process leaves regardless — a drain that never ends is a deploy that
    // never finishes, and one bound is what an orchestrator can be sized to.
    let grace = donat_server::shutdown::drain_grace();
    // The calls those last requests made are written too, once the requests
    // are answered and beside the workers' wait, under the same deadline: the
    // journal's own loop flushed what it held when the stop began, and this is
    // what came after.
    let drained = donat_server::shutdown::drain(
        server.into_future(),
        &shutdown.stopping,
        grace,
        &workers,
        async {
            // The OTLP exporter sends its last batch now that the last
            // requests have their spans.
            requests_answered.cancel();
            donat_server::journal::flush_remaining(&state).await;
        },
    )
    .await?;
    if drained.requests && drained.workers && drained.after_requests {
        tracing::info!(target: "donat::shutdown", "drained");
    } else {
        tracing::warn!(
            target: "donat::shutdown",
            grace_seconds = grace.as_secs(),
            requests_answered = drained.requests,
            workers_finished = drained.workers,
            journal_flushed = drained.after_requests,
            "the drain did not finish within the grace period; exiting anyway"
        );
        // Returning would drop the runtime, which waits without a bound for
        // every blocking task still running (a SQLite or MySQL query, a
        // password hash). The grace is the bound an orchestrator was sized
        // to, so the process leaves now, as it said it would.
        std::process::exit(donat_server::shutdown::exit_code());
    }
    // Stopped to start again on a release (spec 022): said in the exit code,
    // so a supervisor that restarts only on failure starts it again too.
    if donat_server::shutdown::exit_code() != 0 {
        std::process::exit(donat_server::shutdown::exit_code());
    }
    Ok(())
}

/// Every connector-credential command needs the same two things: the metadata
/// directory that declares the instance, and the database of the source that
/// holds its credentials. Both are resolved exactly as `validate` resolves
/// them, so a deployment names its source once and every command agrees.
/// Derive the tenancy migration, or report the difference.
///
/// Both need the same two things `validate` needs — a metadata directory and a
/// database — and they are resolved the same way, so a deployment that can run
/// `validate` can run these without learning new arguments.
async fn run_tenancy_command(args: &Args, command: &TenancyCommand) -> anyhow::Result<()> {
    // The two that remove or read a tenant resolve the same selection and
    // then go their own way.
    match command {
        TenancyCommand::Export(export) => {
            let selected = resolve_validate_selection(
                args,
                &ValidateArgs {
                    metadata_dir: export.metadata_dir.clone(),
                    source: export.source.clone(),
                    embedded: false,
                },
                |name| std::env::var(name),
            )?;
            return donat_server::tenancy_cli::export(
                &selected.metadata_dir,
                &selected.database_url,
                &export.tenant,
                &export.out,
            )
            .await;
        }
        TenancyCommand::Erase(erase) => {
            let selected = resolve_validate_selection(
                args,
                &ValidateArgs {
                    metadata_dir: erase.metadata_dir.clone(),
                    source: erase.source.clone(),
                    embedded: false,
                },
                |name| std::env::var(name),
            )?;
            return donat_server::tenancy_cli::erase(
                &selected.metadata_dir,
                &selected.database_url,
                &erase.tenant,
                &erase.confirm,
            )
            .await;
        }
        _ => {}
    }

    let (metadata_dir, source, out, stamp, backfill) = match command {
        TenancyCommand::Plan(plan) => (
            plan.metadata_dir.clone(),
            plan.source.clone(),
            Some(plan.out.clone()),
            plan.stamp.clone(),
            plan.backfill.clone(),
        ),
        TenancyCommand::Check(check) => (
            check.metadata_dir.clone(),
            check.source.clone(),
            None,
            None,
            None,
        ),
        // Handled above; the match is exhaustive so a third command cannot be
        // added without deciding what it does here.
        TenancyCommand::Export(_) | TenancyCommand::Erase(_) => unreachable!(),
    };
    let selected = resolve_validate_selection(
        args,
        &ValidateArgs {
            metadata_dir,
            source,
            embedded: false,
        },
        |name| std::env::var(name),
    )?;

    match out {
        None => {
            donat_server::tenancy_cli::check(&selected.metadata_dir, &selected.database_url).await
        }
        Some(out) => {
            let stamp =
                stamp.unwrap_or_else(|| chrono::Utc::now().format("%Y%m%d%H%M%S").to_string());
            donat_server::tenancy_cli::plan(
                &selected.metadata_dir,
                &selected.database_url,
                &out,
                &stamp,
                backfill.as_deref(),
            )
            .await
        }
    }
}

async fn run_connector_command(args: &Args, command: &ConnectorCommand) -> anyhow::Result<()> {
    use donat_server::credentials::cli::{self, ConnectorTarget, HolderArgs};

    fn selection(
        args: &Args,
        metadata_dir: Option<&PathBuf>,
        source: &str,
    ) -> anyhow::Result<MetadataSourceSelection> {
        let metadata_dir = metadata_dir
            .cloned()
            .or_else(|| args.metadata_dir.clone())
            .ok_or_else(|| anyhow::anyhow!("connector credential commands need --metadata-dir"))?;
        resolve_metadata_source(args, metadata_dir, Some(source), &|name| {
            std::env::var(name)
        })
    }

    match command {
        ConnectorCommand::Authorize(authorize) => {
            let selected = selection(args, authorize.metadata_dir.as_ref(), &authorize.source)?;
            cli::authorize(
                &selected.database_url,
                &selected.metadata_dir,
                &ConnectorTarget {
                    source: selected.source_name,
                    instance: authorize.instance.clone(),
                    connector: authorize.connector.clone(),
                },
                authorize.subject.as_deref(),
                &HolderArgs {
                    holder: authorize.holder.clone(),
                    tenant: authorize.tenant.clone(),
                },
                authorize.listen,
            )
            .await
        }
        ConnectorCommand::Credentials(CredentialsCommand::List(list)) => {
            let selected = selection(args, list.metadata_dir.as_ref(), &list.source)?;
            cli::list(
                &selected.database_url,
                Some(selected.metadata_dir.as_path()),
                &selected.source_name,
            )
            .await
        }
        ConnectorCommand::Credentials(CredentialsCommand::Revoke(revoke)) => {
            let selected = selection(args, revoke.metadata_dir.as_ref(), &revoke.source)?;
            cli::revoke(
                &selected.database_url,
                &selected.metadata_dir,
                &ConnectorTarget {
                    source: selected.source_name,
                    instance: revoke.instance.clone(),
                    connector: revoke.connector.clone(),
                },
                revoke.subject.as_deref(),
                &HolderArgs {
                    holder: revoke.holder.clone(),
                    tenant: revoke.tenant.clone(),
                },
            )
            .await
        }
    }
}

/// List, forget or dump what agents stored.
///
/// Each needs what a connector-credential command needs — the metadata
/// directory that names the source, and that source's database — and they
/// are resolved the same way.
async fn run_memory_command(args: &Args, command: &MemoryCommand) -> anyhow::Result<()> {
    use donat_server::memory_cli::{self, Filter};

    let selection = |metadata_dir: Option<&PathBuf>, source: &str| {
        let metadata_dir = metadata_dir
            .cloned()
            .or_else(|| args.metadata_dir.clone())
            .ok_or_else(|| anyhow::anyhow!("memory commands need --metadata-dir"))?;
        resolve_metadata_source(args, metadata_dir, Some(source), &|name| {
            std::env::var(name)
        })
    };

    match command {
        MemoryCommand::List(list) => {
            let selected = selection(list.metadata_dir.as_ref(), &list.source)?;
            memory_cli::list(
                &selected.database_url,
                &selected.source_name,
                &Filter {
                    role: list.role.clone(),
                    subject: list.subject.clone(),
                    tenant: list.tenant.clone(),
                },
                list.limit,
                list.offset,
                list.include_superseded,
                list.with_arguments,
            )
            .await
        }
        MemoryCommand::Forget(forget) => {
            // What to forget is named one way or the other, before anything
            // is connected to.
            let named = usize::from(!forget.id.is_empty())
                + usize::from(forget.subject.is_some())
                + usize::from(forget.expired);
            match named {
                0 => anyhow::bail!(
                    "name what to forget: --id <uuid>, as often as needed, --subject <id> \
                     --confirm <id>, or --expired"
                ),
                1 => {}
                _ => anyhow::bail!(
                    "--id forgets pairs, --subject forgets a person and --expired forgets what \
                     expired: pass one of them"
                ),
            }
            let selected = selection(forget.metadata_dir.as_ref(), &forget.source)?;
            let unanswered = unanswered_target(args, &selected, forget.unanswered_days, &|name| {
                std::env::var(name)
            })?;
            if forget.expired {
                return memory_cli::forget_expired(
                    &selected.database_url,
                    &selected.source_name,
                    &unanswered,
                )
                .await;
            }
            match &forget.subject {
                Some(subject) => {
                    memory_cli::forget_subject(
                        &selected.database_url,
                        &selected.source_name,
                        subject,
                        forget.confirm.as_deref(),
                        &unanswered,
                    )
                    .await
                }
                None => {
                    memory_cli::forget_ids(
                        &selected.database_url,
                        &selected.source_name,
                        &forget.id,
                    )
                    .await
                }
            }
        }
        MemoryCommand::Dump(dump) => {
            let selected = selection(dump.metadata_dir.as_ref(), &dump.source)?;
            memory_cli::dump(
                &selected.database_url,
                &selected.source_name,
                &Filter {
                    role: dump.role.clone(),
                    subject: dump.subject.clone(),
                    tenant: dump.tenant.clone(),
                },
                &dump.out,
            )
            .await
        }
    }
}

/// Where `donat memory forget` finds the questions agents could not answer:
/// the source `context.unanswered` keeps them in when it is another database
/// than the one the command was pointed at, and the days they are kept.
fn unanswered_target(
    args: &Args,
    selected: &MetadataSourceSelection,
    days: Option<u32>,
    read_env: &impl Fn(&str) -> Result<String, std::env::VarError>,
) -> anyhow::Result<donat_server::memory_cli::UnansweredTarget> {
    use donat_metadata::unanswered;
    if days.is_some_and(|days| !(1..=unanswered::MAX_RETENTION_DAYS).contains(&days)) {
        anyhow::bail!(
            "--unanswered-days must be from 1 to {}",
            unanswered::MAX_RETENTION_DAYS
        );
    }
    let metadata = donat_metadata::load_metadata_dir(&selected.metadata_dir).map_err(|error| {
        anyhow::anyhow!(
            "loading metadata from {}: {error}",
            selected.metadata_dir.display()
        )
    })?;
    let declared = unanswered::declared(&metadata);
    let database_url = match unanswered::unanswered_source(&metadata) {
        Some(source) if source != selected.source_name => Some(
            resolve_metadata_source(args, selected.metadata_dir.clone(), Some(source), read_env)?
                .database_url,
        ),
        _ => None,
    };
    Ok(donat_server::memory_cli::UnansweredTarget {
        database_url,
        days: days
            .or(declared.map(|block| block.retention_days))
            .unwrap_or(unanswered::DEFAULT_RETENTION_DAYS),
    })
}

/// List or forget calls that waited for approval, resolved as the memory
/// commands are: the metadata directory names the source, and the source
/// names its database.
async fn run_approvals_command(args: &Args, command: &ApprovalsCommand) -> anyhow::Result<()> {
    use donat_server::approvals_cli::{self, Filter};

    let selection = |metadata_dir: Option<&PathBuf>, source: &str| {
        let metadata_dir = metadata_dir
            .cloned()
            .or_else(|| args.metadata_dir.clone())
            .ok_or_else(|| anyhow::anyhow!("approvals commands need --metadata-dir"))?;
        resolve_metadata_source(args, metadata_dir, Some(source), &|name| {
            std::env::var(name)
        })
    };

    match command {
        ApprovalsCommand::List(list) => {
            let selected = selection(list.metadata_dir.as_ref(), &list.source)?;
            approvals_cli::list(
                &selected.database_url,
                &selected.source_name,
                &Filter {
                    role: list.role.clone(),
                    subject: list.subject.clone(),
                    tenant: list.tenant.clone(),
                    status: list.status.clone(),
                },
                list.limit,
                list.offset,
                list.arguments,
            )
            .await
        }
        ApprovalsCommand::Forget(forget) => {
            // What to forget is named one way or the other, before anything
            // is connected to.
            match (forget.subject.is_some(), forget.expired) {
                (false, false) => anyhow::bail!(
                    "name what to forget: --subject <id> --confirm <id>, or --expired"
                ),
                (true, true) => anyhow::bail!(
                    "--subject forgets a person and --expired sweeps what expired: pass one of them"
                ),
                (false, true) if forget.tenant.is_some() => {
                    anyhow::bail!("--tenant narrows --subject; --expired sweeps every tenant")
                }
                _ => {}
            }
            let selected = selection(forget.metadata_dir.as_ref(), &forget.source)?;
            match &forget.subject {
                Some(subject) => {
                    approvals_cli::forget_subject(
                        &selected.database_url,
                        &selected.source_name,
                        subject,
                        forget.tenant.as_deref(),
                        forget.confirm.as_deref(),
                    )
                    .await
                }
                None => {
                    approvals_cli::forget_expired(&selected.database_url, &selected.source_name)
                        .await
                }
            }
        }
    }
}

/// Forget one person's notification bindings, resolved as the memory
/// commands are: the metadata directory names the source, and the source
/// names its database.
async fn run_notifications_command(
    args: &Args,
    command: &NotificationsCommand,
) -> anyhow::Result<()> {
    match command {
        NotificationsCommand::Forget(forget) => {
            let metadata_dir = forget
                .metadata_dir
                .clone()
                .or_else(|| args.metadata_dir.clone())
                .ok_or_else(|| anyhow::anyhow!("notifications commands need --metadata-dir"))?;
            let selected =
                resolve_metadata_source(args, metadata_dir, Some(&forget.source), &|name| {
                    std::env::var(name)
                })?;
            donat_server::notifications_cli::forget_subject(
                &selected.database_url,
                &selected.source_name,
                &forget.subject,
                forget.confirm.as_deref(),
            )
            .await
        }
    }
}

/// What the metadata names in the environment outside the prefix the
/// deployment allows it, and what it asks of its connection past the ceiling
/// the deployment set, in the words `serve` refuses with. Nothing without
/// `DONAT_METADATA_ENV_PREFIX` / `DONAT_POOL_MAX_CONNECTIONS_CEILING`; a
/// directory that does not load is already a consistency problem.
fn metadata_env_problems(metadata_dir: &Path) -> Vec<String> {
    let Ok(metadata) = donat_metadata::load_metadata_dir(metadata_dir) else {
        return Vec::new();
    };
    donat_server::metadata_env::problems_from_env(&metadata)
        .into_iter()
        .chain(donat_server::pool_ceiling::problems_from_env(&metadata))
        .map(|problem| format!("serve would refuse to start: {problem}"))
        .collect()
}

/// What `serve` would refuse at start-up about how sessions are resolved, as
/// validation problems.
///
/// The environment is read by the same call `serve` makes, so a deployment
/// that passes here does not fail there on a session key, a JWT
/// configuration, a key shared by two issuers, or having no way to resolve a
/// session at all. The metadata is read again only for the checks that need
/// both; a directory that does not load is already a consistency problem.
fn serve_session_problems(metadata_dir: &Path) -> Vec<String> {
    let prefix = "serve would refuse to start";
    match donat_server::session_resolution::SessionResolution::from_env() {
        Err(error) => vec![format!("{prefix}: {error}")],
        Ok(sessions) => {
            let Ok(metadata) = donat_metadata::load_metadata_dir(metadata_dir) else {
                return Vec::new();
            };
            sessions
                .refusal_for(&metadata)
                // A person connecting their own upstream account needs the
                // engine's own login and its own callback (ADR
                // api-surfaces/033); `serve` refuses without them.
                .or_else(|| {
                    donat_server::connect::boot_problem(
                        &metadata,
                        sessions.auth.as_ref().map(|auth| &auth.config),
                    )
                })
                .or_else(|| {
                    donat_server::notifications::boot_problem(
                        &metadata,
                        sessions.auth.as_ref().map(|auth| &auth.config),
                    )
                })
                .map(|problem| format!("{prefix}: {problem}"))
                .into_iter()
                .collect()
        }
    }
}

fn require_consistent_metadata(problems: &[String]) -> anyhow::Result<()> {
    if problems.is_empty() {
        tracing::info!("metadata is consistent");
        return Ok(());
    }
    for problem in problems {
        tracing::error!("inconsistency: {problem}");
    }
    anyhow::bail!(
        "metadata validation failed: {} inconsistency(ies)",
        problems.len()
    );
}

/// Whether this deployment wants its logs structured.
///
/// [[declarative-saas/decisions/002-durable-process-operational-contracts]]
/// gives the deployment the job of observing the internal journal, which means
/// the engine owes it something a collector can read. The default stays the
/// human format, because the default reader is a terminal.
fn wants_json_logs(raw: Option<&str>) -> bool {
    matches!(
        raw.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("json")
    )
}

fn init_logging(format: Option<&str>) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "donat=info".into());
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    if wants_json_logs(format) {
        // Span fields — the request id among them — become object fields
        // rather than a prefix a collector would have to parse back out.
        builder.json().with_current_span(true).init();
    } else {
        builder.init();
    }
}

/// The deadline every request-response surface carries, if any.
///
/// It is a backstop, not a latency budget: it sits above the per-source
/// statement timeout so a slow query surfaces as its own GraphQL error first,
/// and only a request that is stuck somewhere else hits this.
/// `DONAT_REQUEST_TIMEOUT_SECONDS=0` removes it.
const DEFAULT_REQUEST_TIMEOUT_SECONDS: u64 = 60;

fn parse_request_deadline(raw: Option<&str>) -> Option<std::time::Duration> {
    let seconds = match raw {
        Some(raw) => raw.trim().parse::<u64>().ok().filter(|value| *value > 0)?,
        None => DEFAULT_REQUEST_TIMEOUT_SECONDS,
    };
    Some(std::time::Duration::from_secs(seconds))
}

fn request_deadline() -> Option<std::time::Duration> {
    parse_request_deadline(
        std::env::var("DONAT_REQUEST_TIMEOUT_SECONDS")
            .ok()
            .as_deref(),
    )
}

/// The largest body a sign-in or authorization route reads.
///
/// What these routes take is an address and a password, a client's
/// registration, or a form with a code in it — a few hundred bytes. They are
/// also the routes anybody can reach before being anybody, so they do not
/// read megabytes on a stranger's say-so.
const SMALL_BODY: usize = 16 * 1024;

/// The request deadline, and a body no larger than a sign-in needs.
fn small<S>(router: axum::routing::MethodRouter<S>) -> axum::routing::MethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    bounded(router.layer(axum::extract::DefaultBodyLimit::max(SMALL_BODY)))
}

/// Wrap the methods registered so far in the request deadline.
///
/// Methods added to the returned router afterwards are deliberately left
/// unwrapped — that is how the websocket upgrades escape the deadline while
/// sharing a path with a bounded POST.
fn bounded<S>(router: axum::routing::MethodRouter<S>) -> axum::routing::MethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    match request_deadline() {
        Some(deadline) => router.layer(tower_http::timeout::TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            deadline,
        )),
        None => router,
    }
}

/// The same deadline, for a whole router rather than one path's methods.
///
/// Used where the surface has no websocket sibling to keep out of it.
fn bounded_router<S>(router: Router<S>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    match request_deadline() {
        Some(deadline) => router.layer(tower_http::timeout::TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            deadline,
        )),
        None => router,
    }
}

/// Give every request a name in the log, and hand the caller's own name back.
///
/// Without this, two concurrent requests interleave their log lines with
/// nothing to tell them apart, which is exactly the situation an operator is
/// in when something goes wrong. A caller that already labels its requests
/// gets that label echoed, so a report ("request abc123 failed") can be
/// traced. We do not invent a header for callers that did not ask for one:
/// the wire contract stays what the fixtures say it is.
async fn with_request_id(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use tracing::Instrument;

    let caller_id = request
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let span = tracing::info_span!(
        "request",
        method = %request.method(),
        path = %request.uri().path(),
        request_id = caller_id.as_deref().unwrap_or("-"),
    );

    let echo = caller_id.clone();
    let mut response = next.run(request).instrument(span).await;
    if let Some(id) = echo
        && let Ok(value) = axum::http::HeaderValue::from_str(&id)
    {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

/// Turn a panicking handler into a response.
///
/// Without this the connection is dropped and the caller sees a transport
/// error it cannot distinguish from a network fault. The panic itself is
/// already logged by the default hook; the payload never reaches the caller.
fn panic_response(panic: Box<dyn std::any::Any + Send + 'static>) -> axum::response::Response {
    let detail = panic
        .downcast_ref::<&'static str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string());
    tracing::error!(target: "donat::panic", detail, "a request handler panicked");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({
            "errors": [{
                "extensions": { "path": "$", "code": "unexpected" },
                "message": "internal server error",
            }]
        })),
    )
        .into_response()
}

async fn run_config_command(args: &Args, command: &ConfigCommand) -> anyhow::Result<()> {
    use donat_server::config_store;
    let database_url = resolve_global_database_url(args, &|name| std::env::var(name))?
        .ok_or_else(|| anyhow::anyhow!("--database-url or --metadata-database-url is required"))?;
    match command {
        ConfigCommand::Init(init) => {
            // The first release names its source `from_env: DONAT_DATABASE_URL`:
            // that must be the database the release is written to, or serving
            // from it would open another one, or none.
            if std::env::var("DONAT_DATABASE_URL").ok().as_deref() != Some(database_url.as_str()) {
                anyhow::bail!(
                    "config init writes a release whose source is DONAT_DATABASE_URL; set \
                     DONAT_DATABASE_URL to the database the release is written to"
                );
            }
            let documents = config_store::first_release(&init.editor, &init.source)?;
            match config_store::db::init(&database_url, &documents, &init.actor).await? {
                config_store::Initialized::Created(number) => {
                    println!("release {number} is current (created)");
                }
                config_store::Initialized::AlreadyCurrent(number) => {
                    // `init` names the first editor; it never changes one.
                    let current = config_store::current_release(&database_url)
                        .await?
                        .ok_or_else(|| anyhow::anyhow!(config_store::NO_CURRENT_RELEASE))?;
                    let editors = config_store::editors(&current.documents)?;
                    if !editors.iter().any(|editor| editor == &init.editor) {
                        anyhow::bail!(
                            "release {number} is already current and its editors are [{}], \
                             not `{}`: init names the first editor only, and changing editors \
                             is an edit to the configuration",
                            editors.join(", "),
                            init.editor
                        );
                    }
                    println!("release {number} is current (already current)");
                }
            }
            Ok(())
        }
        ConfigCommand::Import(import) => {
            let mut documents = config_store::read_dir(&import.metadata_dir)?;
            if documents
                .iter()
                .any(|document| document.path == "extends.yaml")
            {
                anyhow::bail!(
                    "{} has extends.yaml: a release kept in the database composes nothing \
                     outside itself — import the composed directory",
                    import.metadata_dir.display()
                );
            }
            if let Some(editor) = &import.editor {
                if !config_store::is_role_name(editor) {
                    anyhow::bail!("`{editor}` is not a role name");
                }
                let mut editors = config_store::editors(&documents)?;
                if !editors.contains(editor) {
                    editors.push(editor.clone());
                }
                let by_path = documents
                    .iter()
                    .map(|document| (document.path.clone(), document.content.clone()))
                    .collect();
                for edit in config_store::verbs::set_editors(&by_path, &editors)
                    .map_err(anyhow::Error::msg)?
                {
                    documents.retain(|document| document.path != edit.path);
                    documents.push(config_store::Document {
                        path: edit.path,
                        content: edit.after,
                    });
                }
            }
            // Checked as what is stored, not as the directory on disk: the set
            // without hidden files, with the editors added.
            if let Some(refusal) = config_store::draft::refusal_of_set(&documents) {
                anyhow::bail!(refusal);
            }
            {
                let stored = config_store::PrivateDir::new("donat-import")?;
                config_store::write_dir(stored.path(), &documents)?;
                donat_metadata::load_metadata_dir(stored.path()).map_err(|error| {
                    anyhow::anyhow!("{} does not load: {error}", import.metadata_dir.display())
                })?;
            }
            if config_store::editors(&documents)?.is_empty() {
                anyhow::bail!(
                    "{} names no editor in configuration.yaml: name one with --editor",
                    import.metadata_dir.display()
                );
            }
            match config_store::current_release(&database_url).await? {
                None => {
                    match config_store::db::init(&database_url, &documents, &import.actor).await? {
                        config_store::Initialized::Created(number) => {
                            println!(
                                "release {number} is current ({} documents)",
                                documents.len()
                            );
                        }
                        // Another run made the first release in between:
                        // nothing was imported, and saying otherwise lies.
                        config_store::Initialized::AlreadyCurrent(number) if import.first_only => {
                            println!(
                                "release {number} is current; nothing was brought in (--first-only)"
                            );
                        }
                        config_store::Initialized::AlreadyCurrent(number) => {
                            anyhow::bail!(
                                "release {number} became current while this ran; nothing was \
                                 imported — run import again to bring the directory into the draft"
                            );
                        }
                    }
                }
                Some(current) if import.first_only => {
                    println!(
                        "release {} is current; nothing was brought in (--first-only)",
                        current.number
                    );
                }
                Some(current) => {
                    let changed =
                        config_store::draft::replace(&database_url, &documents, &import.actor)
                            .await?;
                    println!(
                        "release {} is current; the draft is now {} ({changed} documents changed) — an editor publishes it",
                        current.number,
                        import.metadata_dir.display()
                    );
                }
            }
            Ok(())
        }
        ConfigCommand::DataChange(change) => {
            if config_store::data_change::forget_started(&database_url, &change.forget).await? {
                println!("{} is forgotten; publish again to run it", change.forget);
            } else {
                anyhow::bail!("{} is not a data change left started", change.forget);
            }
            Ok(())
        }
        ConfigCommand::Export(export) => {
            let current = config_store::current_release(&database_url)
                .await?
                .ok_or_else(|| anyhow::anyhow!(config_store::NO_CURRENT_RELEASE))?;
            // A new directory, or an empty one: never a mix of this release
            // and what was there, and never through a link.
            if let Ok(found) = std::fs::symlink_metadata(&export.out) {
                if found.file_type().is_symlink() || !found.is_dir() {
                    anyhow::bail!("{} is not a directory", export.out.display());
                }
                if std::fs::read_dir(&export.out)?.next().is_some() {
                    anyhow::bail!(
                        "{} is not empty; export writes into a new or empty directory",
                        export.out.display()
                    );
                }
            }
            config_store::write_dir(&export.out, &current.documents)?;
            println!(
                "release {} written to {} ({} documents)",
                current.number,
                export.out.display(),
                current.documents.len()
            );
            Ok(())
        }
        ConfigCommand::Show => {
            let current = config_store::current_release(&database_url)
                .await?
                .ok_or_else(|| anyhow::anyhow!(config_store::NO_CURRENT_RELEASE))?;
            let editors = config_store::editors(&current.documents)?;
            println!("release {}", current.number);
            println!("digest: {}", current.digest);
            println!("documents: {}", current.documents.len());
            println!(
                "editors: {}",
                if editors.is_empty() {
                    "none".to_string()
                } else {
                    editors.join(", ")
                }
            );
            Ok(())
        }
    }
}

async fn run_auth_command(args: &Args, command: &AuthCommand) -> anyhow::Result<()> {
    use donat_server::auth::cli;
    let database_url = resolve_global_database_url(args, &|name| std::env::var(name))?
        .ok_or_else(|| anyhow::anyhow!("--database-url or --metadata-database-url is required"))?;
    match command {
        AuthCommand::User(user) => {
            let user_id = cli::user(
                &database_url,
                &user.email,
                user.role.as_deref(),
                user.user_id.as_deref(),
                user.tenant.as_deref(),
            )
            .await?;
            println!("user: {user_id}");
            Ok(())
        }
        AuthCommand::Invite(invite) => {
            let public_url = std::env::var("DONAT_AUTH_PUBLIC_URL")
                .ok()
                .filter(|url| !url.trim().is_empty());
            let invited = cli::invite(
                &database_url,
                &invite.email,
                invite.role.as_deref(),
                invite.user_id.as_deref(),
                invite.tenant.as_deref(),
                public_url.as_deref(),
                invite.expires_in.as_deref(),
            )
            .await?;
            println!("user: {}", invited.user_id);
            match invited.link {
                Some(link) => println!("invitation: {link}"),
                // Without the public URL there is no link to print, only the
                // half of it that is the secret.
                None => println!(
                    "invitation: <DONAT_AUTH_PUBLIC_URL>/invitation/{}",
                    invited.invitation
                ),
            }
            Ok(())
        }
        AuthCommand::SetPassword(set) => {
            let mut password = String::new();
            std::io::stdin().read_line(&mut password)?;
            let password = password.trim_end_matches(['\n', '\r']);
            let user_id =
                cli::set_password(&database_url, &set.email, password, !set.no_change_required)
                    .await?;
            println!("user: {user_id}");
            Ok(())
        }
        AuthCommand::Key(key) => {
            // Signed with the key the serving engine verifies with, for the
            // issuer it is: the same settings, or a key nobody will accept.
            let config = donat_server::auth::AuthConfig::from_env()
                .map_err(|error| anyhow::anyhow!("{error}"))?
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "the login is off: set DONAT_AUTH_SESSION_KEY and DONAT_AUTH_PUBLIC_URL \
                         to the serving engine's values, so the key is one it accepts"
                    )
                })?;
            let metadata = match &args.metadata_dir {
                Some(dir) => Some(donat_metadata::load_metadata_dir(dir)?),
                None => None,
            };
            let tenancy_variable = metadata.as_ref().map(|metadata| {
                metadata
                    .tenancy
                    .as_ref()
                    .map(|tenancy| tenancy.variable_key())
            });
            let issued = cli::key(
                &database_url,
                &config,
                &key.email,
                &key.name,
                key.expires_in_days,
                tenancy_variable
                    .as_ref()
                    .map(|variable| variable.as_deref()),
                if key.replace {
                    cli::WhenNamed::Replace
                } else if key.if_missing {
                    cli::WhenNamed::Keep
                } else {
                    cli::WhenNamed::Refuse
                },
            )
            .await?;
            let Some(issued) = issued else {
                // On stderr: stdout carries a key or nothing, so a script that
                // captures it never mistakes this notice for one.
                eprintln!(
                    "`{}` already has a live key named `{}`; nothing issued",
                    key.email.trim(),
                    key.name.trim()
                );
                return Ok(());
            };
            println!("user: {}", issued.user_id);
            println!("key id: {}", issued.key_id);
            println!("expires at: {}", issued.expires_at);
            println!("key: {}", issued.key);
            Ok(())
        }
        AuthCommand::RevokeKey(revoke) => {
            let user_id = cli::revoke_key(&database_url, &revoke.email, &revoke.name).await?;
            println!("user: {user_id}");
            Ok(())
        }
        AuthCommand::Block(who) | AuthCommand::Unblock(who) => {
            let blocked = matches!(command, AuthCommand::Block(_));
            let user_id = cli::set_blocked(&database_url, &who.email, blocked).await?;
            println!("user: {user_id}");
            Ok(())
        }
        AuthCommand::Delete(delete) => {
            let user_id = cli::delete(&database_url, &delete.email, &delete.confirm).await?;
            println!("user: {user_id}");
            eprintln!(
                "deleted. What else the deployment keeps about this person is removed with \
                 `donat memory forget --source <source> --subject {user_id} --confirm {user_id}` and \
                 `donat approvals forget --source <source> --subject {user_id} --confirm {user_id}`"
            );
            Ok(())
        }
    }
}

/// Liveness: is this process alive at all.
///
/// Deliberately static, and deliberately not a database check. A liveness
/// probe that fails when the database is unreachable asks the orchestrator to
/// restart a process whose restart cannot help, turning one outage into a
/// crash loop across every replica.
async fn healthz() -> &'static str {
    "OK"
}

/// Readiness: does this process still want traffic.
///
/// It answers `503` from the moment a stop signal arrives, while the listener
/// is deliberately still open. That gap is the whole point — a balancer needs
/// to be told before it is true, or it routes into a socket that is already
/// refusing.
///
/// Like liveness, it does not probe the database. Readiness that follows a
/// transient database blip removes every replica at once, which is worse than
/// the blip; a source that is genuinely gone surfaces as an ordinary error on
/// the request that needed it.
async fn readyz(shutdown: donat_server::shutdown::Shutdown) -> impl IntoResponse {
    if shutdown.is_ready() {
        (StatusCode::OK, "READY")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "DRAINING")
    }
}

async fn version() -> Json<Value> {
    Json(json!({ "version": donat_server::version() }))
}

async fn graphql(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let started = donat_server::journal::CallStart::now();
    let session = match gql::resolve_data_session(&state, &headers).await {
        Ok(s) => s,
        Err((status, errors)) => return (status, Json(errors)),
    };
    let (status, response) = gql::execute_full(&state, &session, &body, false, &headers).await;
    donat_server::journal::record_graphql(
        &state, &session, &started, &headers, &body, status, &response,
    )
    .await;
    (status, Json(response))
}

/// /v1alpha1/graphql keeps the legacy behavior: auth failures are 400.
async fn graphql_legacy(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let started = donat_server::journal::CallStart::now();
    let session = match gql::resolve_data_session(&state, &headers).await {
        Ok(s) => s,
        Err((_, errors)) => return (StatusCode::BAD_REQUEST, Json(errors)),
    };
    let (status, response) = gql::execute(&state, &session, &body).await;
    donat_server::journal::record_graphql(
        &state, &session, &started, &headers, &body, status, &response,
    )
    .await;
    (status, Json(response))
}

async fn relay(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let started = donat_server::journal::CallStart::now();
    let session = match gql::resolve_data_session(&state, &headers).await {
        Ok(s) => s,
        Err((status, errors)) => return (status, Json(errors)),
    };
    let (status, response) = gql::execute_with(&state, &session, &body, true).await;
    donat_server::journal::record_graphql(
        &state, &session, &started, &headers, &body, status, &response,
    )
    .await;
    (status, Json(response))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        Args, DeploymentSelection, EnabledApis, MetadataSourceSelection, MigrateArgs, ValidateArgs,
        parse_enabled_apis, resolve_migrate_selection, resolve_validate_selection,
        unanswered_target,
    };

    static NEXT_METADATA_DIRECTORY: AtomicU64 = AtomicU64::new(0);

    /// Structured logs are opt-in and spelled one way. A deployment that mis-
    /// spells the value gets the human format rather than silence.
    #[test]
    fn json_logs_are_requested_explicitly() {
        use super::wants_json_logs;
        assert!(wants_json_logs(Some("json")));
        assert!(wants_json_logs(Some(" JSON ")));
        assert!(!wants_json_logs(None));
        assert!(!wants_json_logs(Some("text")));
        assert!(!wants_json_logs(Some("jsonl")));
    }

    /// A deadline by default, removable on purpose, never accidentally.
    #[test]
    fn request_deadline_is_configurable_and_defaults_on() {
        use super::{DEFAULT_REQUEST_TIMEOUT_SECONDS, parse_request_deadline};
        assert_eq!(
            parse_request_deadline(None),
            Some(std::time::Duration::from_secs(
                DEFAULT_REQUEST_TIMEOUT_SECONDS
            ))
        );
        assert_eq!(
            parse_request_deadline(Some(" 5 ")),
            Some(std::time::Duration::from_secs(5))
        );
        assert_eq!(parse_request_deadline(Some("0")), None);
        // A value nobody can read as a duration falls back to no deadline
        // rather than to a guess: the operator meant to say something.
        assert_eq!(parse_request_deadline(Some("later")), None);
    }

    /// The deadline must wrap the methods registered before `bounded`, and
    /// leave anything added after it alone. That is what lets a websocket
    /// upgrade share `/v1/graphql` with a bounded POST, so it is asserted
    /// rather than assumed.
    #[tokio::test]
    async fn request_deadline_bounds_only_registered_methods() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use axum::routing::post;
        use tower::ServiceExt;

        async fn never_answers() -> &'static str {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            "unreachable"
        }

        let app: axum::Router<()> = axum::Router::new().route(
            "/",
            super::bounded(post(never_answers).layer(
                tower_http::timeout::TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    std::time::Duration::from_millis(50),
                ),
            ))
            .get(never_answers),
        );

        let timed_out = app
            .clone()
            .oneshot(
                Request::post("/")
                    .body(Body::empty())
                    .expect("a POST request builds"),
            )
            .await
            .expect("the bounded route answers");
        assert_eq!(timed_out.status(), StatusCode::REQUEST_TIMEOUT);

        // The unbounded sibling is still running when the deadline would have
        // fired, which is exactly what a subscription needs.
        let upgrade = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            app.oneshot(
                Request::get("/")
                    .body(Body::empty())
                    .expect("a GET request builds"),
            ),
        )
        .await;
        assert!(
            upgrade.is_err(),
            "the method added after `bounded` must not inherit the deadline"
        );
    }

    /// A caller's own request label comes back; a caller that sent none gets
    /// no invented header, because the response shape is part of the contract
    /// the conformance fixtures pin down.
    #[tokio::test]
    async fn a_callers_request_id_is_echoed_and_never_invented() {
        use axum::body::Body;
        use axum::http::Request;
        use axum::routing::get;
        use tower::ServiceExt;

        let app: axum::Router<()> = axum::Router::new()
            .route("/", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn(super::with_request_id));

        let labelled = app
            .clone()
            .oneshot(
                Request::get("/")
                    .header("x-request-id", "abc123")
                    .body(Body::empty())
                    .expect("a labelled request builds"),
            )
            .await
            .expect("the request is answered");
        assert_eq!(
            labelled
                .headers()
                .get("x-request-id")
                .and_then(|value| value.to_str().ok()),
            Some("abc123")
        );

        let unlabelled = app
            .oneshot(
                Request::get("/")
                    .body(Body::empty())
                    .expect("an unlabelled request builds"),
            )
            .await
            .expect("the request is answered");
        assert!(
            unlabelled.headers().get("x-request-id").is_none(),
            "a header the caller did not send must not appear in the response"
        );
    }

    /// A panicking handler must become a response, not a dropped connection.
    #[tokio::test]
    async fn a_panicking_handler_answers_with_the_donat_error_shape() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use axum::routing::get;
        use tower::ServiceExt;

        async fn panics() -> &'static str {
            panic!("handler exploded");
        }

        let app: axum::Router<()> = axum::Router::new().route("/", get(panics)).layer(
            tower_http::catch_panic::CatchPanicLayer::custom(super::panic_response),
        );

        let response = app
            .oneshot(
                Request::get("/")
                    .body(Body::empty())
                    .expect("a GET request builds"),
            )
            .await
            .expect("the panic became a response");
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("the error body is readable");
        let body: serde_json::Value =
            serde_json::from_slice(&body).expect("the error body is JSON");
        assert_eq!(body["errors"][0]["extensions"]["code"], "unexpected");
        // The panic message is for the log, never for the caller.
        assert_eq!(body["errors"][0]["message"], "internal server error");
        assert!(!body.to_string().contains("handler exploded"));
    }

    /// `donat memory forget` finds unanswered questions in the source
    /// `context.unanswered` names, which may be another database than the one
    /// it was pointed at, and keeps them the declared days — or the days given.
    #[test]
    fn memory_forget_finds_the_unanswered_questions_where_the_block_keeps_them() {
        let metadata = TestMetadataDir::new(
            r#"
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url: postgres://default
  tables:
    - table: { schema: public, name: item }
      select_permissions:
        - role: staff
          permission: { columns: '*', filter: {} }
- name: questions
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: QUESTIONS_DATABASE_URL
  tables: []
"#,
        );
        let read_env = |name: &str| match name {
            "QUESTIONS_DATABASE_URL" => Ok("postgres://questions".to_owned()),
            _ => Err(std::env::VarError::NotPresent),
        };
        let selected = |source: &str| MetadataSourceSelection {
            metadata_dir: metadata.path().to_path_buf(),
            source_name: source.to_owned(),
            database_url: format!("postgres://{source}"),
        };
        let global = args(None, None, None);
        std::fs::write(
            metadata.path().join("mcp.yaml"),
            "context:\n  permissions: [staff]\n  unanswered:\n    roles: [staff]\n    retention_days: 30\n    source: questions\n",
        )
        .expect("write mcp.yaml");
        let target = unanswered_target(&global, &selected("default"), None, &read_env)
            .expect("the target resolves");
        assert_eq!(target.database_url.as_deref(), Some("postgres://questions"));
        assert_eq!(target.days, 30);
        // Pointed at the database the block names, nothing else to connect to.
        let target = unanswered_target(&global, &selected("questions"), Some(5), &read_env)
            .expect("the target resolves");
        assert_eq!(target.database_url, None);
        assert_eq!(target.days, 5);
        assert!(unanswered_target(&global, &selected("default"), Some(0), &read_env).is_err());

        // Once the block is gone, no sweep runs: the questions are in the
        // database pointed at, kept the engine's default days.
        std::fs::write(metadata.path().join("mcp.yaml"), "tools: []\n").expect("write mcp.yaml");
        let target = unanswered_target(&global, &selected("default"), None, &read_env)
            .expect("the target resolves");
        assert_eq!(target.database_url, None);
        assert_eq!(target.days, 90);
    }

    struct TestMetadataDir {
        path: PathBuf,
    }

    impl TestMetadataDir {
        fn new(sources: &str) -> Self {
            let sequence = NEXT_METADATA_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "donat-source-selection-{}-{sequence}",
                std::process::id()
            ));
            std::fs::create_dir_all(path.join("databases"))
                .expect("test metadata directory should be created");
            std::fs::write(path.join("version.yaml"), "version: 3\n")
                .expect("test metadata version should be written");
            std::fs::write(path.join("databases/databases.yaml"), sources)
                .expect("test source metadata should be written");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestMetadataDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn args(
        metadata_dir: Option<PathBuf>,
        database_url: Option<&str>,
        metadata_database_url: Option<&str>,
    ) -> Args {
        Args {
            metadata_dir,
            config_source: super::ConfigSource::Dir,
            editing: None,
            database_url: database_url.map(str::to_owned),
            metadata_database_url: metadata_database_url.map(str::to_owned),
            port: 8080,
            enabled_apis: None,
            command: None,
        }
    }

    fn migrate_args(metadata_dir: Option<PathBuf>, source: Option<&str>) -> MigrateArgs {
        MigrateArgs {
            migrations_dir: PathBuf::from("schema-migrations"),
            metadata_dir,
            source: source.map(str::to_owned),
            schema_only: false,
            check: false,
        }
    }

    fn validate_args(metadata_dir: Option<PathBuf>, source: Option<&str>) -> ValidateArgs {
        ValidateArgs {
            metadata_dir,
            source: source.map(str::to_owned),
            embedded: false,
        }
    }

    fn expect_refinery_url(selection: DeploymentSelection, expected_url: &str) {
        match selection {
            DeploymentSelection::RefineryOnly {
                database_url,
                migrations_dir,
            } => {
                assert_eq!(database_url, expected_url);
                assert_eq!(migrations_dir, PathBuf::from("schema-migrations"));
            }
            DeploymentSelection::MetadataSource { .. } => {
                panic!("expected refinery-only deployment selection")
            }
        }
    }

    fn expect_metadata_source(
        selection: MetadataSourceSelection,
        expected_dir: &Path,
        expected_source: &str,
        expected_url: &str,
    ) {
        assert_eq!(selection.metadata_dir, expected_dir);
        assert_eq!(selection.source_name, expected_source);
        assert_eq!(selection.database_url, expected_url);
    }

    fn apis(graphql: bool, rest: bool, mcp: bool) -> EnabledApis {
        EnabledApis { graphql, rest, mcp }
    }

    #[test]
    fn absent_enables_all() {
        assert_eq!(parse_enabled_apis(None), apis(true, true, true));
    }

    #[test]
    fn single_token_enables_only_that() {
        assert_eq!(
            parse_enabled_apis(Some("graphql")),
            apis(true, false, false)
        );
    }

    #[test]
    fn two_tokens() {
        assert_eq!(
            parse_enabled_apis(Some("graphql,rest")),
            apis(true, true, false)
        );
    }

    #[test]
    fn case_and_space_tolerant() {
        assert_eq!(
            parse_enabled_apis(Some("GraphQL , MCP")),
            apis(true, false, true)
        );
    }

    #[test]
    fn unknown_token_ignored() {
        assert_eq!(
            parse_enabled_apis(Some("graphql,bogus")),
            apis(true, false, false)
        );
    }

    #[test]
    fn empty_enables_none() {
        assert_eq!(parse_enabled_apis(Some("")), apis(false, false, false));
    }

    #[test]
    fn source_selection_refinery_only_url_precedence_is_stable() {
        let cli = migrate_args(None, None);

        let selection = resolve_migrate_selection(
            &args(
                None,
                Some("postgres://explicit"),
                Some("postgres://metadata-alias"),
            ),
            &cli,
            |name| match name {
                "DONAT_DATABASE_URL" => Ok("postgres://donat-env".to_owned()),
                "DONAT_GRAPHQL_DATABASE_URL" => Ok("postgres://graphql-env".to_owned()),
                _ => Err(std::env::VarError::NotPresent),
            },
        )
        .expect("explicit database URL should resolve");
        expect_refinery_url(selection, "postgres://explicit");

        let selection = resolve_migrate_selection(
            &args(None, None, Some("postgres://metadata-alias")),
            &cli,
            |name| match name {
                "DONAT_DATABASE_URL" => Ok("postgres://donat-env".to_owned()),
                "DONAT_GRAPHQL_DATABASE_URL" => Ok("postgres://graphql-env".to_owned()),
                _ => Err(std::env::VarError::NotPresent),
            },
        )
        .expect("metadata database URL alias should resolve");
        expect_refinery_url(selection, "postgres://metadata-alias");

        let selection =
            resolve_migrate_selection(&args(None, None, None), &cli, |name| match name {
                "DONAT_DATABASE_URL" => Ok("postgres://donat-env".to_owned()),
                "DONAT_GRAPHQL_DATABASE_URL" => Ok("postgres://graphql-env".to_owned()),
                _ => Err(std::env::VarError::NotPresent),
            })
            .expect("DONAT_DATABASE_URL should resolve");
        expect_refinery_url(selection, "postgres://donat-env");

        let selection =
            resolve_migrate_selection(&args(None, None, None), &cli, |name| match name {
                "DONAT_GRAPHQL_DATABASE_URL" => Ok("postgres://graphql-env".to_owned()),
                _ => Err(std::env::VarError::NotPresent),
            })
            .expect("legacy GraphQL database URL alias should resolve");
        expect_refinery_url(selection, "postgres://graphql-env");
    }

    #[test]
    fn source_selection_refinery_only_requires_a_database_url() {
        let error =
            resolve_migrate_selection(&args(None, None, None), &migrate_args(None, None), |_| {
                Err(std::env::VarError::NotPresent)
            })
            .expect_err("refinery-only migration without a URL must fail");

        assert!(
            error
                .to_string()
                .contains("--database-url or --metadata-database-url is required"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn source_selection_refinery_only_rejects_source_without_loading_metadata() {
        let error = resolve_migrate_selection(
            &args(None, Some("postgres://explicit"), None),
            &migrate_args(None, Some("primary")),
            |_| panic!("refinery-only migration with an explicit URL must not read environment"),
        )
        .expect_err("--source without metadata must fail");

        assert!(
            error
                .to_string()
                .contains("--source requires --metadata-dir"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn source_selection_validate_requires_metadata() {
        let error = resolve_validate_selection(
            &args(None, Some("postgres://fallback"), None),
            &validate_args(None, None),
            |_| panic!("validation without metadata must not read environment"),
        )
        .expect_err("validation without metadata must fail");

        assert!(
            error.to_string().contains("validate needs --metadata-dir"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn source_selection_explicit_postgres_source_uses_its_literal_url() {
        let metadata = TestMetadataDir::new(
            r#"
- name: primary
  kind: postgres
  configuration:
    connection_info:
      database_url: postgres://primary
  tables: []
- name: secondary
  kind: postgres
  configuration:
    connection_info:
      database_url: postgres://secondary
  tables: []
"#,
        );
        let global = args(
            None,
            Some("postgres://must-not-win"),
            Some("postgres://must-not-win-either"),
        );
        let cli = validate_args(Some(metadata.path().to_path_buf()), Some("secondary"));

        let selection = resolve_validate_selection(&global, &cli, |_| {
            panic!("a literal source URL must not read environment")
        })
        .expect("explicit Postgres source should resolve");

        expect_metadata_source(
            selection,
            metadata.path(),
            "secondary",
            "postgres://secondary",
        );
    }

    /// `--schema-only` sends the SQL migrations to the named source's own
    /// database and asks for nothing else; without it the same arguments
    /// still deploy that source's metadata, as they always have.
    #[test]
    fn schema_only_migrates_the_named_source_and_nothing_else() {
        let metadata = TestMetadataDir::new(
            r#"
- name: primary
  kind: postgres
  configuration:
    connection_info:
      database_url: postgres://primary
  tables: []
- name: billing
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: BILLING_DATABASE_URL
  tables: []
"#,
        );
        let global = args(None, Some("postgres://must-not-win"), None);
        let read_env = |name: &str| match name {
            "BILLING_DATABASE_URL" => Ok("postgres://billing".to_owned()),
            _ => Err(std::env::VarError::NotPresent),
        };
        let mut cli = migrate_args(Some(metadata.path().to_path_buf()), Some("billing"));
        cli.schema_only = true;
        let selection =
            resolve_migrate_selection(&global, &cli, read_env).expect("the source resolves");
        expect_refinery_url(selection, "postgres://billing");

        cli.schema_only = false;
        let selection =
            resolve_migrate_selection(&global, &cli, read_env).expect("the source resolves");
        assert_eq!(
            selection,
            DeploymentSelection::MetadataSource {
                metadata_dir: metadata.path().to_path_buf(),
                source_name: "billing".to_owned(),
                database_url: "postgres://billing".to_owned(),
                migrations_dir: Some(PathBuf::from("schema-migrations")),
            }
        );

        // A source whose variable is unset is refused, never migrated into
        // the default database instead.
        let mut cli = migrate_args(Some(metadata.path().to_path_buf()), Some("billing"));
        cli.schema_only = true;
        let error =
            resolve_migrate_selection(&global, &cli, |_| Err(std::env::VarError::NotPresent))
                .expect_err("an unset source URL must not fall back");
        assert!(
            error.to_string().contains("BILLING_DATABASE_URL"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn source_selection_omission_accepts_one_unambiguous_postgres_source() {
        let metadata = TestMetadataDir::new(
            r#"
- name: local-cache
  kind: sqlite
  configuration: {}
  tables: []
- name: primary
  kind: postgres
  configuration:
    connection_info:
      database_url: postgres://primary
  tables: []
"#,
        );

        let selection = resolve_validate_selection(
            &args(Some(metadata.path().to_path_buf()), None, None),
            &validate_args(None, None),
            |_| panic!("a literal source URL must not read environment"),
        )
        .expect("one Postgres source should be selected when --source is omitted");

        expect_metadata_source(selection, metadata.path(), "primary", "postgres://primary");
    }

    #[test]
    fn source_selection_omission_rejects_zero_or_multiple_postgres_sources() {
        let no_postgres = TestMetadataDir::new(
            r#"
- name: local-cache
  kind: sqlite
  configuration: {}
  tables: []
"#,
        );
        let error = resolve_validate_selection(
            &args(None, None, None),
            &validate_args(Some(no_postgres.path().to_path_buf()), None),
            |_| panic!("ambiguous source selection must fail before reading environment"),
        )
        .expect_err("zero Postgres sources must fail");
        assert!(
            error
                .to_string()
                .contains("metadata contains no Postgres source"),
            "unexpected error: {error:#}"
        );

        let two_postgres = TestMetadataDir::new(
            r#"
- name: primary
  kind: postgres
  configuration: {}
  tables: []
- name: secondary
  kind: postgres
  configuration: {}
  tables: []
"#,
        );
        let error = resolve_validate_selection(
            &args(None, None, None),
            &validate_args(Some(two_postgres.path().to_path_buf()), None),
            |_| panic!("ambiguous source selection must fail before reading environment"),
        )
        .expect_err("multiple Postgres sources must fail");
        assert!(
            error
                .to_string()
                .contains("metadata contains multiple Postgres sources"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn source_selection_rejects_unknown_or_non_postgres_explicit_source() {
        let metadata = TestMetadataDir::new(
            r#"
- name: primary
  kind: postgres
  configuration:
    connection_info:
      database_url: postgres://primary
  tables: []
- name: local-cache
  kind: sqlite
  configuration: {}
  tables: []
"#,
        );

        let error = resolve_validate_selection(
            &args(None, None, None),
            &validate_args(Some(metadata.path().to_path_buf()), Some("missing")),
            |_| panic!("unknown source must fail before reading environment"),
        )
        .expect_err("unknown source must fail");
        assert!(
            error.to_string().contains("source `missing` was not found"),
            "unexpected error: {error:#}"
        );

        let error = resolve_validate_selection(
            &args(None, None, None),
            &validate_args(Some(metadata.path().to_path_buf()), Some("local-cache")),
            |_| panic!("non-Postgres source must fail before reading environment"),
        )
        .expect_err("non-Postgres source must fail");
        assert!(
            error
                .to_string()
                .contains("source `local-cache` is not Postgres"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn source_selection_resolves_selected_source_from_env() {
        let metadata = TestMetadataDir::new(
            r#"
- name: primary
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: PRIMARY_DATABASE_URL
  tables: []
"#,
        );

        let selection = resolve_validate_selection(
            &args(None, Some("postgres://fallback"), None),
            &validate_args(Some(metadata.path().to_path_buf()), None),
            |name| match name {
                "PRIMARY_DATABASE_URL" => Ok("postgres://from-source-env".to_owned()),
                other => panic!("unexpected environment read: {other}"),
            },
        )
        .expect("source from_env URL should resolve");

        expect_metadata_source(
            selection,
            metadata.path(),
            "primary",
            "postgres://from-source-env",
        );
    }

    #[test]
    fn source_selection_missing_source_env_fails_closed_without_global_fallback() {
        let metadata = TestMetadataDir::new(
            r#"
- name: primary
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: PRIMARY_DATABASE_URL
  tables: []
"#,
        );

        let error = resolve_validate_selection(
            &args(None, Some("postgres://must-not-fallback"), None),
            &validate_args(Some(metadata.path().to_path_buf()), None),
            |name| {
                assert_eq!(name, "PRIMARY_DATABASE_URL");
                Err(std::env::VarError::NotPresent)
            },
        )
        .expect_err("a missing source environment variable must fail closed");

        assert!(
            error.to_string().contains("PRIMARY_DATABASE_URL"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn source_selection_global_url_is_fallback_only_when_source_url_is_absent() {
        let metadata = TestMetadataDir::new(
            r#"
- name: primary
  kind: postgres
  configuration: {}
  tables: []
"#,
        );
        let migrate = migrate_args(Some(metadata.path().to_path_buf()), Some("primary"));

        let selection = resolve_migrate_selection(
            &args(None, Some("postgres://fallback"), None),
            &migrate,
            |_| panic!("explicit global fallback must not read environment"),
        )
        .expect("source without a connection URL should use the documented fallback");

        match selection {
            DeploymentSelection::MetadataSource {
                metadata_dir,
                source_name,
                database_url,
                migrations_dir,
            } => {
                assert_eq!(metadata_dir, metadata.path());
                assert_eq!(source_name, "primary");
                assert_eq!(database_url, "postgres://fallback");
                assert_eq!(migrations_dir, Some(PathBuf::from("schema-migrations")));
            }
            DeploymentSelection::RefineryOnly { .. } => {
                panic!("expected metadata-aware deployment selection")
            }
        }
    }
}
