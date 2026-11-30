//! `donat introspect`: a declared Postgres source's catalog, written down as
//! tracking files.
//!
//! An analyst who arrives with a database expects its tables to be found, not
//! retyped. This reads the source's catalog with the same reader the engine
//! plans from and writes, for every relation the source does not yet track,
//! one tracking file with its relationships from the foreign keys and its
//! comments, plus the `!include` line in the source's `tables.yaml`.
//!
//! It never writes a permission: a tracked table nobody was granted is refused
//! to every role, so nothing becomes visible until somebody decides who sees
//! it. It never rewrites a tracking file that exists, so running it twice
//! changes nothing the second time. Everything it would write is worked out
//! first and refused as a whole, so a refusal leaves no file behind. It reads
//! the shape of the database — names, types, keys, comments and the planner's
//! row estimate — and never a row.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use donat_catalog::{Catalog, ForeignKey, RelationKind, TableInfo};
use donat_metadata::QualifiedTable;
use donat_metadata::tenancy::TableScope;
use serde::Serialize;
use serde_yaml::{Mapping, Value};

/// What the command was asked to do.
pub struct Options<'a> {
    pub metadata_dir: &'a Path,
    pub source: &'a str,
    pub database_url: &'a str,
    /// Schemas to read; empty means every schema but the engine's own.
    pub schemas: &'a [String],
    pub summary: Option<&'a Path>,
    pub check: bool,
}

/// What a run found and, unless it was a check, wrote.
#[derive(Debug, Default)]
pub struct Outcome {
    /// `schema.table` the database has and the source did not track.
    pub untracked: Vec<String>,
    /// `schema.table` the source tracks and the database no longer has.
    pub missing: Vec<String>,
    /// Files written, relative to the metadata directory.
    pub written: Vec<PathBuf>,
}

/// Schemas a database keeps for itself or for the engine, never offered.
const NEVER_READ: &[&str] = &["donat", "pg_catalog", "information_schema", "hdb_catalog"];

/// Tables the engine's own deploy-time steps create, never the company's.
const ENGINE_TABLES: &[&str] = &["refinery_schema_history"];

const DESCRIPTIONS_SQL: &str = r#"
SELECT n.nspname, c.relname,
       obj_description(c.oid, 'pg_class') AS comment,
       c.reltuples::float8 AS estimated_rows,
       c.relispartition,
       coalesce((
         SELECT json_object_agg(a.attname, col_description(c.oid, a.attnum))::text
         FROM pg_attribute a
         WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
           AND col_description(c.oid, a.attnum) IS NOT NULL
       ), '{}') AS column_comments,
       EXISTS (
         SELECT 1 FROM pg_depend d
         WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'e'
       ) AS from_extension
FROM pg_class c
JOIN pg_namespace n ON c.relnamespace = n.oid
WHERE c.relkind IN ('r', 'v', 'm', 'f', 'p')
  AND n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND n.nspname NOT LIKE 'pg_toast%'
  AND n.nspname NOT LIKE 'pg_temp%'
"#;

/// The planner's words for a relation, read beside the catalog.
#[derive(Debug, Default, Clone)]
struct Description {
    comment: Option<String>,
    estimated_rows: Option<f64>,
    is_partition: bool,
    from_extension: bool,
    column_comments: BTreeMap<String, String>,
}

fn key_of(table: &TableInfo) -> String {
    format!("{}.{}", table.schema, table.name)
}

fn qualified_table(schema: &str, name: &str) -> QualifiedTable {
    QualifiedTable::Qualified {
        schema: schema.to_string(),
        name: name.to_string(),
    }
}

/// What has to hold before the metadata directory can even be loaded: the
/// source names a tables file inside the directory, and that file exists
/// (created empty, unless this is a check). The command runs this before it
/// resolves the source's connection, which loads the directory.
pub fn prepare(options: &Options<'_>) -> anyhow::Result<()> {
    prepare_layout(options).map(|_| ())
}

fn prepare_layout(options: &Options<'_>) -> anyhow::Result<SourceLayout> {
    if options.check && options.summary.is_some() {
        bail!("--check writes nothing, so it takes no --summary: run them separately");
    }
    let layout = SourceLayout::read(options.metadata_dir, options.source)?;
    if !layout.tables_file.exists() {
        if options.check {
            bail!(
                "{} does not exist: create it with `[]` (or run introspect without --check, which \
                 creates it)",
                layout.tables_file.display()
            );
        }
        std::fs::create_dir_all(&layout.tables_dir)
            .with_context(|| format!("creating {}", layout.tables_dir.display()))?;
        std::fs::write(&layout.tables_file, "[]\n")
            .with_context(|| format!("creating {}", layout.tables_file.display()))?;
    }
    Ok(layout)
}

