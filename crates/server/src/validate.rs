//! Read-only deploy-time metadata validation.
//!
//! Validation always introspects one real database. The selected-source entry
//! point never reuses that catalog for another metadata source; this is the
//! same source boundary used by Process reconciliation.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use donat_metadata::{Metadata, SourceKind};
use donat_schema::{
    CompiledCommandCatalog, PlanError, compile_command_source_catalog, finalize_command_effects,
    validate_command_source_catalog,
};

use crate::connectors::ConnectorRegistry;
use crate::processes::{
    CompiledProcessCatalog, CompiledSourceProcessCatalog, build_process_effect_contract_catalog,
    compile_process_source_catalog,
};

/// The credentials `serve` will resolve at boot, checked here instead.
///
/// `validate` is the documented gate between `migrate` and serving, so a
/// deployment that passes it expects to start. Without this it could pass on
/// metadata that is perfectly consistent with the database and still fail
/// seconds later on an environment variable nobody set — the single most
/// common deploy mistake, found in the one place least able to report it well.
///
/// Only the registries that *resolve* secrets are built. Neither reaches the
/// network: this answers "is the deployment configured", not "is the provider
/// up", which is not a question a deploy-time gate should block on.
fn missing_deployment_secrets(metadata: &Metadata) -> Vec<String> {
    let mut problems = Vec::new();
    if let Err(error) = ConnectorRegistry::build(metadata) {
        problems.push(format!("connector configuration: {error}"));
    }
    if let Err(error) = donat_storage::StorageRegistry::build(metadata) {
        problems.push(format!("storage configuration: {error}"));
    }
    problems
}

pub struct SourceProcessDeployment {
    pub source_catalog: donat_catalog::Catalog,
    pub processes: CompiledSourceProcessCatalog,
}

/// Preserve the pre-source-selection validation API for existing callers.
///
/// This mode is appropriate only when the caller already knows that all
/// Postgres metadata refers to the supplied database (the historic harness
/// uses one source). New deployment code must use
/// [`check_source_consistency`].
pub async fn check_consistency(database_url: &str, metadata_dir: &Path) -> Result<Vec<String>> {
    check_consistency_inner(database_url, metadata_dir, None).await
}

/// Validate exactly one selected Postgres source against its own database.
pub async fn check_source_consistency(
    database_url: &str,
    metadata_dir: &Path,
    source_name: &str,
) -> Result<Vec<String>> {
    check_consistency_inner(database_url, metadata_dir, Some(source_name)).await
}

/// Rebuild the already validated source-local Process candidate for
/// deployment reconciliation. The returned catalog was introspected from the
/// selected database and is never reused for another metadata source.
pub async fn compile_source_process_deployment(
    database_url: &str,
    metadata_dir: &Path,
    source_name: &str,
) -> anyhow::Result<SourceProcessDeployment> {
    let metadata = donat_metadata::load_metadata_dir(metadata_dir)
        .with_context(|| format!("loading metadata from {}", metadata_dir.display()))?;
    let selected_metadata = select_metadata(&metadata, Some(source_name))?;
    let rules = crate::state::compile_rule_catalog(&metadata)
        .map_err(|error| anyhow::anyhow!("{}: {}", error.path, error.message))?;
    let connectors = ConnectorRegistry::build(&selected_metadata)?;
    let (client, connection) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to selected source for Process deployment")?;
    let connection = tokio::spawn(connection);
    let source_catalog = donat_catalog::introspect(&client)
        .await
        .context("introspecting selected source for Process deployment")?;
    connection.abort();
    let commands =
        compile_command_source_catalog(&metadata, source_name, &source_catalog, &rules, true)
            .map_err(|error| anyhow::anyhow!("{}: {}", error.path, error.message))?;
    let processes =
        compile_process_source_catalog(&metadata, source_name, &commands, &rules, &connectors)
            .map_err(|error| anyhow::anyhow!("{}: {}", error.path, error.message))?;
    Ok(SourceProcessDeployment {
        source_catalog,
        processes,
    })
}

