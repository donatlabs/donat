//! `donat introspect`: a declared Postgres source's catalog, written down as
//! tracking files.
//!
//! An analyst who arrives with a database expects its tables to be found, not
//! retyped. This reads the source's catalog with the same reader the engine
//! plans from and writes, for every relation the source does not yet track,
//! one `<schema>_<table>.yaml` with its relationships from the foreign keys,
//! plus the `!include` line in the source's `tables.yaml`.
//!
//! It never writes a permission: a tracked table nobody was granted is refused
//! to every role, so nothing becomes visible until somebody decides who sees
//! it. It never rewrites a file that exists, so running it twice changes
//! nothing the second time. It reads the shape of the database — names,
//! types, keys, comments and the planner's row estimate — and never a row.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use donat_catalog::{Catalog, ForeignKey, RelationKind, TableInfo};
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
       ), '{}') AS column_comments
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
    column_comments: BTreeMap<String, String>,
}

pub async fn run(options: &Options<'_>) -> anyhow::Result<Outcome> {
    let layout = SourceLayout::read(options.metadata_dir, options.source)?;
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
        let key = format!("{}.{}", table.schema, table.name);
        let in_schemas = if options.schemas.is_empty() {
            !NEVER_READ.contains(&table.schema.as_str())
        } else {
            options.schemas.iter().any(|schema| schema == &table.schema)
        };
        in_schemas
            && !descriptions
                .get(&key)
                .is_some_and(|description| description.is_partition)
    };

    let mut outcome = Outcome::default();
    let present: BTreeSet<String> = catalog
        .tables
        .values()
        .filter(|table| offered(table))
        .map(|table| format!("{}.{}", table.schema, table.name))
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

    if options.check {
        return Ok(outcome);
    }

    let after: BTreeSet<String> = tracked.union(&present).cloned().collect();
    let mut include_lines = Vec::new();
    for key in &outcome.untracked {
        let table = &catalog.tables[key];
        let file_name = format!("{}_{}.yaml", table.schema, table.name);
        let path = layout.tables_dir.join(&file_name);
        if path.exists() {
            bail!(
                "{} already exists but source `{}` does not track {key}: include it in {} or \
                 move it aside, then run introspect again",
                path.display(),
                options.source,
                layout.tables_file.display()
            );
        }
        let document = tracking_file(table, &catalog, &after);
        std::fs::write(&path, serde_yaml::to_string(&document)?)
            .with_context(|| format!("writing {}", path.display()))?;
        include_lines.push(format!("- \"!include {file_name}\""));
        outcome.written.push(
            path.strip_prefix(options.metadata_dir)
                .unwrap_or(&path)
                .to_path_buf(),
        );
    }
    if !include_lines.is_empty() {
        layout.append_includes(&include_lines)?;
        outcome.written.push(
            layout
                .tables_file
                .strip_prefix(options.metadata_dir)
                .unwrap_or(&layout.tables_file)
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
                column_comments: serde_json::from_str(&column_comments).unwrap_or_default(),
            },
        );
    }
    Ok(out)
}

/// Where a source keeps its tables: `databases/<dir>/tables.yaml`, named by
/// the `!include` in its `databases.yaml` entry.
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
                anyhow::anyhow!("{} declares no source `{source}`", databases_file.display())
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
        let tables_file = databases_dir.join(include);
        let tables_dir = tables_file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| databases_dir.clone());
        Ok(Self {
            tables_file,
            tables_dir,
        })
    }

    fn append_includes(&self, lines: &[String]) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.tables_dir)
            .with_context(|| format!("creating {}", self.tables_dir.display()))?;
        let existing = std::fs::read_to_string(&self.tables_file).unwrap_or_default();
        // An empty list (`[]`, or nothing) is replaced; a list is appended to.
        let kept = if existing.trim().is_empty() || existing.trim() == "[]" {
            String::new()
        } else if existing.ends_with('\n') {
            existing
        } else {
            existing + "\n"
        };
        let text = kept + &lines.join("\n") + "\n";
        std::fs::write(&self.tables_file, text)
            .with_context(|| format!("writing {}", self.tables_file.display()))
    }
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

/// One table's tracking file: the table, and the relationships its foreign
/// keys give it among the tables tracked once this run is done. Nothing else.
fn tracking_file(table: &TableInfo, catalog: &Catalog, tracked_after: &BTreeSet<String>) -> Value {
    let names = relationship_names(table, catalog, tracked_after);
    let mut document = Mapping::new();
    document.insert("table".into(), qualified(&table.schema, &table.name));

    let mut objects = Vec::new();
    for (fk, name) in sorted_foreign_keys(table).into_iter().zip(&names.objects) {
        let Some(name) = name else { continue };
        let mut using = Mapping::new();
        let columns: Vec<String> = fk.column_mapping.keys().cloned().collect();
        using.insert("foreign_key_constraint_on".into(), columns_value(&columns));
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
        let mut using = Mapping::new();
        using.insert(
            "foreign_key_constraint_on".into(),
            Value::Mapping(constraint),
        );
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

/// Names that are the same every run: an object relationship is the foreign
/// key's column without `_id` (else the table it points at), an array
/// relationship the referencing table's plural; a name that would clash with
/// a column or an earlier relationship becomes `<base>_by_<columns>`.
fn relationship_names<'a>(
    table: &'a TableInfo,
    catalog: &'a Catalog,
    tracked_after: &BTreeSet<String>,
) -> RelationshipNames<'a> {
    let mut taken: BTreeSet<String> = table.columns.iter().map(|c| c.name.clone()).collect();
    let mut unique = |base: String, columns: &[String]| -> String {
        let mut name = base.clone();
        if taken.contains(&name) {
            name = format!("{base}_by_{}", columns.join("_"));
        }
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{base}_by_{}_{n}", columns.join("_"));
            n += 1;
        }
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
        let base = match columns.as_slice() {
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
    let key = format!("{}.{}", table.schema, table.name);
    let mut arrays = Vec::new();
    for referencing in catalog.tables.values() {
        let referencing_key = format!("{}.{}", referencing.schema, referencing.name);
        if !tracked_after.contains(&referencing_key) {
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
            catalog
                .tables
                .insert(format!("{}.{}", table.schema, table.name), table);
        }
        catalog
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
        let order = tracking_file(&catalog.tables["public.order"], &catalog, &all);
        let customer = tracking_file(&catalog.tables["public.customer"], &catalog, &all);
        insta::assert_yaml_snapshot!("introspect_order", order);
        insta::assert_yaml_snapshot!("introspect_customer", customer);
    }

    #[test]
    fn a_name_that_clashes_with_a_column_or_another_relationship_says_which_column() {
        // `shipped_by` is a column, and two keys point at the same table.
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
        let names = relationship_names(&catalog.tables["public.parcel"], &catalog, &all);
        assert_eq!(
            names.objects,
            vec![
                Some("person_by_sender".to_string()),
                Some("person_by_recipient".to_string())
            ]
        );
        let names = relationship_names(&catalog.tables["public.person"], &catalog, &all);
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
        let document = tracking_file(&catalog.tables["public.order"], &catalog, &only_order);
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
        let line = tracking_file(&catalog.tables["public.line"], &catalog, &all);
        let variant = tracking_file(&catalog.tables["public.variant"], &catalog, &all);
        insta::assert_yaml_snapshot!("introspect_composite_line", line);
        insta::assert_yaml_snapshot!("introspect_composite_variant", variant);
    }
}