pub async fn run(options: &Options<'_>) -> anyhow::Result<Outcome> {
    let layout = prepare_layout(options)?;
    let metadata = donat_metadata::load_metadata_dir(options.metadata_dir).map_err(|error| {
        anyhow::anyhow!(
            "failed to load metadata from {}: {error}",
            options.metadata_dir.display()
        )
    })?;
    let declared = metadata
        .sources
        .iter()
        .find(|source| source.name == options.source)
        .ok_or_else(|| anyhow::anyhow!("source `{}` was not found in metadata", options.source))?;
    let tracked: BTreeSet<String> = declared
        .tables
        .iter()
        .map(|entry| format!("{}.{}", entry.table.schema(), entry.table.name()))
        .collect();
    let taken_roots: BTreeSet<String> = declared
        .tables
        .iter()
        .map(|entry| entry.base_name())
        .collect();

    let (client, connection) =
        tokio_postgres::connect(options.database_url, crate::pgtls::connector())
            .await
            .with_context(|| format!("connecting to source `{}`", options.source))?;
    let connection = tokio::spawn(connection);
    let catalog = donat_catalog::introspect(&client)
        .await
        .with_context(|| format!("reading the catalog of source `{}`", options.source))?;
    let descriptions = read_descriptions(&client).await?;
    connection.abort();

    let offered = |table: &TableInfo| {
        let in_schemas = if options.schemas.is_empty() {
            !NEVER_READ.contains(&table.schema.as_str())
        } else {
            options.schemas.iter().any(|schema| schema == &table.schema)
        };
        let description = descriptions.get(&key_of(table));
        in_schemas
            && !ENGINE_TABLES.contains(&table.name.as_str())
            && !description.is_some_and(|d| d.is_partition || d.from_extension)
    };

    let mut outcome = Outcome::default();
    let present: BTreeSet<String> = catalog
        .tables
        .values()
        .filter(|table| offered(table))
        .map(key_of)
        .collect();
    outcome.untracked = present.difference(&tracked).cloned().collect();
    outcome.missing = tracked
        .iter()
        .filter(|key| !catalog.tables.contains_key(*key))
        .cloned()
        .collect();

    if let Some(path) = options.summary {
        let summary = summarize(&catalog, &descriptions, &present, &tracked);
        let text = serde_json::to_string_pretty(&summary)?;
        std::fs::write(path, text + "\n")
            .with_context(|| format!("writing the summary to {}", path.display()))?;
    }

    if options.check || outcome.untracked.is_empty() {
        return Ok(outcome);
    }

    // A tenanted source refuses at boot a table with no tenant key; say so
    // now, before anything is written, with what to add.
    if let Some(tenancy) = metadata
        .tenancy
        .as_ref()
        .filter(|tenancy| tenancy.source == options.source)
    {
        let mut keyless = Vec::new();
        for key in &outcome.untracked {
            let table = &catalog.tables[key];
            if let TableScope::Key(column) =
                tenancy.table_scope(&qualified_table(&table.schema, &table.name))
                && table.column(column).is_none()
            {
                keyless.push(format!("{key} (no `{column}`)"));
            }
        }
        if !keyless.is_empty() {
            bail!(
                "source `{}` is tenanted (tenancy.yaml), and these tables have no tenant key: {}. \
                 For each, add the key column in a migration, name the column it has under \
                 `keys:`, or exempt it under `exempt:` with `shared:` or `scope_via:`; then run \
                 introspect again. Nothing was written.",
                options.source,
                keyless.join(", ")
            );
        }
    }

    let after: BTreeSet<String> = tracked.union(&present).cloned().collect();
    let plans = plan_files(
        &outcome.untracked,
        &catalog,
        &descriptions,
        &after,
        &taken_roots,
        &layout.tables_dir,
    );

    // Everything is decided; now write, and take it all back on a failure.
    let mut written: Vec<PathBuf> = Vec::new();
    let result = (|| -> anyhow::Result<()> {
        std::fs::create_dir_all(&layout.tables_dir)
            .with_context(|| format!("creating {}", layout.tables_dir.display()))?;
        for plan in &plans {
            let path = layout.tables_dir.join(&plan.file_name);
            std::fs::write(&path, serde_yaml::to_string(&plan.document)?)
                .with_context(|| format!("writing {}", path.display()))?;
            written.push(path);
        }
        let names: Vec<&str> = plans.iter().map(|plan| plan.file_name.as_str()).collect();
        layout.add_includes(&names)
    })();
    if let Err(error) = result {
        for path in &written {
            let _ = std::fs::remove_file(path);
        }
        return Err(error.context("nothing was written"));
    }
    for path in written.iter().chain(std::iter::once(&layout.tables_file)) {
        outcome.written.push(
            path.strip_prefix(options.metadata_dir)
                .unwrap_or(path)
                .to_path_buf(),
        );
    }
    Ok(outcome)
}