async fn check_consistency_inner(
    database_url: &str,
    metadata_dir: &Path,
    selected_source: Option<&str>,
) -> Result<Vec<String>> {
    let metadata = donat_metadata::load_metadata_dir(metadata_dir)
        .with_context(|| format!("loading metadata from {}", metadata_dir.display()))?;
    let validation_metadata = select_metadata(&metadata, selected_source)?;

    // Connector shape errors are independent of a database and therefore
    // fail before any connection attempt.
    let mut problems = crate::state::validate_connector_metadata(&validation_metadata)
        .into_iter()
        .map(|error| error.to_string())
        .collect::<Vec<_>>();
    problems.extend(missing_deployment_secrets(&validation_metadata));
    if !problems.is_empty() {
        return Ok(problems);
    }

    let rule_catalog = match crate::state::compile_rule_catalog(&metadata) {
        Ok(catalog) => Some(catalog),
        Err(error) => {
            push_plan_error(&mut problems, error);
            None
        }
    };

    let (client, connection) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to database for validate")?;
    let connection = tokio::spawn(connection);
    let catalog = donat_catalog::introspect(&client)
        .await
        .context("introspecting database")?;
    // The loader checked each cube's zone against the names compiled into the
    // engine; the statement will run against this database's own copy, and
    // the two can differ. Asked while the connection is still open.
    let known_zones = database_zones(&client, &cube_time_zones(&metadata))
        .await
        .context("reading the database's time zone names")?;
    connection.abort();

    if let Some(rule_catalog) = rule_catalog.as_ref() {
        match selected_source {
            Some(source_name) => {
                validate_selected_executable_catalog(
                    &metadata,
                    &validation_metadata,
                    source_name,
                    &catalog,
                    rule_catalog,
                    &mut problems,
                );
            }
            None => {
                let catalogs = metadata
                    .sources
                    .iter()
                    .filter(|source| source.kind == SourceKind::Postgres)
                    .map(|source| (source.name.clone(), catalog.clone()))
                    .collect::<HashMap<_, _>>();
                for error in
                    donat_schema::validate_command_catalog(&metadata, &catalogs, rule_catalog, true)
                {
                    push_plan_error(&mut problems, error);
                }
            }
        }
    }

    validate_tracked_objects(&validation_metadata, &catalog, &mut problems);
    validate_invoke_targets(&validation_metadata, &catalog, &mut problems);
    validate_knowledge(
        &metadata,
        selected_source,
        &catalog,
        rule_catalog.as_ref(),
        &mut problems,
    );

    // The tenant column a table is *assumed* to carry is the one thing the
    // metadata loader cannot check, and the one whose absence would be a 500
    // on the first query instead of a refusal to deploy.
    //
    // Only against the database that was actually introspected. Mapping every
    // Postgres source to this one catalog would check a tenanted source
    // against somebody else's tables — and the failure that matters here is
    // the false negative: a table reported as carrying a tenant column
    // because a different database has one.
    let postgres_sources = validation_metadata
        .sources
        .iter()
        .filter(|source| source.kind == SourceKind::Postgres)
        .map(|source| source.name.clone())
        .collect::<Vec<_>>();
    match (selected_source, postgres_sources.as_slice()) {
        (Some(name), _) => {
            let catalogs = HashMap::from([(name.to_string(), catalog.clone())]);
            for error in donat_schema::validate_tenancy_catalog(&validation_metadata, &catalogs) {
                push_plan_error(&mut problems, error);
            }
        }
        (None, [only]) => {
            let catalogs = HashMap::from([(only.clone(), catalog.clone())]);
            for error in donat_schema::validate_tenancy_catalog(&validation_metadata, &catalogs) {
                push_plan_error(&mut problems, error);
            }
        }
        (None, _) if metadata.tenancy.is_some() => problems.push(
            "tenancy is declared and this deployment has more than one Postgres source, so \
             `validate` cannot tell which database to check it against. Re-run with `--source \
             <name>`."
                .to_string(),
        ),
        (None, _) => {}
    }

    // Cubes are proven the same way and against the same database: every
    // column a member reads exists, has a type its function accepts, and is
    // selectable by every role the cube lists.
    match (selected_source, postgres_sources.as_slice()) {
        (Some(name), _) => {
            validate_cubes(
                &validation_metadata,
                name,
                &catalog,
                &known_zones,
                &mut problems,
            );
        }
        (None, [only]) => {
            validate_cubes(
                &validation_metadata,
                only,
                &catalog,
                &known_zones,
                &mut problems,
            );
        }
        (None, _) if !metadata.cubes.is_empty() => problems.push(
            "cubes are declared and this deployment has more than one Postgres source, so \
             `validate` cannot tell which database to check them against. Re-run with `--source \
             <name>`."
                .to_string(),
        ),
        (None, _) => {}
    }

    // Inherited-role mutation permission conflicts are evaluated only for the
    // selected source view, never against an introspection snapshot borrowed
    // from another source.
    let planner = donat_schema::Planner::new(&validation_metadata, &catalog);
    for (role, table, kind) in planner.mutation_permission_conflicts() {
        problems.push(format!(
            "inherited role \"{role}\": conflicting {kind} permission on table \"{table}\""
        ));
    }
    problems.extend(planner.validator_problems(&validation_metadata.commands));

    Ok(problems)
}

