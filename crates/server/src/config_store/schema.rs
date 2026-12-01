//! The declared schema (spec 022 phase 4): a table whose file lists its
//! `columns` is owned by the configuration, and the applier makes the database
//! match it. This first part takes only steps that cannot hurt what is being
//! served — create a table, add a column, let a column be empty — and refuses
//! every other difference with what it would take, so nothing is changed
//! silently and nothing a serving release reads is taken away.

use std::collections::HashMap;

use anyhow::Context;
use donat_metadata::{DeclaredColumn, TableEntry};

/// A column as the database has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveColumn {
    pub name: String,
    /// `pg_catalog.format_type`: `integer`, `character varying(80)`, …
    pub data_type: String,
    pub nullable: bool,
}

/// A schema, table, column name the plan writes into a statement.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 63
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first == '_')
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

fn ident(name: &str) -> String {
    format!("\"{name}\"")
}

/// The declared type as Postgres writes it back (`format_type`), or why it is
/// not one the configuration declares.
pub fn canonical_type(declared: &str) -> Result<String, String> {
    let lowered = declared.trim().to_ascii_lowercase();
    let compact: String = lowered.split_whitespace().collect::<Vec<_>>().join(" ");
    let simple = match compact.as_str() {
        "text" => Some("text"),
        "integer" | "int" | "int4" => Some("integer"),
        "bigint" | "int8" => Some("bigint"),
        "smallint" | "int2" => Some("smallint"),
        "boolean" | "bool" => Some("boolean"),
        "uuid" => Some("uuid"),
        "jsonb" => Some("jsonb"),
        "date" => Some("date"),
        "timestamptz" | "timestamp with time zone" => Some("timestamp with time zone"),
        "double precision" | "float8" => Some("double precision"),
        "numeric" => Some("numeric"),
        _ => None,
    };
    if let Some(simple) = simple {
        return Ok(simple.to_string());
    }
    let digits = |inside: &str| {
        inside
            .split(',')
            .map(|part| {
                part.trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0 && *n <= 10_000)
            })
            .collect::<Option<Vec<u32>>>()
    };
    if let Some(inside) = compact
        .strip_prefix("numeric(")
        .or_else(|| compact.strip_prefix("decimal("))
        .and_then(|rest| rest.strip_suffix(')'))
        && let Some(parts) = digits(inside)
        && (parts.len() == 1 || (parts.len() == 2 && parts[1] <= parts[0]))
    {
        return Ok(format!(
            "numeric({})",
            parts
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if let Some(inside) = compact
        .strip_prefix("varchar(")
        .or_else(|| compact.strip_prefix("character varying("))
        .and_then(|rest| rest.strip_suffix(')'))
        && let Some(parts) = digits(inside)
        && parts.len() == 1
    {
        return Ok(format!("character varying({})", parts[0]));
    }
    Err(format!(
        "`{declared}` is not a type a declared column takes: text, integer, bigint, smallint, \
         boolean, uuid, jsonb, date, timestamptz, double precision, numeric, numeric(p,s), varchar(n)"
    ))
}

/// The `DEFAULT` expression for a declared default.
fn default_sql(column: &str, value: &serde_json::Value) -> Result<String, String> {
    use serde_json::Value;
    match value {
        Value::Bool(value) => Ok(value.to_string()),
        Value::Number(number) => Ok(number.to_string()),
        Value::String(text) => Ok(format!("'{}'", text.replace('\'', "''"))),
        Value::Object(object)
            if object.len() == 1
                && matches!(
                    object.get("function").and_then(Value::as_str),
                    Some("now" | "gen_random_uuid" | "current_date")
                ) =>
        {
            let function = object["function"].as_str().unwrap_or_default();
            Ok(if function == "current_date" {
                "CURRENT_DATE".to_string()
            } else {
                format!("{function}()")
            })
        }
        _ => Err(format!(
            "column `{column}`: a default is a literal (text, a number, true or false) or \
             {{ function: now | gen_random_uuid | current_date }}"
        )),
    }
}

/// A column's definition in `CREATE TABLE` or `ADD COLUMN`.
fn column_sql(column: &DeclaredColumn, in_key: bool) -> Result<String, String> {
    if !is_name(&column.name) {
        return Err(format!(
            "`{}` is not a column name: lower-case letters, digits and `_`, starting with a letter or `_`",
            column.name
        ));
    }
    let data_type = canonical_type(&column.column_type)
        .map_err(|e| format!("column `{}`: {e}", column.name))?;
    let mut sql = format!("{} {data_type}", ident(&column.name));
    match column.generated.as_deref() {
        None => {}
        Some("identity") if matches!(data_type.as_str(), "integer" | "bigint" | "smallint") => {
            sql.push_str(" GENERATED BY DEFAULT AS IDENTITY");
        }
        Some(other) => {
            return Err(format!(
                "column `{}`: `generated: {other}` — only `identity`, on an integer type, is declared",
                column.name
            ));
        }
    }
    if let Some(default) = &column.default {
        if column.generated.is_some() {
            return Err(format!(
                "column `{}`: a generated column has no default",
                column.name
            ));
        }
        sql.push_str(&format!(" DEFAULT {}", default_sql(&column.name, default)?));
    }
    if is_required(column, in_key) {
        sql.push_str(" NOT NULL");
    }
    Ok(sql)
}

/// Whether a column never holds an empty value: declared so, generated, or
/// part of the primary key (which Postgres makes required whatever is said).
fn is_required(column: &DeclaredColumn, in_key: bool) -> bool {
    column.required || column.generated.is_some() || in_key
}

/// The statements that make the database hold every owned table of `tables`
/// as declared, given what it holds now (`live`, by schema and table; a table
/// missing from it does not exist). `Err` lists every difference this part
/// of the declared schema does not take.
pub fn plan(
    tables: &[TableEntry],
    live: &HashMap<(String, String), Vec<LiveColumn>>,
) -> Result<Vec<String>, Vec<String>> {
    let mut steps = Vec::new();
    let mut refusals = Vec::new();
    for entry in tables.iter().filter(|entry| !entry.columns.is_empty()) {
        let (schema, name) = (
            entry.table.schema().to_string(),
            entry.table.name().to_string(),
        );
        let qualified = format!("{schema}.{name}");
        if !is_name(&schema) || !is_name(&name) {
            refusals.push(format!(
                "`{qualified}`: a table the configuration creates has a lower-case name, letters, digits and `_`"
            ));
            continue;
        }
        let table_sql = format!("{}.{}", ident(&schema), ident(&name));
        let mut definitions = Vec::new();
        for column in &entry.columns {
            match column_sql(column, entry.primary_key.contains(&column.name)) {
                Ok(sql) => definitions.push((column, sql)),
                Err(problem) => refusals.push(format!("`{qualified}`: {problem}")),
            }
        }
        let mut seen = std::collections::HashSet::new();
        for column in &entry.columns {
            if !seen.insert(column.name.as_str()) {
                refusals.push(format!(
                    "`{qualified}`: column `{}` is declared twice",
                    column.name
                ));
            }
        }
        for key in &entry.primary_key {
            if !entry.columns.iter().any(|column| &column.name == key) {
                refusals.push(format!(
                    "`{qualified}`: primary key column `{key}` is not declared"
                ));
            }
        }
        match live.get(&(schema.clone(), name.clone())) {
            None => {
                let mut body: Vec<String> =
                    definitions.iter().map(|(_, sql)| sql.clone()).collect();
                if !entry.primary_key.is_empty() {
                    body.push(format!(
                        "PRIMARY KEY ({})",
                        entry
                            .primary_key
                            .iter()
                            .map(|key| ident(key))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                steps.push(format!("CREATE SCHEMA IF NOT EXISTS {}", ident(&schema)));
                steps.push(format!("CREATE TABLE {table_sql} ({})", body.join(", ")));
            }
            Some(existing) => {
                for (column, sql) in &definitions {
                    match existing.iter().find(|live| live.name == column.name) {
                        None if column
                            .default
                            .as_ref()
                            .and_then(|default| default.get("function"))
                            .and_then(|function| function.as_str())
                            == Some("gen_random_uuid") =>
                        {
                            refusals.push(format!(
                                "`{qualified}`: column `{}` is added with a default of gen_random_uuid(), which rewrites the whole table under a lock that stops it being served; add it with no default and fill it with a data change",
                                column.name
                            ));
                        }
                        None if column.required
                            && column.default.is_none()
                            && column.generated.is_none() =>
                        {
                            refusals.push(format!(
                                "`{qualified}`: column `{}` is added as required with no default; the rows already there would have no value — give it a default",
                                column.name
                            ));
                        }
                        None => steps.push(format!("ALTER TABLE {table_sql} ADD COLUMN {sql}")),
                        Some(live) => {
                            let declared = canonical_type(&column.column_type).unwrap_or_default();
                            if !declared.is_empty() && live.data_type != declared {
                                refusals.push(format!(
                                    "`{qualified}`: column `{}` is {} in the database and declared {declared}; changing a column's type is not done by the applier yet",
                                    column.name, live.data_type
                                ));
                            }
                            let required =
                                is_required(column, entry.primary_key.contains(&column.name));
                            if required && live.nullable {
                                refusals.push(format!(
                                    "`{qualified}`: column `{}` may be empty in the database and is declared required; making a column required is not done by the applier yet",
                                    column.name
                                ));
                            } else if !required && !live.nullable {
                                steps.push(format!(
                                    "ALTER TABLE {table_sql} ALTER COLUMN {} DROP NOT NULL",
                                    ident(&column.name)
                                ));
                            }
                        }
                    }
                }
                // A column the database has and the declaration does not is
                // left alone: nothing is dropped, so a release from before a
                // column was added still checks, and can be published again.
            }
        }
    }
    if refusals.is_empty() {
        Ok(steps)
    } else {
        Err(refusals)
    }
}

/// The name the applier gives a constraint or an index it makes: the table,
/// the columns, what it is (`key`, `fkey`, `idx`) — Postgres's own spelling
/// for a unique key — shortened with a hash past 63 bytes.
fn object_name(table: &str, columns: &[String], suffix: &str) -> String {
    let name = format!("{table}_{}_{suffix}", columns.join("_"));
    if name.len() <= 63 {
        return name;
    }
    use sha2::Digest;
    let hash = sha2::Sha256::digest(name.as_bytes());
    let short: String = hash
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{}_{short}", &name[..54])
}

/// The unique keys, foreign keys and indexes of every owned table, as the
/// statements that add those the database lacks (`existing` holds the names
/// of the constraints and indexes each table has). A unique key or a foreign
/// key over rows that break it fails when it is added, and the release is
/// refused with what Postgres said; an index is built `CONCURRENTLY` after
/// the publication's transaction.
pub fn keys_plan(
    tables: &[TableEntry],
    existing: &HashMap<(String, String), std::collections::BTreeSet<String>>,
) -> Result<Vec<String>, Vec<String>> {
    let mut steps = Vec::new();
    let mut indexes = Vec::new();
    let mut refusals = Vec::new();
    for entry in tables.iter().filter(|entry| !entry.columns.is_empty()) {
        let (schema, name) = (
            entry.table.schema().to_string(),
            entry.table.name().to_string(),
        );
        let qualified = format!("{schema}.{name}");
        let table_sql = format!("{}.{}", ident(&schema), ident(&name));
        let has = |object: &str| {
            existing
                .get(&(schema.clone(), name.clone()))
                .is_some_and(|names| names.contains(object))
        };
        let declared = |column: &str| entry.columns.iter().any(|c| c.name == column);
        let list = |columns: &[String]| {
            columns
                .iter()
                .map(|c| ident(c))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut unique: Vec<Vec<String>> = entry
            .columns
            .iter()
            .filter(|column| column.unique)
            .map(|column| vec![column.name.clone()])
            .collect();
        unique.extend(entry.unique.iter().cloned());
        for columns in &unique {
            if columns.is_empty() || columns.iter().any(|c| !declared(c)) {
                refusals.push(format!(
                    "`{qualified}`: unique {columns:?} names a column the table does not declare"
                ));
                continue;
            }
            let object = object_name(&name, columns, "key");
            if !has(&object) {
                steps.push(format!(
                    "ALTER TABLE {table_sql} ADD CONSTRAINT {} UNIQUE ({})",
                    ident(&object),
                    list(columns)
                ));
            }
        }
        for column in &entry.columns {
            let Some(reference) = &column.references else {
                continue;
            };
            let (target_schema, target) = reference
                .table
                .split_once('.')
                .unwrap_or(("public", &reference.table));
            if !is_name(target_schema) || !is_name(target) || !is_name(&reference.column) {
                refusals.push(format!(
                    "`{qualified}`: column `{}` references `{}.{}`, which is not a table and column name",
                    column.name, reference.table, reference.column
                ));
                continue;
            }
            let on_delete = match reference.on_delete.as_deref() {
                None | Some("restrict") => "RESTRICT",
                Some("cascade") => "CASCADE",
                Some("set_null") if !column.required => "SET NULL",
                Some("set_null") => {
                    refusals.push(format!(
                        "`{qualified}`: column `{}` is required, so its row cannot be kept with an empty reference (`on_delete: set_null`)",
                        column.name
                    ));
                    continue;
                }
                Some(other) => {
                    refusals.push(format!(
                        "`{qualified}`: column `{}`: `on_delete: {other}` — restrict, cascade or set_null",
                        column.name
                    ));
                    continue;
                }
            };
            let object = object_name(&name, std::slice::from_ref(&column.name), "fkey");
            if !has(&object) {
                steps.push(format!(
                    "ALTER TABLE {table_sql} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {}.{} ({}) ON DELETE {on_delete}",
                    ident(&object),
                    ident(&column.name),
                    ident(target_schema),
                    ident(target),
                    ident(&reference.column)
                ));
            }
        }
        for index in &entry.indexes {
            if index.columns.is_empty() || index.columns.iter().any(|c| !declared(c)) {
                refusals.push(format!(
                    "`{qualified}`: index {:?} names a column the table does not declare",
                    index.columns
                ));
                continue;
            }
            let object = object_name(&name, &index.columns, "idx");
            if !has(&object) {
                indexes.push(format!(
                    "{CONCURRENT_INDEX} {} ON {table_sql} ({})",
                    ident(&object),
                    list(&index.columns)
                ));
            }
        }
    }
    if !refusals.is_empty() {
        return Err(refusals);
    }
    steps.extend(indexes);
    Ok(steps)
}

/// How an index step starts: it runs after the publication's transaction,
/// one statement at a time, and a failure to build one refuses nothing.
const CONCURRENT_INDEX: &str = "CREATE INDEX CONCURRENTLY IF NOT EXISTS";

/// What applying the declared schema came to.
pub enum Applied {
    /// The statements run, in order (none when nothing differed).
    Done(Vec<String>),
    /// What the declaration asks that the applier does not take.
    Refused(Vec<String>),
    /// Nothing about the release: a lock not granted in time, a deadlock, a
    /// connection lost. Nothing was changed; it is tried again.
    Retry(String),
}

/// Whether a failed statement is the database's moment rather than the
/// release's fault.
fn is_passing(error: &tokio_postgres::Error) -> bool {
    use tokio_postgres::error::SqlState;
    match error.code() {
        Some(code) => [
            SqlState::LOCK_NOT_AVAILABLE,
            SqlState::T_R_DEADLOCK_DETECTED,
            SqlState::T_R_SERIALIZATION_FAILURE,
            SqlState::QUERY_CANCELED,
            SqlState::ADMIN_SHUTDOWN,
            SqlState::CANNOT_CONNECT_NOW,
        ]
        .contains(code),
        None => true,
    }
}

/// Read what the database holds of the owned tables and plan, changing
/// nothing: `Done` carries the statements [`execute`] runs.
pub async fn plan_for(database_url: &str, tables: &[TableEntry]) -> anyhow::Result<Applied> {
    let owned: Vec<&TableEntry> = tables
        .iter()
        .filter(|entry| !entry.columns.is_empty())
        .collect();
    if owned.is_empty() {
        return Ok(Applied::Done(Vec::new()));
    }
    let client = super::db::connect(database_url).await?;
    let mut live: HashMap<(String, String), Vec<LiveColumn>> = HashMap::new();
    let mut existing: HashMap<(String, String), std::collections::BTreeSet<String>> =
        HashMap::new();
    for entry in &owned {
        let (schema, name) = (
            entry.table.schema().to_string(),
            entry.table.name().to_string(),
        );
        let rows = client
            .query(
                "SELECT a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod), NOT a.attnotnull
                   FROM pg_catalog.pg_attribute a
                   JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
                   JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                  WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped
                  ORDER BY a.attnum",
                &[&schema, &name],
            )
            .await
            .context("reading the database's tables")?;
        let exists = client
            .query_opt(
                "SELECT c.relkind IN ('r', 'p') FROM pg_catalog.pg_class c
                   JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                  WHERE n.nspname = $1 AND c.relname = $2",
                &[&schema, &name],
            )
            .await?
            .map(|row| row.get::<_, bool>(0));
        if exists == Some(false) {
            return Ok(Applied::Refused(vec![format!(
                "`{schema}.{name}` is in the database and is not a table (a view or a sequence); the configuration declares tables"
            )]));
        }
        if exists == Some(true) {
            let names = client
                .query(
                    "SELECT con.conname FROM pg_catalog.pg_constraint con
                       JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
                       JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                      WHERE n.nspname = $1 AND c.relname = $2
                     UNION
                     SELECT indexname FROM pg_catalog.pg_indexes WHERE schemaname = $1 AND tablename = $2",
                    &[&schema, &name],
                )
                .await?;
            existing.insert(
                (schema.clone(), name.clone()),
                names.iter().map(|row| row.get(0)).collect(),
            );
            live.insert(
                (schema, name),
                rows.iter()
                    .map(|row| LiveColumn {
                        name: row.get(0),
                        data_type: row.get(1),
                        nullable: row.get(2),
                    })
                    .collect(),
            );
        }
    }
    let owned: Vec<TableEntry> = owned.into_iter().cloned().collect();
    Ok(match (plan(&owned, &live), keys_plan(&owned, &existing)) {
        (Ok(mut steps), Ok(keys)) => {
            steps.extend(keys);
            Applied::Done(steps)
        }
        (Err(mut refusals), Err(more)) => {
            refusals.extend(more);
            Applied::Refused(refusals)
        }
        (Err(refusals), _) | (_, Err(refusals)) => Applied::Refused(refusals),
    })
}

/// Run planned statements in one transaction: all of them, or none.
pub async fn execute(database_url: &str, steps: &[String]) -> anyhow::Result<Applied> {
    if steps.is_empty() {
        return Ok(Applied::Done(Vec::new()));
    }
    let mut client = super::db::connect(database_url).await?;
    let transaction = client.transaction().await?;
    transaction
        .batch_execute("SET LOCAL lock_timeout = '5s'")
        .await?;
    let (indexes, steps): (Vec<&String>, Vec<&String>) = steps
        .iter()
        .partition(|step| step.starts_with(CONCURRENT_INDEX));
    for step in &steps {
        if let Err(error) = transaction.batch_execute(step).await {
            return Ok(if is_passing(&error) {
                Applied::Retry(format!("`{step}`: {error}"))
            } else {
                Applied::Refused(vec![format!("`{step}` failed: {error}")])
            });
        }
    }
    if let Err(error) = transaction.commit().await {
        return Ok(Applied::Retry(format!("committing the schema: {error}")));
    }
    let mut done: Vec<String> = steps.into_iter().cloned().collect();
    // Each index on its own, outside a transaction, without blocking writes.
    // One that fails to build is dropped, not kept INVALID; the release is
    // still applied — no query's correctness needs an index.
    for step in indexes {
        match client.batch_execute(step).await {
            Ok(()) => done.push(step.clone()),
            Err(error) => {
                let name = step
                    .trim_start_matches(CONCURRENT_INDEX)
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                tracing::warn!(%error, index = %name, "an index was not built; it is dropped and built again on the next release");
                let _ = client
                    .batch_execute(&format!("DROP INDEX CONCURRENTLY IF EXISTS {name}"))
                    .await;
            }
        }
    }
    Ok(Applied::Done(done))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(yaml: &str) -> TableEntry {
        serde_yaml::from_str(yaml).unwrap()
    }

    fn live(columns: &[(&str, &str, bool)]) -> HashMap<(String, String), Vec<LiveColumn>> {
        HashMap::from([(
            ("public".to_string(), "pets".to_string()),
            columns
                .iter()
                .map(|(name, data_type, nullable)| LiveColumn {
                    name: name.to_string(),
                    data_type: data_type.to_string(),
                    nullable: *nullable,
                })
                .collect(),
        )])
    }

    const PETS: &str = "
table: { schema: public, name: pets }
columns:
  - { name: id, type: bigint, generated: identity }
  - { name: name, type: text, required: true }
  - { name: price, type: 'numeric(10, 2)', default: 0 }
  - { name: born, type: timestamptz, default: { function: now } }
primary_key: [id]
";

    #[test]
    fn a_table_the_database_lacks_is_created_as_declared() {
        let steps = plan(&[table(PETS)], &HashMap::new()).unwrap();
        assert_eq!(
            steps,
            [
                r#"CREATE SCHEMA IF NOT EXISTS "public""#,
                r#"CREATE TABLE "public"."pets" ("id" bigint GENERATED BY DEFAULT AS IDENTITY NOT NULL, "name" text NOT NULL, "price" numeric(10,2) DEFAULT 0, "born" timestamp with time zone DEFAULT now(), PRIMARY KEY ("id"))"#,
            ]
        );
    }

    #[test]
    fn a_table_as_declared_needs_nothing_and_a_new_column_is_added() {
        let same = live(&[
            ("id", "bigint", false),
            ("name", "text", false),
            ("price", "numeric(10,2)", true),
            ("born", "timestamp with time zone", true),
        ]);
        assert_eq!(plan(&[table(PETS)], &same).unwrap(), Vec::<String>::new());
        let older = live(&[("id", "bigint", false), ("name", "text", false)]);
        assert_eq!(
            plan(&[table(PETS)], &older).unwrap(),
            [
                r#"ALTER TABLE "public"."pets" ADD COLUMN "price" numeric(10,2) DEFAULT 0"#,
                r#"ALTER TABLE "public"."pets" ADD COLUMN "born" timestamp with time zone DEFAULT now()"#,
            ]
        );
    }

    #[test]
    fn what_would_hurt_the_rows_or_the_serving_release_is_refused_with_why() {
        let refusals = plan(
            &[table(PETS)],
            &live(&[
                ("id", "integer", false),
                ("name", "text", true),
                ("price", "numeric(10,2)", true),
                ("born", "timestamp with time zone", true),
                ("legacy", "text", true),
            ]),
        )
        .unwrap_err();
        assert_eq!(refusals.len(), 2, "{refusals:?}");
        assert!(refusals[0].contains("column `id` is integer in the database and declared bigint"));
        assert!(
            refusals[1]
                .contains("column `name` may be empty in the database and is declared required")
        );
        // `legacy`, in the database and not declared, is left alone.

        let required = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: id, type: bigint }\n  - { name: tag, type: text, required: true }\n",
        );
        let refusals = plan(&[required], &live(&[("id", "bigint", true)])).unwrap_err();
        assert!(
            refusals[0].contains("added as required with no default"),
            "{refusals:?}"
        );
    }

    #[test]
    fn a_key_column_is_required_whatever_it_says_and_stays_so() {
        let keyed = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: id, type: uuid, default: { function: gen_random_uuid } }\nprimary_key: [id]\n",
        );
        let created = plan(std::slice::from_ref(&keyed), &HashMap::new()).unwrap();
        assert!(
            created[1].contains(r#""id" uuid DEFAULT gen_random_uuid() NOT NULL"#),
            "{created:?}"
        );
        assert_eq!(
            plan(&[keyed], &live(&[("id", "uuid", false)])).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_column_that_would_rewrite_the_table_is_not_added() {
        let with_uuid = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: id, type: bigint }\n  - { name: tag, type: uuid, default: { function: gen_random_uuid } }\n",
        );
        let refusals = plan(&[with_uuid], &live(&[("id", "bigint", true)])).unwrap_err();
        assert!(
            refusals[0].contains("rewrites the whole table"),
            "{refusals:?}"
        );
    }

    #[test]
    fn unique_keys_foreign_keys_and_indexes_are_added_once() {
        let orders = table(
            "table: { schema: public, name: orders }
columns:
  - { name: id, type: bigint, generated: identity }
  - { name: number, type: text, required: true, unique: true }
  - { name: pet_id, type: bigint, references: { table: pets, column: id, on_delete: cascade } }
  - { name: placed, type: date }
primary_key: [id]
unique: [[pet_id, placed]]
indexes:
  - { columns: [placed] }
",
        );
        let steps = keys_plan(std::slice::from_ref(&orders), &HashMap::new()).unwrap();
        assert_eq!(
            steps,
            [
                r#"ALTER TABLE "public"."orders" ADD CONSTRAINT "orders_number_key" UNIQUE ("number")"#,
                r#"ALTER TABLE "public"."orders" ADD CONSTRAINT "orders_pet_id_placed_key" UNIQUE ("pet_id", "placed")"#,
                r#"ALTER TABLE "public"."orders" ADD CONSTRAINT "orders_pet_id_fkey" FOREIGN KEY ("pet_id") REFERENCES "public"."pets" ("id") ON DELETE CASCADE"#,
                r#"CREATE INDEX CONCURRENTLY IF NOT EXISTS "orders_placed_idx" ON "public"."orders" ("placed")"#,
            ]
        );
        let there = HashMap::from([(
            ("public".to_string(), "orders".to_string()),
            [
                "orders_number_key",
                "orders_pet_id_placed_key",
                "orders_pet_id_fkey",
                "orders_placed_idx",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        )]);
        assert_eq!(keys_plan(&[orders], &there).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_key_over_an_undeclared_column_or_an_impossible_delete_is_refused() {
        let bad = table(
            "table: { schema: public, name: orders }
columns:
  - { name: pet_id, type: bigint, required: true, references: { table: pets, column: id, on_delete: set_null } }
unique: [[nope]]
indexes:
  - { columns: [missing] }
",
        );
        let refusals = keys_plan(&[bad], &HashMap::new()).unwrap_err();
        assert_eq!(refusals.len(), 3, "{refusals:?}");
        assert!(refusals.iter().any(|r| r.contains("set_null")));
        assert!(object_name(&"t".repeat(40), &["c".repeat(40)], "key").len() <= 63);
    }

    #[test]
    fn types_names_and_defaults_are_checked_before_any_statement() {
        assert_eq!(
            canonical_type("VARCHAR(80)").unwrap(),
            "character varying(80)"
        );
        assert_eq!(canonical_type("int").unwrap(), "integer");
        assert!(canonical_type("text; drop table x").is_err());
        assert!(canonical_type("numeric(2,5)").is_err());
        let bad = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: \"a b\", type: text }\n  - { name: c, type: money }\n  - { name: d, type: text, default: { function: pg_sleep } }\n",
        );
        let refusals = plan(&[bad], &HashMap::new()).unwrap_err();
        assert_eq!(refusals.len(), 3, "{refusals:?}");
        assert_eq!(
            default_sql("d", &serde_json::json!("it's")).unwrap(),
            "'it''s'"
        );
    }
}