async fn read_descriptions(
    client: &tokio_postgres::Client,
) -> anyhow::Result<BTreeMap<String, Description>> {
    let rows = client
        .query(DESCRIPTIONS_SQL, &[])
        .await
        .context("reading table comments and estimates")?;
    let mut out = BTreeMap::new();
    for row in rows {
        let schema: String = row.get(0);
        let name: String = row.get(1);
        let estimate: f64 = row.get(3);
        let column_comments: String = row.get(5);
        out.insert(
            format!("{schema}.{name}"),
            Description {
                comment: row.get(2),
                // -1 is Postgres' "never analysed", which is not "empty".
                estimated_rows: (estimate >= 0.0).then_some(estimate),
                is_partition: row.get(4),
                from_extension: row.get(6),
                column_comments: serde_json::from_str(&column_comments).unwrap_or_default(),
            },
        );
    }
    Ok(out)
}

/// Where a source keeps its tables: the file the `!include` in its
/// `databases.yaml` entry names, which must lie inside the metadata directory.
struct SourceLayout {
    tables_file: PathBuf,
    tables_dir: PathBuf,
}

impl SourceLayout {
    fn read(metadata_dir: &Path, source: &str) -> anyhow::Result<Self> {
        let databases_dir = metadata_dir.join("databases");
        let databases_file = databases_dir.join("databases.yaml");
        let text = std::fs::read_to_string(&databases_file)
            .with_context(|| format!("reading {}", databases_file.display()))?;
        let entries: Vec<Value> = serde_yaml::from_str(&text)
            .with_context(|| format!("parsing {}", databases_file.display()))?;
        let entry = entries
            .iter()
            .find(|entry| entry.get("name").and_then(Value::as_str) == Some(source))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "source `{source}` was not found in metadata: {} declares no such source",
                    databases_file.display()
                )
            })?;
        let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind != "postgres" {
            bail!(
                "source `{source}` is `{kind}`; introspect reads Postgres sources, so declare it \
                 with `kind: postgres`"
            );
        }
        let wanted = format!("tables: \"!include {source}/tables/tables.yaml\"");
        let include = match entry.get("tables") {
            None => bail!(
                "source `{source}` names no tables file; add `{wanted}` to its entry in {} so \
                 introspect has somewhere to write",
                databases_file.display()
            ),
            Some(Value::String(text)) => text.strip_prefix("!include ").map(str::trim),
            Some(Value::Tagged(tagged)) if tagged.tag == "!include" => tagged.value.as_str(),
            Some(_) => None,
        };
        let Some(include) = include else {
            bail!(
                "source `{source}` lists its tables inline; introspect writes one file per table, \
                 so replace the list with `{wanted}`"
            );
        };
        let relative = Path::new(include);
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
        {
            bail!(
                "source `{source}`'s tables file `{include}` is not inside the metadata \
                 directory; introspect writes only there, so use `{wanted}`"
            );
        }
        let tables_file = databases_dir.join(relative);
        let tables_dir = tables_file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| databases_dir.clone());
        Ok(Self {
            tables_file,
            tables_dir,
        })
    }

    /// Add one `!include` per file to the tables list, whatever shape it is
    /// written in, and prove the result still reads as that list plus them.
    fn add_includes(&self, files: &[&str]) -> anyhow::Result<()> {
        let original = std::fs::read_to_string(&self.tables_file).unwrap_or_default();
        let parsed: Value = if original.trim().is_empty() {
            Value::Null
        } else {
            serde_yaml::from_str(&original)
                .with_context(|| format!("parsing {}", self.tables_file.display()))?
        };
        let existing = match parsed {
            Value::Null => Vec::new(),
            Value::Sequence(items) => items,
            _ => bail!(
                "{} is not a list of tables; introspect appends `- \"!include <file>\"` lines to \
                 one",
                self.tables_file.display()
            ),
        };
        let lines: String = files
            .iter()
            .map(|file| format!("- \"!include {file}\"\n"))
            .collect();
        // A block list keeps its text, comments included, and gains lines; an
        // empty or flow-style list is written out again as a block list.
        let block = !existing.is_empty()
            && original
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && !line.starts_with('#'))
                .is_some_and(|line| line.starts_with('-'));
        let text = if block {
            let mut text = original.clone();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            text + &lines
        } else if existing.is_empty() {
            lines
        } else {
            serde_yaml::to_string(&existing)? + &lines
        };
        let reread: Vec<Value> = serde_yaml::from_str(&text).with_context(|| {
            format!(
                "the new {} would not read as a list",
                self.tables_file.display()
            )
        })?;
        if reread.len() != existing.len() + files.len() {
            bail!(
                "the new {} would list {} tables, not {}",
                self.tables_file.display(),
                reread.len(),
                existing.len() + files.len()
            );
        }
        std::fs::write(&self.tables_file, text)
            .with_context(|| format!("writing {}", self.tables_file.display()))
    }
}