/// Which of `zones` the database knows by name. Asked of `pg_timezone_names`,
/// which is the copy a statement's `AT TIME ZONE` reads; nothing is asked when
/// there is nothing to ask about.
pub(crate) async fn database_zones(
    client: &tokio_postgres::Client,
    zones: &[String],
) -> Result<HashSet<String>, tokio_postgres::Error> {
    if zones.is_empty() {
        return Ok(HashSet::new());
    }
    Ok(client
        .query(
            "SELECT name FROM pg_timezone_names WHERE name = ANY($1)",
            &[&zones],
        )
        .await?
        .iter()
        .map(|row| row.get::<_, String>(0))
        .collect())
}

/// Every zone a cube declares, once each.
pub(crate) fn cube_time_zones(metadata: &Metadata) -> Vec<String> {
    let mut zones: Vec<String> = metadata
        .cubes
        .iter()
        .flat_map(|cube| &cube.time_dimensions)
        .filter_map(|dimension| dimension.time_zone.clone())
        .collect();
    zones.sort();
    zones.dedup();
    zones
}

/// The cubes of one source against the database that was introspected: what
/// the catalog has to say about them, and whether the database knows each
/// zone they name.
fn validate_cubes(
    metadata: &Metadata,
    source_name: &str,
    catalog: &donat_catalog::Catalog,
    known_zones: &HashSet<String>,
    problems: &mut Vec<String>,
) {
    let catalogs = HashMap::from([(source_name.to_string(), catalog.clone())]);
    for error in donat_schema::validate_metric_catalog(metadata, &catalogs) {
        push_plan_error(problems, error);
    }
    problems.extend(unknown_cube_zones(metadata, source_name, known_zones));
}

/// One problem per time dimension whose zone the database does not know.
pub(crate) fn unknown_cube_zones(
    metadata: &Metadata,
    source_name: &str,
    known_zones: &HashSet<String>,
) -> Vec<String> {
    let mut problems = Vec::new();
    for cube in &metadata.cubes {
        let in_source = donat_metadata::cube_table(metadata, cube)
            .is_some_and(|(source, _)| source.name == source_name);
        if !in_source {
            continue;
        }
        for dimension in &cube.time_dimensions {
            if let Some(zone) = &dimension.time_zone
                && !known_zones.contains(zone)
            {
                problems.push(format!(
                    "cubes: cube '{}' time dimension '{}': time_zone '{zone}' is not known to this database",
                    cube.name, dimension.name
                ));
            }
        }
    }
    problems
}

fn select_metadata(metadata: &Metadata, source_name: Option<&str>) -> Result<Metadata> {
    let Some(source_name) = source_name else {
        return Ok(metadata.clone());
    };
    let source = metadata
        .sources
        .iter()
        .find(|source| source.name == source_name)
        .ok_or_else(|| anyhow::anyhow!("source `{source_name}` was not found in metadata"))?;
    if source.kind != SourceKind::Postgres {
        anyhow::bail!("source `{source_name}` is not Postgres");
    }

    let mut selected = metadata.clone();
    selected.sources.retain(|source| source.name == source_name);
    selected
        .commands
        .retain(|command| command.source == source_name);
    selected
        .processes
        .retain(|process| process.source == source_name);
    Ok(selected)
}

fn validate_selected_executable_catalog(
    metadata: &Metadata,
    validation_metadata: &Metadata,
    source_name: &str,
    catalog: &donat_catalog::Catalog,
    rules: &donat_rules::RuleCatalog,
    problems: &mut Vec<String>,
) {
    let command_diagnostics =
        validate_command_source_catalog(metadata, source_name, catalog, rules, true);
    if !command_diagnostics.is_empty() {
        for error in command_diagnostics {
            push_plan_error(problems, error);
        }
        return;
    }
    let commands = match compile_command_source_catalog(metadata, source_name, catalog, rules, true)
    {
        Ok(commands) => commands,
        Err(error) => {
            push_plan_error(problems, error);
            return;
        }
    };

    // ConnectorRegistry is also the compiler catalog: Process revisions pin
    // its exact ABI descriptors and non-secret deployment fingerprints. The
    // selected metadata view gives the otherwise implicit connector binding
    // exactly one Postgres source.
    let connectors = match ConnectorRegistry::build(validation_metadata) {
        Ok(connectors) => connectors,
        Err(error) => {
            problems.push(format!("connectors: {error}"));
            return;
        }
    };
    let processes = match compile_process_source_catalog(
        metadata,
        source_name,
        &commands,
        rules,
        &connectors,
    ) {
        Ok(processes) => processes,
        Err(error) => {
            push_plan_error(problems, error);
            return;
        }
    };

    let process_catalog = CompiledProcessCatalog::single_source(source_name.to_owned(), processes);
    let effects = match build_process_effect_contract_catalog(&process_catalog) {
        Ok(effects) => effects,
        Err(error) => {
            push_plan_error(problems, error);
            return;
        }
    };
    let command_catalog = CompiledCommandCatalog::single_source(source_name.to_owned(), commands);
    if let Err(error) = finalize_command_effects(command_catalog, &effects) {
        push_plan_error(problems, error);
    }
}

fn validate_tracked_objects(
    metadata: &Metadata,
    catalog: &donat_catalog::Catalog,
    problems: &mut Vec<String>,
) {
    for source in &metadata.sources {
        if source.kind != SourceKind::Postgres {
            continue;
        }
        for entry in &source.tables {
            let (schema, name) = (entry.table.schema(), entry.table.name());
            if catalog.table(schema, name).is_none() {
                problems.push(format!(
                    "tracked table \"{schema}.{name}\" does not exist in the database"
                ));
                continue;
            }
            // A file column is an ordinary uuid column, and metadata alone
            // cannot know whether it exists or what type it has. This is the
            // one place that can check, so a declaration against a missing or
            // wrongly typed column fails the deploy rather than the first
            // upload.
            for attachment in &entry.attachments {
                match catalog
                    .table(schema, name)
                    .and_then(|table| table.columns.iter().find(|c| c.name == attachment.column))
                {
                    Some(column) if column.sql_type() == "uuid" => {}
                    Some(column) => problems.push(format!(
                        "attachment \"{schema}.{name}.{}\" must be a uuid column, but it is {}",
                        attachment.column,
                        column.sql_type()
                    )),
                    None => problems.push(format!(
                        "attachment \"{schema}.{name}.{}\" references a column that does not exist",
                        attachment.column
                    )),
                }
            }
            for computed_field in &entry.computed_fields {
                let function = &computed_field.definition.function;
                if catalog
                    .function(function.schema(), function.name())
                    .is_none()
                {
                    problems.push(format!(
                        "computed field \"{}\" on \"{schema}.{name}\" references missing function \"{}.{}\"",
                        computed_field.name,
                        function.schema(),
                        function.name()
                    ));
                }
            }
        }
    }
}