/// One tracking file to write.
struct FilePlan {
    file_name: String,
    document: Value,
}

/// A GraphQL name is `[_A-Za-z][_0-9A-Za-z]*`; anything else in a database
/// name becomes `_`, and a leading digit gains one.
fn graphql_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

fn is_graphql_name(name: &str) -> bool {
    graphql_name(name) == name
}

/// `base`, or `base_2`, `base_3`… — the first one `taken` does not hold.
fn first_free(base: &str, taken: &BTreeSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|candidate| !taken.contains(candidate))
        .expect("an unbounded range has a free name")
}

/// A file name safe on every file system and in a YAML string: lower case
/// letters, digits and `_`, unique among the planned files and those on disk.
fn file_name_for(table: &TableInfo, planned: &BTreeSet<String>, dir: &Path) -> String {
    let stem: String = format!("{}_{}", table.schema, table.name)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{stem}.yaml")
        } else {
            format!("{stem}_{n}.yaml")
        };
        if !planned.contains(&name) && !dir.join(&name).exists() {
            return name;
        }
        n += 1;
    }
}

fn plan_files(
    untracked: &[String],
    catalog: &Catalog,
    descriptions: &BTreeMap<String, Description>,
    tracked_after: &BTreeSet<String>,
    taken_roots: &BTreeSet<String>,
    dir: &Path,
) -> Vec<FilePlan> {
    let mut roots = taken_roots.clone();
    let mut files = BTreeSet::new();
    let mut plans = Vec::new();
    for key in untracked {
        let table = &catalog.tables[key];
        let file_name = file_name_for(table, &files, dir);
        files.insert(file_name.clone());
        let default_root = qualified_table(&table.schema, &table.name).default_base_name();
        let root = first_free(&graphql_name(&default_root), &roots);
        roots.insert(root.clone());
        let custom_name = (root != default_root).then_some(root);
        let description = descriptions.get(key).cloned().unwrap_or_default();
        let document = tracking_file(
            table,
            catalog,
            tracked_after,
            custom_name.as_deref(),
            &description,
        );
        plans.push(FilePlan {
            file_name,
            document,
        });
    }
    plans
}

fn qualified(schema: &str, name: &str) -> Value {
    let mut table = Mapping::new();
    table.insert("name".into(), name.into());
    table.insert("schema".into(), schema.into());
    Value::Mapping(table)
}

fn columns_value(columns: &[String]) -> Value {
    if let [single] = columns {
        Value::String(single.clone())
    } else {
        Value::Sequence(columns.iter().cloned().map(Value::String).collect())
    }
}

fn mapping_value(pairs: impl IntoIterator<Item = (String, String)>) -> Value {
    let mut mapping = Mapping::new();
    for (from, to) in pairs {
        mapping.insert(from.into(), to.into());
    }
    Value::Mapping(mapping)
}

/// Whether another foreign key of the same table covers the same columns:
/// the engine finds a key by its columns, so such a key is written as a
/// `manual_configuration` naming the table it points at.
fn shares_columns(table: &TableInfo, fk: &ForeignKey) -> bool {
    table
        .foreign_keys
        .iter()
        .filter(|other| {
            other.column_mapping.keys().collect::<Vec<_>>()
                == fk.column_mapping.keys().collect::<Vec<_>>()
        })
        .count()
        > 1
}