/// The half of a knowledge declaration only the database can check: every
/// table and column a rule applies to is one each role the rule names can
/// reach through the tools published to it, every worked example is a call its
/// tool accepts for each role it names, and the rules one role may read fit in
/// one answer. And the half of `context.store_query`: the source the stored
/// pairs are kept in holds the table the engine's migrations create. It is
/// the check the engine makes when it builds a snapshot, so a deployment that
/// passes here starts.
///
/// The loader already refused unknown roles and unpublished tools. This is
/// run over the whole deployment and not one source's view of it: `mcp.yaml`
/// publishes tools across sources. A table of a source this run did not
/// introspect is held to what the metadata alone says about it.
///
/// The catalog is the database of one source, and is given to that source
/// only — the one `--source` names, or the only Postgres source there is.
/// With several and no `--source` there is no telling whose database was
/// read, and handing it to each of them would hold one source's `pet` to the
/// columns of another's: a rule refused for a column that exists, or passed
/// for one that does not. Tenancy is checked by the same rule, below.
fn validate_knowledge(
    metadata: &Metadata,
    selected_source: Option<&str>,
    catalog: &donat_catalog::Catalog,
    rule_catalog: Option<&donat_rules::RuleCatalog>,
    problems: &mut Vec<String>,
) {
    let postgres_sources = metadata
        .sources
        .iter()
        .filter(|source| source.kind == SourceKind::Postgres)
        .map(|source| source.name.as_str())
        .collect::<Vec<_>>();
    let catalogs: HashMap<String, donat_catalog::Catalog> =
        match (selected_source, postgres_sources.as_slice()) {
            (Some(name), _) => HashMap::from([(name.to_string(), catalog.clone())]),
            (None, [only]) => HashMap::from([(only.to_string(), catalog.clone())]),
            (None, _) => HashMap::new(),
        };
    if let Some(problem) = crate::mcp::store_problem(metadata, &catalogs) {
        problems.push(format!("$.mcp.context.store_query: {problem}"));
    }
    if let Some(problem) = crate::journal::journal_problem(metadata, &catalogs) {
        problems.push(format!("$.mcp.journal: {problem}"));
    }
    if let Some(problem) = crate::mcp::unanswered_problem(metadata, &catalogs) {
        problems.push(format!("$.mcp.context.unanswered: {problem}"));
    }
    // A declared OAuth2 credential is read from a table whose latest columns
    // the engine's migrations add; the boot makes the same check.
    if let Some(problem) = crate::credentials::schema::catalog_problem(metadata, &catalogs) {
        problems.push(format!("$.credentials: {problem}"));
    }
    // What a supervised tool needs is proven against the schema the engine
    // would serve. A schema that does not compile here is a problem the
    // checks above report; supervision is then held to nothing more.
    let mut supervision = None;
    if let Some(rules) = rule_catalog
        && (metadata.mcp.preview.is_some()
            || donat_metadata::supervision::supervised_tools(&metadata.mcp)
                .next()
                .is_some())
        && let Ok(command_catalog) =
            donat_schema::compile_command_catalog(metadata, &catalogs, rules, true)
        && let Ok(compiled) = donat_schema::CompiledMultiSourceSchema::compile_with_command_catalog(
            metadata,
            &catalogs,
            std::sync::Arc::new(command_catalog),
            true,
        )
    {
        match crate::mcp::compile_supervision(metadata, &catalogs, rules, &compiled) {
            Ok(catalog) => supervision = Some(catalog),
            Err(refusals) => problems.extend(
                refusals
                    .into_iter()
                    .map(|(path, problem)| format!("{path}: {problem}")),
            ),
        }
    }
    // Where each event a rule names is kept, and the tables the deliveries
    // are written to.
    if let Some(problem) =
        crate::notifications::problem(metadata, &catalogs, &supervision.unwrap_or_default())
    {
        problems.push(format!("$.notifications: {problem}"));
    }
    if let Err(unprovable) = crate::mcp::compile_context(metadata, &catalogs) {
        problems.extend(
            unprovable
                .into_iter()
                .map(|problem| format!("$.knowledge: {problem}")),
        );
    }
}

/// The half of an `invoke` declaration only the database can check: the
/// `foreach` table exists, every column a bind or predicate names is a
/// column of it, an unnest alias shadows nothing, and a table with no
/// declared `key` has a primary key to identify its work items by.
///
/// The loader already refused unknown targets, roles and argument names;
/// what is left would otherwise be a failed tick in the log after deploy.
fn validate_invoke_targets(
    metadata: &Metadata,
    catalog: &donat_catalog::Catalog,
    problems: &mut Vec<String>,
) {
    use donat_metadata::{Bind, InvokeTarget};

    fn bound_columns(invoke: &InvokeTarget) -> Vec<&str> {
        invoke
            .session
            .vars
            .values()
            .chain(invoke.arguments.values())
            .chain(invoke.then.iter().flat_map(|then| then.arguments.values()))
            .filter_map(|bind| match bind {
                Bind::Column { column } => Some(column.as_str()),
                _ => None,
            })
            .collect()
    }

    fn where_columns<'a>(where_: &'a serde_json::Value, out: &mut Vec<&'a str>) {
        let Some(map) = where_.as_object() else {
            return;
        };
        for (key, value) in map {
            if key == "_and" {
                for item in value.as_array().into_iter().flatten() {
                    where_columns(item, out);
                }
            } else if !key.starts_with('_') {
                out.push(key.as_str());
            }
        }
    }

    for trigger in &metadata.cron_triggers {
        let Some(invoke) = &trigger.invoke else {
            continue;
        };
        let Some(foreach) = &invoke.foreach else {
            continue;
        };
        let is_postgres = metadata
            .sources
            .iter()
            .any(|s| s.name == foreach.source && s.kind == SourceKind::Postgres);
        if !is_postgres {
            continue;
        }
        let what = format!("cron trigger \"{}\"", trigger.name);
        let (schema, name) = (foreach.table.schema(), foreach.table.name());
        let Some(table) = catalog.table(schema, name) else {
            problems.push(format!(
                "{what}: foreach table \"{schema}.{name}\" does not exist in the database"
            ));
            continue;
        };
        let has_column = |column: &str| table.columns.iter().any(|c| c.name == column);
        let aliases: Vec<&str> = foreach.unnest.iter().map(|u| u.as_.as_str()).collect();
        for unnest in &foreach.unnest {
            if !has_column(&unnest.column) {
                problems.push(format!(
                    "{what}: unnest column \"{}\" is not a column of \"{schema}.{name}\"",
                    unnest.column
                ));
            }
            if has_column(&unnest.as_) {
                problems.push(format!(
                    "{what}: unnest alias \"{}\" is also a column of \"{schema}.{name}\"",
                    unnest.as_
                ));
            }
        }
        let mut named = bound_columns(invoke);
        if let Some(where_) = &foreach.where_ {
            where_columns(where_, &mut named);
        }
        named.extend(foreach.key.iter().map(String::as_str));
        named.sort_unstable();
        named.dedup();
        for column in named {
            if !aliases.contains(&column) && !has_column(column) {
                problems.push(format!(
                    "{what}: \"{column}\" is neither a column of \"{schema}.{name}\" nor an \
                     unnest alias"
                ));
            }
        }
        if foreach.key.is_empty() && table.primary_key.is_empty() {
            problems.push(format!(
                "{what}: \"{schema}.{name}\" has no primary key; declare `foreach.key`"
            ));
        }
    }

    for source in &metadata.sources {
        if source.kind != SourceKind::Postgres {
            continue;
        }
        for entry in &source.tables {
            let (schema, name) = (entry.table.schema(), entry.table.name());
            let Some(table) = catalog.table(schema, name) else {
                continue;
            };
            for trigger in &entry.event_triggers {
                let Some(invoke) = &trigger.invoke else {
                    continue;
                };
                let mut named = bound_columns(invoke);
                named.sort_unstable();
                named.dedup();
                for column in named {
                    if !table.columns.iter().any(|c| c.name == column) {
                        problems.push(format!(
                            "event trigger \"{}\": \"{column}\" is not a column of \
                             \"{schema}.{name}\"",
                            trigger.name
                        ));
                    }
                }
            }
        }
    }
}

fn push_plan_error(problems: &mut Vec<String>, error: PlanError) {
    problems.push(format!("{}: {}", error.path, error.message));
}

#[cfg(test)]
mod invoke_tests {
    use super::*;
    use donat_catalog::{Catalog, ColumnInfo, RelationKind, TableInfo};
    use serde_json::json;

    fn catalog(primary_key: &[&str]) -> Catalog {
        let column = |name: &str| ColumnInfo {
            name: name.into(),
            pg_type: "text".into(),
            pg_typmod: -1,
            native_type: None,
            nullable: true,
            has_default: false,
        };
        let mut catalog = Catalog::default();
        catalog.tables.insert(
            "public.workspace".into(),
            TableInfo {
                schema: "public".into(),
                name: "workspace".into(),
                relation_kind: RelationKind::Table,
                unique_keys: vec![],
                columns: vec![
                    column("id"),
                    column("owner"),
                    column("linear_token"),
                    column("team_ids"),
                ],
                primary_key: primary_key.iter().map(|k| k.to_string()).collect(),
                foreign_keys: vec![],
            },
        );
        catalog
    }