/// One table's tracking file: the table, its comments, the GraphQL names its
/// database names cannot be, and the relationships its foreign keys give it
/// among the tables tracked once this run is done. Never a permission.
fn tracking_file(
    table: &TableInfo,
    catalog: &Catalog,
    tracked_after: &BTreeSet<String>,
    custom_name: Option<&str>,
    description: &Description,
) -> Value {
    let mut document = Mapping::new();
    document.insert("table".into(), qualified(&table.schema, &table.name));

    // Column names a GraphQL schema cannot carry get one it can.
    let mut field_names: BTreeSet<String> = table
        .columns
        .iter()
        .filter(|column| is_graphql_name(&column.name))
        .map(|column| column.name.clone())
        .collect();
    let mut custom_columns = BTreeMap::new();
    for column in &table.columns {
        if !is_graphql_name(&column.name) {
            let name = first_free(&graphql_name(&column.name), &field_names);
            field_names.insert(name.clone());
            custom_columns.insert(column.name.clone(), name);
        }
    }

    let mut configuration = Mapping::new();
    if let Some(name) = custom_name {
        configuration.insert("custom_name".into(), name.into());
    }
    if let Some(comment) = &description.comment {
        configuration.insert("comment".into(), comment.clone().into());
    }
    if !custom_columns.is_empty() {
        configuration.insert(
            "custom_column_names".into(),
            mapping_value(custom_columns.clone()),
        );
    }
    let column_comments: Vec<(&String, &String)> = table
        .columns
        .iter()
        .filter_map(|column| description.column_comments.get_key_value(&column.name))
        .collect();
    if !column_comments.is_empty() {
        let mut columns = Mapping::new();
        for (name, comment) in column_comments {
            let mut config = Mapping::new();
            config.insert("comment".into(), comment.clone().into());
            columns.insert(name.clone().into(), Value::Mapping(config));
        }
        configuration.insert("column_config".into(), Value::Mapping(columns));
    }
    if !configuration.is_empty() {
        document.insert("configuration".into(), Value::Mapping(configuration));
    }

    let names = relationship_names(table, catalog, tracked_after, &field_names);
    let mut objects = Vec::new();
    for (fk, name) in sorted_foreign_keys(table).into_iter().zip(&names.objects) {
        let Some(name) = name else { continue };
        let mut using = Mapping::new();
        if shares_columns(table, fk) {
            let mut manual = Mapping::new();
            manual.insert(
                "remote_table".into(),
                qualified(&fk.referenced_schema, &fk.referenced_table),
            );
            manual.insert(
                "column_mapping".into(),
                mapping_value(fk.column_mapping.clone()),
            );
            using.insert("manual_configuration".into(), Value::Mapping(manual));
        } else {
            let columns: Vec<String> = fk.column_mapping.keys().cloned().collect();
            using.insert("foreign_key_constraint_on".into(), columns_value(&columns));
        }
        let mut relationship = Mapping::new();
        relationship.insert("name".into(), name.clone().into());
        relationship.insert("using".into(), Value::Mapping(using));
        objects.push(Value::Mapping(relationship));
    }
    if !objects.is_empty() {
        document.insert("object_relationships".into(), Value::Sequence(objects));
    }

    let mut arrays = Vec::new();
    for (referencing, fk, name) in &names.arrays {
        let mut using = Mapping::new();
        if shares_columns(referencing, fk) {
            let mut manual = Mapping::new();
            manual.insert(
                "remote_table".into(),
                qualified(&referencing.schema, &referencing.name),
            );
            manual.insert(
                "column_mapping".into(),
                mapping_value(
                    fk.column_mapping
                        .iter()
                        .map(|(here, there)| (there.clone(), here.clone())),
                ),
            );
            using.insert("manual_configuration".into(), Value::Mapping(manual));
        } else {
            let columns: Vec<String> = fk.column_mapping.keys().cloned().collect();
            let mut constraint = Mapping::new();
            if let [single] = columns.as_slice() {
                constraint.insert("column".into(), single.clone().into());
            } else {
                constraint.insert(
                    "columns".into(),
                    Value::Sequence(columns.into_iter().map(Value::String).collect()),
                );
            }
            constraint.insert(
                "table".into(),
                qualified(&referencing.schema, &referencing.name),
            );
            using.insert(
                "foreign_key_constraint_on".into(),
                Value::Mapping(constraint),
            );
        }
        let mut relationship = Mapping::new();
        relationship.insert("name".into(), name.clone().into());
        relationship.insert("using".into(), Value::Mapping(using));
        arrays.push(Value::Mapping(relationship));
    }
    if !arrays.is_empty() {
        document.insert("array_relationships".into(), Value::Sequence(arrays));
    }
    Value::Mapping(document)
}

fn sorted_foreign_keys(table: &TableInfo) -> Vec<&ForeignKey> {
    let mut keys: Vec<&ForeignKey> = table.foreign_keys.iter().collect();
    keys.sort_by(|a, b| a.constraint_name.cmp(&b.constraint_name));
    keys
}

struct RelationshipNames<'a> {
    /// One per foreign key of the table, in constraint-name order; `None`
    /// where the referenced table will not be tracked.
    objects: Vec<Option<String>>,
    /// The foreign keys of other tracked tables that point at this one.
    arrays: Vec<(&'a TableInfo, &'a ForeignKey, String)>,
}