    fn metadata(foreach: serde_json::Value, arguments: serde_json::Value) -> Metadata {
        serde_json::from_value(json!({
            "version": 3,
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": { "connection_info": { "database_url": "postgres://x" } },
                "tables": [{ "table": { "schema": "public", "name": "workspace" } }]
            }],
            "actions": [{
                "name": "pull",
                "definition": { "arguments": [{ "name": "token", "type": "String!" }], "handler": "http://h" },
                "permissions": [{ "role": "user" }]
            }],
            "cron_triggers": [{
                "name": "pull",
                "schedule": "* * * * *",
                "invoke": {
                    "action": "pull",
                    "session": { "role": "user", "vars": { "x-donat-user-id": { "column": "owner" } } },
                    "foreach": foreach,
                    "arguments": arguments
                }
            }]
        }))
        .expect("metadata")
    }

    #[test]
    fn a_bind_names_a_column_or_an_alias() {
        let mut problems = Vec::new();
        validate_invoke_targets(
            &metadata(
                json!({ "table": { "schema": "public", "name": "workspace" },
                        "unnest": [{ "column": "team_ids", "as": "team_id" }] }),
                json!({ "token": { "column": "team_id" } }),
            ),
            &catalog(&["id"]),
            &mut problems,
        );
        assert_eq!(problems, Vec::<String>::new());

        validate_invoke_targets(
            &metadata(
                json!({ "table": { "schema": "public", "name": "workspace" },
                        "where": { "ghost": { "_is_null": false } } }),
                json!({ "token": { "column": "secret" } }),
            ),
            &catalog(&["id"]),
            &mut problems,
        );
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems
                .iter()
                .any(|p| p.contains("\"secret\" is neither a column"))
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("\"ghost\" is neither a column"))
        );
    }

    #[test]
    fn a_missing_table_and_a_missing_key_are_named() {
        let mut problems = Vec::new();
        validate_invoke_targets(
            &metadata(
                json!({ "table": { "schema": "public", "name": "nope" } }),
                json!({ "token": { "column": "linear_token" } }),
            ),
            &catalog(&["id"]),
            &mut problems,
        );
        assert!(
            problems[0].contains("foreach table \"public.nope\" does not exist"),
            "{problems:?}"
        );

        let mut problems = Vec::new();
        validate_invoke_targets(
            &metadata(
                json!({ "table": { "schema": "public", "name": "workspace" } }),
                json!({ "token": { "column": "linear_token" } }),
            ),
            &catalog(&[]),
            &mut problems,
        );
        assert!(
            problems[0].contains("has no primary key; declare `foreach.key`"),
            "{problems:?}"
        );
    }
}

#[cfg(test)]
mod knowledge_tests {
    use super::*;
    use donat_catalog::{Catalog, ColumnInfo, RelationKind, TableInfo};

    /// Two Postgres sources that each track a `public.pet`, a table tool on
    /// it, and a rule about one of its columns.
    fn two_source_knowledge() -> Metadata {
        let source = |name: &str| {
            serde_json::json!({
                "name": name,
                "kind": "postgres",
                "configuration": {},
                "tables": [{
                    "table": { "schema": "public", "name": "pet" },
                    "select_permissions": [
                        { "role": "user", "permission": { "columns": "*", "filter": {} } }
                    ]
                }]
            })
        };
        let mut metadata: Metadata = serde_json::from_value(serde_json::json!({
            "version": 3,
            "sources": [source("shop"), source("archive")],
            "mcp": {
                "table_tools": [{
                    "table": { "schema": "public", "name": "pet" },
                    "operations": [
                        { "operation": "query", "name": "pets_lookup", "description": "Search pets.", "permissions": ["user"] }
                    ]
                }],
                "context": { "permissions": ["user"] }
            }
        }))
        .expect("metadata deserializes");
        metadata.mcp.mark_configured();
        metadata.knowledge.rules = vec![donat_metadata::KnowledgeRule {
            id: "rule:status".to_string(),
            path: std::path::PathBuf::from("knowledge/rules/status.md"),
            description: "About status.".to_string(),
            roles: vec!["user".to_string()],
            applies_to: donat_metadata::KnowledgeAppliesTo {
                tools: vec![],
                tables: vec![],
                columns: vec!["pet.status".to_string()],
            },
            body: "The status rule.".to_string(),
        }];
        metadata
    }

    #[test]
    fn knowledge_is_checked_against_the_database_that_was_read_and_no_other() {
        // `validate` read one database: the archive's, whose `pet` has no
        // `status`. The agent's `pet` is the shop's, which nobody read.
        let column = |name: &str| ColumnInfo {
            name: name.into(),
            pg_type: "text".into(),
            pg_typmod: -1,
            native_type: None,
            nullable: true,
            has_default: false,
        };
        let mut archive = Catalog::default();
        archive.tables.insert(
            "public.pet".into(),
            TableInfo {
                schema: "public".into(),
                name: "pet".into(),
                relation_kind: RelationKind::Table,
                unique_keys: vec![],
                columns: vec![column("id"), column("archived_on")],
                primary_key: vec!["id".to_string()],
                foreign_keys: vec![],
            },
        );
        let metadata = two_source_knowledge();

        // Without `--source` there is no telling whose database it was, so
        // no source's tables are held to its columns: the rule cannot be
        // disproven, and is not.
        let mut problems = Vec::new();
        validate_knowledge(&metadata, None, &archive, None, &mut problems);
        assert_eq!(problems, Vec::<String>::new());

        // `--source` says whose it was. The shop's `pet` is still unread,
        // and the archive's is not the one an agent's `pet` names.
        let mut problems = Vec::new();
        validate_knowledge(&metadata, Some("archive"), &archive, None, &mut problems);
        assert_eq!(problems, Vec::<String>::new());

        // Read as the shop's, the same catalog disproves the rule.
        let mut problems = Vec::new();
        validate_knowledge(&metadata, Some("shop"), &archive, None, &mut problems);
        assert_eq!(
            problems,
            [
                "$.knowledge: rule:status: applies_to.columns names `pet.status`, which is not a column of `pet`"
            ]
        );

        // One Postgres source needs no flag: the database read is its.
        let mut single = two_source_knowledge();
        single.sources.truncate(1);
        let mut problems = Vec::new();
        validate_knowledge(&single, None, &archive, None, &mut problems);
        assert_eq!(
            problems,
            [
                "$.knowledge: rule:status: applies_to.columns names `pet.status`, which is not a column of `pet`"
            ]
        );
    }
}

#[cfg(test)]
mod cube_tests {
    use super::*;
    use serde_json::json;

    /// Two Postgres sources, a cube in each, each with two zoned time
    /// dimensions.
    fn two_sources() -> Metadata {
        let source = |name: &str, table: &str| {
            json!({
                "name": name,
                "kind": "postgres",
                "configuration": {},
                "tables": [{
                    "table": { "schema": "public", "name": table },
                    "select_permissions": [{
                        "role": "manager",
                        "permission": { "columns": "*", "filter": {}, "allow_aggregations": true }
                    }]
                }]
            })
        };
        let cube = |name: &str, table: &str| {
            json!({
                "name": name,
                "table": { "schema": "public", "name": table },
                "measures": [{ "name": "rows", "aggregate": "count" }],
                "time_dimensions": [
                    { "name": "local", "column": "at", "time_zone": "America/Coyhaique" },
                    { "name": "utc", "column": "at", "time_zone": "UTC" },
                    { "name": "day", "column": "on" }
                ],
                "permissions": [{ "role": "manager", "rows": "shared" }]
            })
        };
        serde_json::from_value(json!({
            "version": 3,
            "sources": [source("default", "sale"), source("warehouse", "shipment")],
            "mcp": { "metrics": { "permissions": ["manager"] } },
            "cubes": [cube("sales", "sale"), cube("shipments", "shipment")],
        }))
        .expect("fixture metadata")
    }

    #[test]
    fn every_declared_zone_is_asked_for_once() {
        assert_eq!(
            cube_time_zones(&two_sources()),
            ["America/Coyhaique", "UTC"]
        );
    }

    #[test]
    fn a_zone_the_database_does_not_know_is_named_per_time_dimension() {
        let metadata = two_sources();
        let known = HashSet::from(["UTC".to_string()]);
        assert_eq!(
            unknown_cube_zones(&metadata, "default", &known),
            [
                "cubes: cube 'sales' time dimension 'local': time_zone 'America/Coyhaique' is not known to this database"
            ]
        );
        // Only the cubes of the source whose database was asked.
        assert_eq!(
            unknown_cube_zones(&metadata, "warehouse", &known),
            [
                "cubes: cube 'shipments' time dimension 'local': time_zone 'America/Coyhaique' is not known to this database"
            ]
        );
        let all = HashSet::from(["UTC".to_string(), "America/Coyhaique".to_string()]);
        assert!(unknown_cube_zones(&metadata, "default", &all).is_empty());
    }
}