/// Names that are the same every run, and GraphQL names: an object
/// relationship is the foreign key's column without `_id` (else the table it
/// points at), an array relationship the referencing table's plural; a name
/// that would clash with a field or an earlier relationship becomes
/// `<base>_by_<columns>`.
fn relationship_names<'a>(
    table: &'a TableInfo,
    catalog: &'a Catalog,
    tracked_after: &BTreeSet<String>,
    field_names: &BTreeSet<String>,
) -> RelationshipNames<'a> {
    let mut taken = field_names.clone();
    let mut unique = |base: String, columns: &[String]| -> String {
        let base = graphql_name(&base);
        let name = if taken.contains(&base) {
            first_free(
                &graphql_name(&format!("{base}_by_{}", columns.join("_"))),
                &taken,
            )
        } else {
            base
        };
        taken.insert(name.clone());
        name
    };

    let mut objects = Vec::new();
    for fk in sorted_foreign_keys(table) {
        let target = format!("{}.{}", fk.referenced_schema, fk.referenced_table);
        if !tracked_after.contains(&target) {
            objects.push(None);
            continue;
        }
        let columns: Vec<String> = fk.column_mapping.keys().cloned().collect();
        // A column that points at two tables is named by the table each
        // key reaches, not twice by the column.
        let base = match columns.as_slice() {
            [_] if shares_columns(table, fk) => fk.referenced_table.clone(),
            [single] => single
                .strip_suffix("_id")
                .filter(|stem| !stem.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| fk.referenced_table.clone()),
            _ => fk.referenced_table.clone(),
        };
        objects.push(Some(unique(base, &columns)));
    }

    // Array relationships come from the referencing side, and only from a
    // table this run writes or one already tracked: an existing file is never
    // rewritten, so a relationship it would need is left to whoever owns it.
    let key = key_of(table);
    let mut arrays = Vec::new();
    for referencing in catalog.tables.values() {
        if !tracked_after.contains(&key_of(referencing)) {
            continue;
        }
        for fk in sorted_foreign_keys(referencing) {
            if format!("{}.{}", fk.referenced_schema, fk.referenced_table) != key {
                continue;
            }
            let columns: Vec<String> = fk.column_mapping.keys().cloned().collect();
            let name = unique(plural(&referencing.name), &columns);
            arrays.push((referencing, fk, name));
        }
    }
    RelationshipNames { objects, arrays }
}

/// English enough for table names: `order` → `orders`, `category` →
/// `categories`, `box` → `boxes`; a name already ending in `s` is kept.
fn plural(name: &str) -> String {
    if name.ends_with('s') {
        return name.to_string();
    }
    if let Some(stem) = name.strip_suffix('y')
        && !stem.ends_with(['a', 'e', 'i', 'o', 'u'])
        && !stem.is_empty()
    {
        return format!("{stem}ies");
    }
    if name.ends_with('x') || name.ends_with('z') || name.ends_with("ch") || name.ends_with("sh") {
        return format!("{name}es");
    }
    format!("{name}s")
}

#[derive(Serialize)]
struct Summary {
    tables: Vec<TableSummary>,
}

#[derive(Serialize)]
struct TableSummary {
    schema: String,
    name: String,
    kind: &'static str,
    tracked_before: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<String>,
    /// The planner's estimate (`pg_class.reltuples`), not a count; absent
    /// where the table was never analysed.
    #[serde(skip_serializing_if = "Option::is_none")]
    estimated_rows: Option<u64>,
    primary_key: Vec<String>,
    columns: Vec<ColumnSummary>,
    foreign_keys: Vec<ForeignKeySummary>,
}

#[derive(Serialize)]
struct ColumnSummary {
    name: String,
    #[serde(rename = "type")]
    pg_type: String,
    nullable: bool,
    has_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<String>,
}

#[derive(Serialize)]
struct ForeignKeySummary {
    columns: Vec<String>,
    references: String,
    referenced_columns: Vec<String>,
}

fn kind_word(kind: RelationKind) -> &'static str {
    match kind {
        RelationKind::Table => "table",
        RelationKind::View => "view",
        RelationKind::MaterializedView => "materialized view",
        RelationKind::ForeignTable => "foreign table",
        RelationKind::PartitionedTable => "partitioned table",
    }
}

fn summarize(
    catalog: &Catalog,
    descriptions: &BTreeMap<String, Description>,
    present: &BTreeSet<String>,
    tracked: &BTreeSet<String>,
) -> Summary {
    let tables = present
        .iter()
        .map(|key| {
            let table = &catalog.tables[key];
            let description = descriptions.get(key).cloned().unwrap_or_default();
            TableSummary {
                schema: table.schema.clone(),
                name: table.name.clone(),
                kind: kind_word(table.relation_kind),
                tracked_before: tracked.contains(key),
                comment: description.comment.clone(),
                estimated_rows: description.estimated_rows.map(|rows| rows.round() as u64),
                primary_key: table.primary_key.clone(),
                columns: table
                    .columns
                    .iter()
                    .map(|column| ColumnSummary {
                        name: column.name.clone(),
                        pg_type: column.pg_type.clone(),
                        nullable: column.nullable,
                        has_default: column.has_default,
                        comment: description.column_comments.get(&column.name).cloned(),
                    })
                    .collect(),
                foreign_keys: sorted_foreign_keys(table)
                    .into_iter()
                    .map(|fk| ForeignKeySummary {
                        columns: fk.column_mapping.keys().cloned().collect(),
                        references: format!("{}.{}", fk.referenced_schema, fk.referenced_table),
                        referenced_columns: fk.column_mapping.values().cloned().collect(),
                    })
                    .collect(),
            }
        })
        .collect();
    Summary { tables }
}

#[cfg(test)]
mod tests {
    use super::*;
    use donat_catalog::ColumnInfo;

    fn column(name: &str) -> ColumnInfo {
        serde_json::from_value(serde_json::json!({
            "name": name, "pg_type": "int4", "pg_typmod": -1,
            "nullable": false, "has_default": false
        }))
        .unwrap()
    }

    fn table(name: &str, columns: &[&str], fks: Vec<ForeignKey>) -> TableInfo {
        serde_json::from_value(serde_json::json!({
            "schema": "public", "name": name, "relation_kind": "Table",
            "columns": columns.iter().map(|c| serde_json::to_value(column(c)).unwrap()).collect::<Vec<_>>(),
            "primary_key": ["id"], "unique_keys": [],
            "foreign_keys": fks.iter().map(|fk| serde_json::to_value(fk).unwrap()).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn fk(constraint: &str, columns: &[(&str, &str)], target: &str) -> ForeignKey {
        serde_json::from_value(serde_json::json!({
            "constraint_name": constraint,
            "column_mapping": columns.iter().map(|(a, b)| (a.to_string(), serde_json::json!(b))).collect::<serde_json::Map<_, _>>(),
            "referenced_schema": "public",
            "referenced_table": target,
        }))
        .unwrap()
    }

    fn catalog(tables: Vec<TableInfo>) -> Catalog {
        let mut catalog = Catalog::default();
        for table in tables {
            catalog.tables.insert(key_of(&table), table);
        }
        catalog
    }

    fn file(table: &TableInfo, catalog: &Catalog, all: &BTreeSet<String>) -> Value {
        tracking_file(table, catalog, all, None, &Description::default())
    }

    fn fields(table: &TableInfo) -> BTreeSet<String> {
        table.columns.iter().map(|c| c.name.clone()).collect()
    }

    #[test]
    fn plurals_are_english_enough_for_table_names() {
        assert_eq!(plural("order"), "orders");
        assert_eq!(plural("category"), "categories");
        assert_eq!(plural("key"), "keys");
        assert_eq!(plural("box"), "boxes");
        assert_eq!(plural("batch"), "batches");
        assert_eq!(plural("orders"), "orders");
    }

    #[test]
    fn a_database_name_becomes_a_graphql_name() {
        assert_eq!(graphql_name("order_line"), "order_line");
        assert_eq!(graphql_name("my-table"), "my_table");
        assert_eq!(graphql_name("Order Line"), "Order_Line");
        assert_eq!(graphql_name("2024_sales"), "_2024_sales");
        assert_eq!(graphql_name("say\"hi"), "say_hi");
        assert_eq!(graphql_name(""), "_");
        assert!(is_graphql_name("_x9") && !is_graphql_name("a b"));
    }

    #[test]
    fn a_foreign_key_names_its_relationships_after_the_column_and_the_referencing_table() {
        let catalog = catalog(vec![
            table("customer", &["id", "name"], vec![]),
            table(
                "order",
                &["id", "customer_id"],
                vec![fk(
                    "order_customer_fk",
                    &[("customer_id", "id")],
                    "customer",
                )],
            ),
        ]);
        let all: BTreeSet<String> = catalog.tables.keys().cloned().collect();
        let order = file(&catalog.tables["public.order"], &catalog, &all);
        let customer = file(&catalog.tables["public.customer"], &catalog, &all);
        insta::assert_yaml_snapshot!("introspect_order", order);
        insta::assert_yaml_snapshot!("introspect_customer", customer);
    }

    #[test]
    fn a_name_that_clashes_with_a_column_or_another_relationship_says_which_column() {
        // `person` is a column, and two keys point at the same table.
        let catalog = catalog(vec![
            table("person", &["id"], vec![]),
            table(
                "parcel",
                &["id", "person", "sender", "recipient"],
                vec![
                    fk("a_sender", &[("sender", "id")], "person"),
                    fk("b_recipient", &[("recipient", "id")], "person"),
                ],
            ),
        ]);
        let all: BTreeSet<String> = catalog.tables.keys().cloned().collect();
        let parcel = &catalog.tables["public.parcel"];
        let names = relationship_names(parcel, &catalog, &all, &fields(parcel));
        assert_eq!(
            names.objects,
            vec![
                Some("person_by_sender".to_string()),
                Some("person_by_recipient".to_string())
            ]
        );
        let person = &catalog.tables["public.person"];
        let names = relationship_names(person, &catalog, &all, &fields(person));
        let arrays: Vec<&str> = names.arrays.iter().map(|(_, _, n)| n.as_str()).collect();
        assert_eq!(arrays, vec!["parcels", "parcels_by_recipient"]);
    }

    #[test]
    fn a_key_to_a_table_that_will_not_be_tracked_gives_no_relationship() {
        let catalog = catalog(vec![
            table("customer", &["id"], vec![]),
            table(
                "order",
                &["id", "customer_id"],
                vec![fk(
                    "order_customer_fk",
                    &[("customer_id", "id")],
                    "customer",
                )],
            ),
        ]);
        let only_order: BTreeSet<String> = ["public.order".to_string()].into();
        let document = file(&catalog.tables["public.order"], &catalog, &only_order);
        assert!(
            document.get("object_relationships").is_none(),
            "{document:?}"
        );
    }

    #[test]
    fn a_composite_key_is_written_as_a_column_list() {
        let catalog = catalog(vec![
            table("variant", &["product_id", "sku"], vec![]),
            table(
                "line",
                &["id", "product_id", "sku"],
                vec![fk(
                    "line_variant_fk",
                    &[("product_id", "product_id"), ("sku", "sku")],
                    "variant",
                )],
            ),
        ]);
        let all: BTreeSet<String> = catalog.tables.keys().cloned().collect();
        let line = file(&catalog.tables["public.line"], &catalog, &all);
        let variant = file(&catalog.tables["public.variant"], &catalog, &all);
        insta::assert_yaml_snapshot!("introspect_composite_line", line);
        insta::assert_yaml_snapshot!("introspect_composite_variant", variant);
    }

    #[test]
    fn a_column_that_points_at_two_tables_names_each_table() {
        let catalog = catalog(vec![
            table("a", &["id"], vec![]),
            table("b", &["id"], vec![]),
            table(
                "c",
                &["id", "x_id"],
                vec![
                    fk("c_a", &[("x_id", "id")], "a"),
                    fk("c_b", &[("x_id", "id")], "b"),
                ],
            ),
        ]);
        let all: BTreeSet<String> = catalog.tables.keys().cloned().collect();
        let c = file(&catalog.tables["public.c"], &catalog, &all);
        insta::assert_yaml_snapshot!("introspect_shared_column", c);
        let a = file(&catalog.tables["public.a"], &catalog, &all);
        insta::assert_yaml_snapshot!("introspect_shared_column_target", a);
    }

    #[test]
    fn names_a_graphql_schema_cannot_carry_are_given_ones_it_can() {
        let mut odd = table("Order Line", &["id", "unit price", "unit_price"], vec![]);
        odd.name = "Order Line".to_string();
        let catalog = catalog(vec![odd]);
        let all: BTreeSet<String> = catalog.tables.keys().cloned().collect();
        let dir = std::env::temp_dir();
        let plans = plan_files(
            &["public.Order Line".to_string()],
            &catalog,
            &BTreeMap::new(),
            &all,
            &BTreeSet::new(),
            &dir.join("introspect-unit-no-such-dir"),
        );
        assert_eq!(plans[0].file_name, "public_order_line.yaml");
        insta::assert_yaml_snapshot!("introspect_odd_names", plans[0].document);
    }

    #[test]
    fn two_tables_that_would_share_a_root_name_or_a_file_do_not() {
        let mut sales_order = table("order", &["id"], vec![]);
        sales_order.schema = "sales".to_string();
        let catalog = catalog(vec![table("sales_order", &["id"], vec![]), sales_order]);
        let all: BTreeSet<String> = catalog.tables.keys().cloned().collect();
        let untracked: Vec<String> = all.iter().cloned().collect();
        let plans = plan_files(
            &untracked,
            &catalog,
            &BTreeMap::new(),
            &all,
            &BTreeSet::new(),
            &std::env::temp_dir().join("introspect-unit-no-such-dir"),
        );
        let names: Vec<&str> = plans.iter().map(|p| p.file_name.as_str()).collect();
        assert_eq!(names, vec!["public_sales_order.yaml", "sales_order.yaml"]);
        // public.sales_order keeps its name; sales.order would be `sales_order` too.
        assert!(plans[0].document.get("configuration").is_none());
        assert_eq!(
            plans[1].document["configuration"]["custom_name"],
            Value::from("sales_order_2")
        );
    }
}
