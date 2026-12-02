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

/// Whether a column of type `live` can take `declared` with every value it
/// holds unchanged: a wider integer, a longer or unbounded `varchar`, a
/// `numeric` with more digits before the point (the same after it), or an
/// unbounded `numeric`.
pub fn widens(live: &str, declared: &str) -> bool {
    let integer = |t: &str| match t {
        "smallint" => Some(2),
        "integer" => Some(4),
        "bigint" => Some(8),
        _ => None,
    };
    let varchar = |t: &str| {
        t.strip_prefix("character varying(")
            .and_then(|rest| rest.strip_suffix(')'))
            .and_then(|n| n.parse::<u32>().ok())
    };
    let numeric = |t: &str| {
        let inside = t.strip_prefix("numeric(")?.strip_suffix(')')?;
        let mut parts = inside.split(',').map(|n| n.trim().parse::<u32>().ok());
        let precision = parts.next()??;
        let scale = parts.next().unwrap_or(Some(0))?;
        Some((precision, scale))
    };
    if let (Some(from), Some(to)) = (integer(live), integer(declared)) {
        return to > from;
    }
    if integer(live).is_some() && declared == "numeric" {
        return true;
    }
    if let Some(from) = varchar(live) {
        return declared == "text" || varchar(declared).is_some_and(|to| to >= from);
    }
    if let Some((precision, scale)) = numeric(live) {
        return declared == "numeric"
            || numeric(declared).is_some_and(|(p, s)| s == scale && p >= precision);
    }
    false
}

/// Whether a step makes a column required: a contract step, made once the
/// release that declares it required is served (the release before may
/// still insert rows without it), and counted at the check without being
/// made ([`count_only`]).
pub fn makes_required(step: &str) -> bool {
    step.starts_with("DO $donat$ DECLARE empty bigint;") && step.contains(" SET NOT NULL;")
}

/// A step that makes a column required, as the count alone: refuses with the
/// number of rows without a value, makes nothing.
pub fn count_only(step: &str) -> Option<String> {
    if !makes_required(step) {
        return None;
    }
    let (counted, _) = step.rsplit_once("END IF; ")?;
    Some(format!("{counted}END IF; END $donat$"))
}

/// Above how many rows a type that rewrites the table is not changed in
/// place: the rewrite holds the table locked, so it is not served, for as
/// long as it takes.
pub const REWRITE_ROWS: i64 = 100_000;

/// The SQLSTATE a column made required raises while a row has no value in it.
pub const ROWS_WITHOUT_A_VALUE: &str = "DN002";

/// Make a column required, in one statement that counts the rows without a
/// value and refuses, saying how many, unless there are none.
fn made_required(schema: &str, name: &str, column: &str) -> String {
    let table = format!("{}.{}", ident(schema), ident(name));
    format!(
        "DO $donat$ DECLARE empty bigint; BEGIN \
         SELECT count(*) INTO empty FROM {table} WHERE {col} IS NULL; \
         IF empty > 0 THEN RAISE EXCEPTION USING ERRCODE = '{ROWS_WITHOUT_A_VALUE}', \
         MESSAGE = format('%s rows of {name} have no value in {column}; give them one with a data change first', empty); \
         END IF; ALTER TABLE {table} ALTER COLUMN {col} SET NOT NULL; END $donat$",
        col = ident(column)
    )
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
                steps.push(format!("COMMENT ON TABLE {table_sql} IS '{OWNED_MARK}'"));
            }
            Some(existing) => {
                for (column, sql) in &definitions {
                    // Renamed: the old column is in the database and the new
                    // one is not. Expand: add the new one and copy the values;
                    // the old one stays until a release drops it.
                    let renamed = column.renamed_from.as_ref().and_then(|old| {
                        existing
                            .iter()
                            .find(|live| &live.name == old)
                            .filter(|_| !existing.iter().any(|live| live.name == column.name))
                    });
                    if let Some(old) = renamed {
                        let declared = canonical_type(&column.column_type).unwrap_or_default();
                        if !is_name(&old.name) {
                            refusals.push(format!(
                                "`{qualified}`: column `{}` is renamed from `{}`, which is not a column name the configuration renames",
                                column.name, old.name
                            ));
                        } else if column.generated.is_some()
                            || is_required(column, entry.primary_key.contains(&column.name))
                        {
                            refusals.push(format!(
                                "`{qualified}`: column `{}` is renamed from `{}` and declared required or generated; the release that renames a column keeps it optional, as the release being served writes only the old one",
                                column.name, old.name
                            ));
                        } else if old.data_type != declared {
                            refusals.push(format!(
                                "`{qualified}`: column `{}` is renamed from `{}`, which is {} in the database and declared {declared}; a rename keeps the type",
                                column.name, old.name, old.data_type
                            ));
                        } else {
                            let default = match &column.default {
                                Some(value) => match default_sql(&column.name, value) {
                                    Ok(sql) => format!(" DEFAULT {sql}"),
                                    Err(problem) => {
                                        refusals.push(format!("`{qualified}`: {problem}"));
                                        continue;
                                    }
                                },
                                None => String::new(),
                            };
                            steps.push(format!(
                                "ALTER TABLE {table_sql} ADD COLUMN {} {declared}{default}",
                                ident(&column.name)
                            ));
                            // After the transaction: rows are copied under row
                            // locks, not under the lock that adds the column.
                            steps.push(format!(
                                "{COPY_VALUES} {table_sql} SET {} = {}",
                                ident(&column.name),
                                ident(&old.name)
                            ));
                        }
                        continue;
                    }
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
                                if widens(&live.data_type, &declared) {
                                    // Every value the column holds is one the
                                    // new type holds as it is.
                                    steps.push(format!(
                                        "ALTER TABLE {table_sql} ALTER COLUMN {} TYPE {declared}",
                                        ident(&column.name)
                                    ));
                                } else {
                                    refusals.push(format!(
                                        "`{qualified}`: column `{}` is {} in the database and declared {declared}, which does not hold every value it may hold; add a column of the new type that is renamed_from it (the values are copied), and drop the old one once it is not served",
                                        column.name, live.data_type
                                    ));
                                }
                            }
                            let required =
                                is_required(column, entry.primary_key.contains(&column.name));
                            if required && live.nullable {
                                // Required from now on: refused, with the
                                // count, while a row has no value — checked
                                // and made in one statement.
                                steps.push(made_required(&schema, &name, &column.name));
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

/// A literal of a check, rendered: a number as it is, a string quoted.
fn check_literal(value: &serde_json::Value) -> Result<String, String> {
    match value {
        serde_json::Value::Number(number) => Ok(number.to_string()),
        serde_json::Value::String(text) => Ok(format!("'{}'", text.replace('\'', "''"))),
        other => Err(format!("`{other}` is neither a number nor text")),
    }
}

/// A column's check as the applier marks it and as the SQL it adds: built
/// from the declared bounds only, never from text the declaration wrote.
pub fn check_expression(
    column: &str,
    check: &donat_metadata::ColumnCheck,
) -> Result<(String, String), String> {
    let name = ident(column);
    let mut parts = Vec::new();
    let mut spec = Vec::new();
    if let Some(min) = &check.min {
        parts.push(format!("{name} >= {min}"));
        spec.push(format!("min {min}"));
    }
    if let Some(max) = &check.max {
        parts.push(format!("{name} <= {max}"));
        spec.push(format!("max {max}"));
    }
    if let Some(min) = check.min_length {
        parts.push(format!("char_length({name}) >= {min}"));
        spec.push(format!("min_length {min}"));
    }
    if let Some(max) = check.max_length {
        parts.push(format!("char_length({name}) <= {max}"));
        spec.push(format!("max_length {max}"));
    }
    if let Some(values) = &check.one_of {
        if values.is_empty() {
            return Err(format!("column `{column}`: `one_of` names no value"));
        }
        let rendered = values
            .iter()
            .map(check_literal)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|problem| format!("column `{column}`: one_of: {problem}"))?;
        parts.push(format!("{name} IN ({})", rendered.join(", ")));
        spec.push(format!("one_of {}", rendered.join(" ")));
    }
    if parts.is_empty() {
        return Err(format!(
            "column `{column}`: `check` says nothing (min, max, min_length, max_length, one_of)"
        ));
    }
    Ok((
        format!("check {column}: {}", spec.join(", ")),
        parts.join(" AND "),
    ))
}

/// The columns a release drops, as the statements that drop them, and what
/// is worth saying on the release. A column the release being served still
/// names anywhere (`serving`, from [`names_used`]) is kept for now and
/// dropped by the next release; one the published release itself names, one
/// whose name the configuration does not write, a drop on a tracked table, or
/// a count that is not the one confirmed is refused.
pub fn drop_plan(
    tables: &[TableEntry],
    live: &HashMap<(String, String), Vec<LiveColumn>>,
    counts: &HashMap<(String, String, String), i64>,
    serving: Option<&str>,
    publishing: &str,
) -> Result<(Vec<String>, Vec<String>), Vec<String>> {
    let mut steps = Vec::new();
    let mut notes = Vec::new();
    let mut refusals = Vec::new();
    let named = |text: &str, column: &str| text.contains(&format!("\"{column}\""));
    for entry in tables.iter().filter(|entry| !entry.drop_columns.is_empty()) {
        let (schema, name) = (
            entry.table.schema().to_string(),
            entry.table.name().to_string(),
        );
        let qualified = format!("{schema}.{name}");
        if entry.columns.is_empty() {
            refusals.push(format!(
                "`{qualified}`: columns are dropped from a table the configuration owns — this one declares no columns"
            ));
            continue;
        }
        let Some(existing) = live.get(&(schema.clone(), name.clone())) else {
            continue;
        };
        for dropped in &entry.drop_columns {
            let column = &dropped.name;
            if !existing.iter().any(|live| &live.name == column) {
                continue;
            }
            if !is_name(column) {
                refusals.push(format!(
                    "`{qualified}`: `{column}` is not a column name the configuration drops"
                ));
                continue;
            }
            if named(publishing, column) {
                refusals.push(format!(
                    "`{qualified}`: the release names column `{column}`, which it drops; take it out of the declaration, the grants and every rule that names it"
                ));
                continue;
            }
            let values = counts
                .get(&(schema.clone(), name.clone(), column.clone()))
                .copied()
                .unwrap_or(0);
            if values != dropped.confirm {
                refusals.push(format!(
                    "`{qualified}`: dropping column `{column}` destroys {values} values; to drop it, confirm {values}"
                ));
                continue;
            }
            if serving.is_some_and(|serving| named(serving, column)) {
                notes.push(format!(
                    "`{qualified}`: column `{column}` is dropped once this release is served — the release being served still names it"
                ));
                continue;
            }
            steps.push(guarded_drop(
                &schema,
                &name,
                &format!("count({})", ident(column)),
                values,
                None,
                &format!(
                    "ALTER TABLE {}.{} DROP COLUMN {}",
                    ident(&schema),
                    ident(&name),
                    ident(column)
                ),
            ));
        }
    }
    if refusals.is_empty() {
        Ok((steps, notes))
    } else {
        Err(refusals)
    }
}

/// What a table already has of what the applier makes: its constraints, with
/// the declaration the applier wrote on each it made (`COMMENT ON
/// CONSTRAINT`), and its indexes, with whether each is valid.
#[derive(Debug, Default, Clone)]
pub struct Existing {
    pub constraints: std::collections::BTreeMap<String, Option<String>>,
    pub indexes: std::collections::BTreeMap<String, bool>,
}

/// How the applier marks a constraint it made with what it was declared as.
fn mark(spec: &str) -> String {
    format!("donat: {spec}")
}

/// The unique keys, foreign keys and indexes of every owned table, as the
/// statements that add those the database lacks: every unique key first, then
/// every foreign key (one may point at a column another table makes unique),
/// then the indexes. A key the applier made and the release now declares
/// differently is refused — keys are not changed in place. A key over rows
/// that break it fails when it is added, and the release is refused with what
/// Postgres said; an index is built `CONCURRENTLY` after the publication's
/// transaction, and one left invalid by an earlier failure is dropped first.
pub fn keys_plan(
    tables: &[TableEntry],
    existing: &HashMap<(String, String), Existing>,
) -> Result<Vec<String>, Vec<String>> {
    let mut uniques = Vec::new();
    let mut validations = Vec::new();
    let mut foreign = Vec::new();
    let mut indexes = Vec::new();
    let mut refusals = Vec::new();
    // Constraint and index names share a schema's namespace.
    let mut taken: HashMap<(String, String), String> = HashMap::new();
    for entry in tables {
        let (schema, name) = (
            entry.table.schema().to_string(),
            entry.table.name().to_string(),
        );
        let qualified = format!("{schema}.{name}");
        if entry.columns.is_empty() {
            if !entry.unique.is_empty() || !entry.indexes.is_empty() {
                refusals.push(format!(
                    "`{qualified}`: unique keys and indexes are declared on a table the configuration owns — this one declares no columns, so its shape is the database's"
                ));
            }
            continue;
        }
        let table_sql = format!("{}.{}", ident(&schema), ident(&name));
        let here = existing.get(&(schema.clone(), name.clone()));
        let mut claim = |object: &str, refusals: &mut Vec<String>| match taken
            .insert((schema.clone(), object.to_string()), qualified.clone())
        {
            Some(other) => {
                refusals.push(format!(
                        "`{qualified}`: `{object}` is the name of another key or index of `{other}`; rename a column so the two differ"
                    ));
                false
            }
            None => true,
        };
        // A key the applier made, declared now as `spec`: nothing to do when it
        // matches, a refusal when it does not; absent, the statements to add it.
        let constraint = |object: &str,
                          spec: String,
                          add: String,
                          out: &mut Vec<String>,
                          refusals: &mut Vec<String>| {
            match here.and_then(|existing| existing.constraints.get(object)) {
                Some(Some(marked)) if *marked != mark(&spec) => refusals.push(format!(
                    "`{qualified}`: `{object}` is `{}` in the database and declared `{spec}`; changing a key is not done by the applier yet",
                    marked.trim_start_matches("donat: ")
                )),
                // Made by the applier as declared, or made by hand: left alone.
                Some(_) => {}
                None => {
                    out.push(add);
                    out.push(format!(
                        "COMMENT ON CONSTRAINT {} ON {table_sql} IS '{}'",
                        ident(object),
                        mark(&spec).replace('\'', "''")
                    ));
                }
            }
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
            if !claim(&object, &mut refusals) {
                continue;
            }
            constraint(
                &object,
                format!("unique ({})", columns.join(", ")),
                format!(
                    "ALTER TABLE {table_sql} ADD CONSTRAINT {} UNIQUE ({})",
                    ident(&object),
                    list(columns)
                ),
                &mut uniques,
                &mut refusals,
            );
        }
        for column in &entry.columns {
            let Some(check) = &column.check else {
                continue;
            };
            match check_expression(&column.name, check) {
                Err(problem) => refusals.push(format!("`{qualified}`: {problem}")),
                Ok((spec, expression)) => {
                    let object = object_name(&name, std::slice::from_ref(&column.name), "check");
                    if !claim(&object, &mut refusals) {
                        continue;
                    }
                    if here.is_none_or(|existing| !existing.constraints.contains_key(&object)) {
                        // Validated after the transaction, under a lock that
                        // lets the table be read and written meanwhile.
                        validations.push(format!(
                            "ALTER TABLE {table_sql} VALIDATE CONSTRAINT {}",
                            ident(&object)
                        ));
                    }
                    constraint(
                        &object,
                        spec,
                        format!(
                            "ALTER TABLE {table_sql} ADD CONSTRAINT {} CHECK ({expression}) NOT VALID",
                            ident(&object)
                        ),
                        &mut uniques,
                        &mut refusals,
                    );
                }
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
            let required = is_required(column, entry.primary_key.contains(&column.name));
            let on_delete = match reference.on_delete.as_deref() {
                None | Some("restrict") => "RESTRICT",
                Some("cascade") => "CASCADE",
                Some("set_null") if !required => "SET NULL",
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
            if !claim(&object, &mut refusals) {
                continue;
            }
            constraint(
                &object,
                format!(
                    "{} references {target_schema}.{target} ({}) on delete {}",
                    column.name,
                    reference.column,
                    on_delete.to_ascii_lowercase()
                ),
                format!(
                    "ALTER TABLE {table_sql} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {}.{} ({}) ON DELETE {on_delete}",
                    ident(&object),
                    ident(&column.name),
                    ident(target_schema),
                    ident(target),
                    ident(&reference.column)
                ),
                &mut foreign,
                &mut refusals,
            );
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
            if !claim(&object, &mut refusals) {
                continue;
            }
            match here.and_then(|existing| existing.indexes.get(&object)) {
                Some(true) => {}
                found => {
                    if found == Some(&false) {
                        indexes.push(format!(
                            "{DROP_INDEX} {}.{}",
                            ident(&schema),
                            ident(&object)
                        ));
                    }
                    indexes.push(format!(
                        "{CONCURRENT_INDEX} {} ON {table_sql} ({})",
                        ident(&object),
                        list(&index.columns)
                    ));
                }
            }
        }
    }
    if !refusals.is_empty() {
        return Err(refusals);
    }
    uniques.extend(foreign);
    uniques.extend(validations);
    uniques.extend(indexes);
    Ok(uniques)
}

/// How an index step starts: it runs after the publication's transaction,
/// one statement at a time, and a failure to build one refuses nothing.
const CONCURRENT_INDEX: &str = "CREATE INDEX CONCURRENTLY IF NOT EXISTS";
/// An index left invalid, dropped before it is built again.
const DROP_INDEX: &str = "DROP INDEX CONCURRENTLY IF EXISTS";
/// Values copied into a renamed column, after the transaction.
const COPY_VALUES: &str = "UPDATE";

/// Whether a step runs after the publication's transaction.
fn after_commit(step: &str) -> bool {
    step.starts_with(CONCURRENT_INDEX)
        || step.starts_with(DROP_INDEX)
        || step.starts_with(&format!("{COPY_VALUES} "))
        || step.contains(" VALIDATE CONSTRAINT ")
}

/// Whether a step destroys data: run last, after the release is checked.
pub fn destroys(step: &str) -> bool {
    step.starts_with(GUARDED)
}

/// How a destructive step starts: one statement that locks the table, counts
/// again what the editor confirmed, and drops only if it is still that — so
/// nothing written between the count and the drop is destroyed unconfirmed.
const GUARDED: &str = "DO $donat$ BEGIN LOCK TABLE ";

/// The SQLSTATE a guarded drop raises when the table changed since it was
/// counted: the release is refused (or, finishing a drop, the table kept).
pub const CHANGED_SINCE_COUNTED: &str = "DN001";

/// A drop that holds only if `measure` of `schema.name` is still `expected`
/// (and, for a table, it still carries `mark`), checked under an exclusive
/// lock in the statement that drops.
fn guarded_drop(
    schema: &str,
    name: &str,
    measure: &str,
    expected: i64,
    mark: Option<&str>,
    drop: &str,
) -> String {
    let table = format!("{}.{}", ident(schema), ident(name));
    let marked = match mark {
        Some(mark) => format!(
            " OR coalesce(obj_description('{table}'::regclass, 'pg_class'), '') <> '{mark}'"
        ),
        None => String::new(),
    };
    format!(
        "{GUARDED}{table} IN ACCESS EXCLUSIVE MODE; \
         IF (SELECT {measure} FROM {table}) <> {expected}{marked} THEN \
         RAISE EXCEPTION USING ERRCODE = '{CHANGED_SINCE_COUNTED}', MESSAGE = '{name} changed since it was counted; confirm again'; \
         END IF; {drop}; END $donat$"
    )
}

/// What the applier writes on a table it made (`COMMENT ON TABLE`): the only
/// tables a release may drop.
pub const OWNED_MARK: &str = "donat: made by the configuration";

/// A table as the metadata spells it, serialized: how a release names one.
fn table_named(schema: &str, name: &str) -> String {
    serde_json::to_string(&serde_json::json!({ "schema": schema, "name": name }))
        .unwrap_or_default()
}

/// The tables a release drops: each made by the configuration, named
/// nowhere in the release, holding the confirmed number of rows — and
/// dropped once the release being served names it no more (`serving`),
/// meanwhile said in a note. `owned` is whether the database carries the
/// applier's mark on it, `rows` how many rows it holds; a table not in
/// `rows` is not there (dropped already).
pub fn table_drop_plan(
    drops: &[donat_metadata::DroppedTable],
    rows: &HashMap<(String, String), (bool, i64)>,
    serving: Option<&str>,
    publishing: &str,
) -> Result<(Vec<String>, Vec<String>), Vec<String>> {
    let mut steps = Vec::new();
    let mut notes = Vec::new();
    let mut refusals = Vec::new();
    for dropped in drops {
        let (schema, name) = (&dropped.schema, &dropped.name);
        if !is_name(schema) || !is_name(name) {
            refusals.push(format!(
                "`{schema}.{name}` is not a table name the configuration drops"
            ));
            continue;
        }
        if publishing.contains(&table_named(schema, name)) {
            refusals.push(format!(
                "the release names table `{schema}.{name}`, which it drops; take it out of the tables and every relationship that names it"
            ));
            continue;
        }
        let Some(&(owned, held)) = rows.get(&(schema.clone(), name.clone())) else {
            continue;
        };
        if !owned {
            refusals.push(format!(
                "`{schema}.{name}` was not made by the configuration, so no release drops it"
            ));
            continue;
        }
        if held != dropped.confirm {
            refusals.push(format!(
                "dropping table `{schema}.{name}` destroys {held} rows; to drop it, confirm {held}"
            ));
            continue;
        }
        if serving.is_some_and(|serving| serving.contains(&table_named(schema, name))) {
            notes.push(format!(
                "table `{schema}.{name}` is dropped once this release is served — the release being served still names it"
            ));
            continue;
        }
        steps.push(guarded_drop(
            schema,
            name,
            "count(*)",
            held,
            Some(OWNED_MARK),
            &format!("DROP TABLE {}.{}", ident(schema), ident(name)),
        ));
    }
    if refusals.is_empty() {
        Ok((steps, notes))
    } else {
        Err(refusals)
    }
}

/// A release's metadata as the text the drop rule searches: every name it
/// uses, but not the columns it drops or the names it renames from.
pub fn names_used(metadata: &donat_metadata::Metadata) -> String {
    let mut metadata = metadata.clone();
    for source in &mut metadata.sources {
        source.drop_tables.clear();
        for table in &mut source.tables {
            table.drop_columns.clear();
            for column in &mut table.columns {
                column.renamed_from = None;
            }
        }
    }
    let value = serde_json::to_value(&metadata).unwrap_or_default();
    // Every table the release refers to, however it spells it (`notes`,
    // `public.notes`, `[public, notes]`, `{schema, name}`), said again in one
    // spelling — what a table drop searches for.
    let mut tables = std::collections::BTreeSet::new();
    tables_referred(&value, &mut tables);
    let mut text = value.to_string();
    for (schema, name) in tables {
        text.push('\n');
        text.push_str(&table_named(&schema, &name));
    }
    text
}

/// Collect the tables a metadata value names under a `table` or
/// `remote_table` key.
fn tables_referred(
    value: &serde_json::Value,
    out: &mut std::collections::BTreeSet<(String, String)>,
) {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "table" || key == "remote_table" {
                    let named = match inner {
                        Value::String(text) => Some(match text.split_once('.') {
                            Some((schema, name)) => (schema.to_string(), name.to_string()),
                            None => ("public".to_string(), text.clone()),
                        }),
                        Value::Array(parts) if parts.len() == 2 => {
                            match (parts[0].as_str(), parts[1].as_str()) {
                                (Some(schema), Some(name)) => {
                                    Some((schema.to_string(), name.to_string()))
                                }
                                _ => None,
                            }
                        }
                        Value::Object(table) => {
                            table.get("name").and_then(Value::as_str).map(|name| {
                                (
                                    table
                                        .get("schema")
                                        .and_then(Value::as_str)
                                        .unwrap_or("public")
                                        .to_string(),
                                    name.to_string(),
                                )
                            })
                        }
                        _ => None,
                    };
                    if let Some(named) = named {
                        out.insert(named);
                    }
                }
                tables_referred(inner, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                tables_referred(item, out);
            }
        }
        _ => {}
    }
}

/// The schema-qualified name of the index an index step builds.
fn index_of(step: &str) -> Option<String> {
    let rest = step.strip_prefix(CONCURRENT_INDEX)?.trim_start();
    let (name, rest) = rest.split_once(" ON ")?;
    let schema = rest.split('.').next()?;
    Some(format!("{schema}.{name}"))
}

/// Whether a database holds the engine's own schema (`donat.*`): one that
/// never did is only read, and nothing is deployed or retired in it.
pub async fn has_engine_schema(database_url: &str) -> anyhow::Result<bool> {
    let client = super::db::connect(database_url).await?;
    Ok(client
        .query_one(
            "SELECT to_regclass('donat.process_definition_versions') IS NOT NULL",
            &[],
        )
        .await?
        .get(0))
}

/// What applying the declared schema came to.
pub enum Applied {
    /// The statements run, in order (none when nothing differed), and what is
    /// worth saying on the release: an index that was not built.
    Done {
        steps: Vec<String>,
        notes: Vec<String>,
    },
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
pub async fn plan_for(
    database_url: &str,
    source: &donat_metadata::Source,
    serving: Option<&str>,
    publishing: &str,
) -> anyhow::Result<Applied> {
    let tables = source.tables.as_slice();
    // The tables the release drops: whether each is there, made by the
    // configuration, and how many rows it holds.
    let (mut table_steps, mut table_notes) = (Vec::new(), Vec::new());
    let mut table_refusals = Vec::new();
    if !source.drop_tables.is_empty() {
        let client = super::db::connect(database_url).await?;
        let mut rows = HashMap::new();
        for dropped in &source.drop_tables {
            if !is_name(&dropped.schema) || !is_name(&dropped.name) {
                continue;
            }
            let found = client
                .query_opt(
                    "SELECT coalesce(obj_description(c.oid, 'pg_class'), '') = $3
                       FROM pg_catalog.pg_class c
                       JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                      WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p')",
                    &[&dropped.schema, &dropped.name, &OWNED_MARK],
                )
                .await?;
            let Some(found) = found else { continue };
            let held: i64 = client
                .query_one(
                    &format!(
                        "SELECT count(*) FROM {}.{}",
                        ident(&dropped.schema),
                        ident(&dropped.name)
                    ),
                    &[],
                )
                .await?
                .get(0);
            rows.insert(
                (dropped.schema.clone(), dropped.name.clone()),
                (found.get::<_, bool>(0), held),
            );
        }
        match table_drop_plan(&source.drop_tables, &rows, serving, publishing) {
            Ok((steps, notes)) => (table_steps, table_notes) = (steps, notes),
            Err(refusals) => table_refusals = refusals,
        }
    }
    let planned = plan_tables(database_url, tables, serving, publishing).await?;
    Ok(match planned {
        Applied::Done { .. } if !table_refusals.is_empty() => Applied::Refused(table_refusals),
        Applied::Done {
            mut steps,
            mut notes,
        } => {
            steps.extend(table_steps);
            notes.extend(table_notes);
            Applied::Done { steps, notes }
        }
        Applied::Refused(mut found) => {
            found.extend(table_refusals);
            Applied::Refused(found)
        }
        other => other,
    })
}

async fn plan_tables(
    database_url: &str,
    tables: &[TableEntry],
    serving: Option<&str>,
    publishing: &str,
) -> anyhow::Result<Applied> {
    let owned: Vec<&TableEntry> = tables
        .iter()
        .filter(|entry| !entry.columns.is_empty())
        .collect();
    if owned.is_empty() {
        // Nothing owned; a key or index declared on a tracked table is still
        // said, not ignored.
        return Ok(match keys_plan(tables, &HashMap::new()) {
            Err(refusals) => Applied::Refused(refusals),
            Ok(_) => Applied::Done {
                steps: Vec::new(),
                notes: Vec::new(),
            },
        });
    }
    let client = super::db::connect(database_url).await?;
    let mut live: HashMap<(String, String), Vec<LiveColumn>> = HashMap::new();
    let mut existing: HashMap<(String, String), Existing> = HashMap::new();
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
            let constraints = client
                .query(
                    "SELECT con.conname::text, obj_description(con.oid, 'pg_constraint')
                       FROM pg_catalog.pg_constraint con
                       JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
                       JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                      WHERE n.nspname = $1 AND c.relname = $2",
                    &[&schema, &name],
                )
                .await?;
            let indexes = client
                .query(
                    "SELECT ic.relname::text, i.indisvalid
                       FROM pg_catalog.pg_index i
                       JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid
                       JOIN pg_catalog.pg_class c ON c.oid = i.indrelid
                       JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                      WHERE n.nspname = $1 AND c.relname = $2",
                    &[&schema, &name],
                )
                .await?;
            existing.insert(
                (schema.clone(), name.clone()),
                Existing {
                    constraints: constraints
                        .iter()
                        .map(|row| (row.get(0), row.get(1)))
                        .collect(),
                    indexes: indexes.iter().map(|row| (row.get(0), row.get(1))).collect(),
                },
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
    // An integer widened in place rewrites the table under a lock that stops
    // it being served: not done on a large one.
    let mut rewrites = Vec::new();
    for entry in &owned {
        let (schema, name) = (
            entry.table.schema().to_string(),
            entry.table.name().to_string(),
        );
        let Some(existing) = live.get(&(schema.clone(), name.clone())) else {
            continue;
        };
        for column in &entry.columns {
            let Some(live_column) = existing.iter().find(|live| live.name == column.name) else {
                continue;
            };
            let declared = canonical_type(&column.column_type).unwrap_or_default();
            let integer = matches!(live_column.data_type.as_str(), "smallint" | "integer");
            if integer
                && declared != live_column.data_type
                && widens(&live_column.data_type, &declared)
            {
                let rows: i64 = client
                    .query_one(
                        "SELECT greatest(c.reltuples, 0)::bigint FROM pg_catalog.pg_class c
                           JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                          WHERE n.nspname = $1 AND c.relname = $2",
                        &[&schema, &name],
                    )
                    .await?
                    .get(0);
                if rows > REWRITE_ROWS {
                    rewrites.push(format!(
                        "`{schema}.{name}`: column `{}` would be widened by rewriting the table's ~{rows} rows, which stops it being served while it runs; add a column of the new type that is renamed_from it instead",
                        column.name
                    ));
                }
            }
        }
    }
    // How many values each column a release drops still holds.
    let mut counts: HashMap<(String, String, String), i64> = HashMap::new();
    for entry in &owned {
        let (schema, name) = (
            entry.table.schema().to_string(),
            entry.table.name().to_string(),
        );
        let Some(existing) = live.get(&(schema.clone(), name.clone())) else {
            continue;
        };
        for dropped in &entry.drop_columns {
            if !is_name(&dropped.name) || !existing.iter().any(|live| live.name == dropped.name) {
                continue;
            }
            let values: i64 = client
                .query_one(
                    &format!(
                        "SELECT count({}) FROM {}.{}",
                        ident(&dropped.name),
                        ident(&schema),
                        ident(&name)
                    ),
                    &[],
                )
                .await?
                .get(0);
            counts.insert((schema.clone(), name.clone(), dropped.name.clone()), values);
        }
    }
    let mut steps = Vec::new();
    let mut notes = Vec::new();
    let mut refusals = Vec::new();
    for planned in [plan(&owned, &live), keys_plan(tables, &existing)] {
        match planned {
            Ok(more) => steps.extend(more),
            Err(more) => refusals.extend(more),
        }
    }
    match drop_plan(tables, &live, &counts, serving, publishing) {
        Ok((drops, said)) => {
            steps.extend(drops);
            notes.extend(said);
        }
        Err(more) => refusals.extend(more),
    }
    refusals.extend(rewrites);
    // Indexes are built after the transaction: whatever the plans put
    // where, they go last.
    let (later, mut steps): (Vec<String>, Vec<String>) =
        steps.into_iter().partition(|step| after_commit(step));
    steps.extend(later);
    Ok(if refusals.is_empty() {
        Applied::Done { steps, notes }
    } else {
        Applied::Refused(refusals)
    })
}

/// What the database said, rather than the client's bare "db error".
fn database_said(error: &tokio_postgres::Error) -> String {
    match error.as_db_error() {
        Some(db) => db.message().to_string(),
        None => error.to_string(),
    }
}

/// A step as a person reads it: a guarded one by the statement it makes.
pub fn shown(step: &str) -> &str {
    if step.starts_with("DO $donat$") {
        step.rsplit_once("END IF; ")
            .and_then(|(_, rest)| rest.strip_suffix("; END $donat$"))
            .unwrap_or(step)
    } else {
        step
    }
}

/// Run planned statements in one transaction: all of them, or none.
pub async fn execute(database_url: &str, steps: &[String]) -> anyhow::Result<Applied> {
    if steps.is_empty() {
        return Ok(Applied::Done {
            steps: Vec::new(),
            notes: Vec::new(),
        });
    }
    let (later, in_transaction): (Vec<&String>, Vec<&String>) =
        steps.iter().partition(|step| after_commit(step));
    let mut client = super::db::connect(database_url).await?;
    let transaction = client.transaction().await?;
    transaction
        .batch_execute("SET LOCAL lock_timeout = '5s'")
        .await?;
    for step in &in_transaction {
        if let Err(error) = transaction.batch_execute(step).await {
            return Ok(if is_passing(&error) {
                Applied::Retry(format!("`{}`: {}", shown(step), database_said(&error)))
            } else {
                Applied::Refused(vec![format!(
                    "`{}` failed: {}",
                    shown(step),
                    database_said(&error)
                )])
            });
        }
    }
    if let Err(error) = transaction.commit().await {
        return Ok(Applied::Retry(format!("committing the schema: {error}")));
    }
    let mut done: Vec<String> = in_transaction.into_iter().cloned().collect();
    let mut notes = Vec::new();
    // After the transaction, each on its own: values copied into a renamed
    // column, then checks validated (a check rows break is taken off again,
    // and the release refused), then indexes built without blocking writes.
    // An index that fails is dropped and said; no query's correctness needs
    // one, and the next release builds it again.
    for step in later {
        let outcome = client.batch_execute(step).await;
        if step.contains(" VALIDATE CONSTRAINT ") {
            if let Err(error) = outcome {
                let (table, constraint) = step
                    .split_once(" VALIDATE CONSTRAINT ")
                    .map(|(head, name)| {
                        (
                            head.trim_start_matches("ALTER TABLE ").to_string(),
                            name.to_string(),
                        )
                    })
                    .unwrap_or_default();
                let _ = client
                    .batch_execute(&format!(
                        "ALTER TABLE {table} DROP CONSTRAINT IF EXISTS {constraint}"
                    ))
                    .await;
                return Ok(Applied::Refused(vec![format!(
                    "the check {constraint} on {table} is broken by rows already there ({}); it was not added",
                    database_said(&error)
                )]));
            }
            done.push(step.clone());
            continue;
        }
        if step.starts_with(CONCURRENT_INDEX) || step.starts_with(DROP_INDEX) {
            match outcome {
                Ok(()) => done.push(step.clone()),
                Err(error) => {
                    let index = index_of(step).unwrap_or_else(|| step.clone());
                    let dropped = client
                        .batch_execute(&format!("{DROP_INDEX} {index}"))
                        .await
                        .map(|()| "dropped".to_string())
                        .unwrap_or_else(|drop| format!("could not be dropped: {drop}"));
                    tracing::warn!(%error, %index, "an index was not built");
                    notes.push(format!(
                        "index {index} was not built ({error}); it {dropped}, and the next release builds it again"
                    ));
                }
            }
            continue;
        }
        match outcome {
            Ok(()) => done.push(step.clone()),
            Err(error) if is_passing(&error) => {
                return Ok(Applied::Retry(format!(
                    "`{}`: {}",
                    shown(step),
                    database_said(&error)
                )));
            }
            Err(error) => {
                return Ok(Applied::Refused(vec![format!(
                    "`{}` failed: {}",
                    shown(step),
                    database_said(&error)
                )]));
            }
        }
    }
    Ok(Applied::Done { steps: done, notes })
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
                r#"COMMENT ON TABLE "public"."pets" IS 'donat: made by the configuration'"#,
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
    fn a_column_made_required_is_counted_at_the_check_and_made_later() {
        let step = made_required("public", "pets", "name");
        assert!(makes_required(&step));
        assert!(!destroys(&step));
        let count = count_only(&step).unwrap();
        assert!(count.contains(r#"WHERE "name" IS NULL"#), "{count}");
        assert!(!count.contains("SET NOT NULL"), "{count}");
        assert_eq!(
            shown(&step),
            r#"ALTER TABLE "public"."pets" ALTER COLUMN "name" SET NOT NULL"#
        );
        assert!(count_only("ALTER TABLE x ADD COLUMN y text").is_none());
    }

    #[test]
    fn a_type_is_widened_only_when_every_value_fits() {
        for (from, to) in [
            ("smallint", "integer"),
            ("integer", "bigint"),
            ("integer", "numeric"),
            ("character varying(20)", "text"),
            ("character varying(20)", "character varying(40)"),
            ("numeric(10,2)", "numeric(12,2)"),
            ("numeric(10,2)", "numeric"),
        ] {
            assert!(widens(from, to), "{from} -> {to}");
        }
        for (from, to) in [
            ("bigint", "integer"),
            ("text", "character varying(20)"),
            ("character varying(40)", "character varying(20)"),
            ("numeric(10,2)", "numeric(12,3)"),
            ("numeric(12,2)", "numeric(10,2)"),
            ("text", "integer"),
            ("numeric", "numeric(10,2)"),
        ] {
            assert!(!widens(from, to), "{from} -> {to}");
        }
    }

    #[test]
    fn what_would_hurt_the_rows_or_the_serving_release_is_refused_with_why() {
        // Widening and making required are steps; the required one counts
        // the rows without a value first, in the statement that makes it.
        let steps = plan(
            &[table(PETS)],
            &live(&[
                ("id", "integer", false),
                ("name", "text", true),
                ("price", "numeric(10,2)", true),
                ("born", "timestamp with time zone", true),
                ("legacy", "text", true),
            ]),
        )
        .unwrap();
        assert_eq!(
            steps[0],
            r#"ALTER TABLE "public"."pets" ALTER COLUMN "id" TYPE bigint"#
        );
        assert!(steps[1].contains(r#"WHERE "name" IS NULL"#), "{}", steps[1]);
        assert!(
            steps[1].contains(r#"ALTER COLUMN "name" SET NOT NULL"#),
            "{}",
            steps[1]
        );
        // Narrowing is refused, with what to do instead.
        let refusals = plan(
            &[table(PETS)],
            &live(&[
                ("id", "bigint", false),
                ("name", "text", false),
                ("price", "numeric(12,2)", true),
                ("born", "timestamp with time zone", true),
            ]),
        )
        .unwrap_err();
        assert_eq!(refusals.len(), 1, "{refusals:?}");
        assert!(
            refusals[0].contains(
                "column `price` is numeric(12,2) in the database and declared numeric(10,2)"
            ),
            "{refusals:?}"
        );
        assert!(refusals[0].contains("renamed_from"), "{refusals:?}");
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
        insta::assert_snapshot!(steps.join("\n"));
        let made = |spec: &str| Some(mark(spec));
        let there = HashMap::from([(
            ("public".to_string(), "orders".to_string()),
            Existing {
                constraints: [
                    ("orders_number_key".to_string(), made("unique (number)")),
                    (
                        "orders_pet_id_placed_key".to_string(),
                        made("unique (pet_id, placed)"),
                    ),
                    (
                        "orders_pet_id_fkey".to_string(),
                        made("pet_id references public.pets (id) on delete cascade"),
                    ),
                ]
                .into(),
                indexes: [("orders_placed_idx".to_string(), true)].into(),
            },
        )]);
        assert_eq!(
            keys_plan(std::slice::from_ref(&orders), &there).unwrap(),
            Vec::<String>::new()
        );
        // A key declared differently from how it was made is refused; an
        // index left invalid is dropped and built again.
        let mut changed = there.clone();
        let orders_there = changed
            .get_mut(&("public".to_string(), "orders".to_string()))
            .unwrap();
        orders_there.constraints.insert(
            "orders_pet_id_fkey".to_string(),
            made("pet_id references public.pets (id) on delete restrict"),
        );
        orders_there
            .indexes
            .insert("orders_placed_idx".to_string(), false);
        let refusals = keys_plan(std::slice::from_ref(&orders), &changed).unwrap_err();
        assert!(
            refusals[0].contains("changing a key is not done"),
            "{refusals:?}"
        );
        let orders_there = changed
            .get_mut(&("public".to_string(), "orders".to_string()))
            .unwrap();
        orders_there.constraints.insert(
            "orders_pet_id_fkey".to_string(),
            made("pet_id references public.pets (id) on delete cascade"),
        );
        assert_eq!(
            keys_plan(&[orders], &changed).unwrap(),
            [
                r#"DROP INDEX CONCURRENTLY IF EXISTS "public"."orders_placed_idx""#,
                r#"CREATE INDEX CONCURRENTLY IF NOT EXISTS "orders_placed_idx" ON "public"."orders" ("placed")"#,
            ]
        );
        assert_eq!(
            index_of(r#"CREATE INDEX CONCURRENTLY IF NOT EXISTS "orders_placed_idx" ON "shop"."orders" ("placed")"#)
                .unwrap(),
            r#""shop"."orders_placed_idx""#
        );
    }

    #[test]
    fn every_unique_key_comes_before_any_foreign_key() {
        let visits = table(
            "table: { schema: public, name: visits }\ncolumns:\n  - { name: owner_email, type: text, references: { table: owners, column: email } }\n",
        );
        let owners = table(
            "table: { schema: public, name: owners }\ncolumns:\n  - { name: email, type: text, unique: true }\n",
        );
        let steps = keys_plan(&[visits, owners], &HashMap::new()).unwrap();
        let unique = steps.iter().position(|s| s.contains("UNIQUE")).unwrap();
        let foreign = steps
            .iter()
            .position(|s| s.contains("FOREIGN KEY"))
            .unwrap();
        assert!(unique < foreign, "{steps:?}");
    }

    #[test]
    fn names_that_meet_and_keys_on_a_tracked_table_are_refused() {
        let clash = table(
            "table: { schema: public, name: orders }\ncolumns:\n  - { name: a_b, type: text, unique: true }\n  - { name: a, type: text }\n  - { name: b, type: text }\nunique: [[a, b]]\n",
        );
        assert!(
            keys_plan(&[clash], &HashMap::new()).unwrap_err()[0].contains("name of another key")
        );
        let tracked =
            table("table: { schema: public, name: legacy }\nindexes:\n  - { columns: [x] }\n");
        assert!(
            keys_plan(&[tracked], &HashMap::new()).unwrap_err()[0]
                .contains("shape is the database's")
        );
        let keyed = table(
            "table: { schema: public, name: t }\ncolumns:\n  - { name: id, type: bigint, references: { table: u, column: id, on_delete: set_null } }\nprimary_key: [id]\n",
        );
        assert!(keys_plan(&[keyed], &HashMap::new()).unwrap_err()[0].contains("set_null"));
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
    fn a_check_is_built_from_its_bounds_and_never_from_text() {
        let check: donat_metadata::ColumnCheck =
            serde_yaml::from_str("{ min: 0, max_length: 5, one_of: [a, \"b'c\", 3] }").unwrap();
        let (spec, sql) = check_expression("price", &check).unwrap();
        assert_eq!(
            sql,
            r#""price" >= 0 AND char_length("price") <= 5 AND "price" IN ('a', 'b''c', 3)"#
        );
        assert!(spec.starts_with("check price: min 0"), "{spec}");
        assert!(check_expression("x", &donat_metadata::ColumnCheck::default()).is_err());
    }

    #[test]
    fn a_renamed_column_is_added_and_filled_and_the_old_one_kept() {
        let renamed = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: id, type: bigint }\n  - { name: sku, type: text, default: none, renamed_from: code }\n",
        );
        let steps = plan(
            std::slice::from_ref(&renamed),
            &live(&[("id", "bigint", true), ("code", "text", false)]),
        )
        .unwrap();
        assert_eq!(
            steps,
            [
                r#"ALTER TABLE "public"."pets" ADD COLUMN "sku" text DEFAULT 'none'"#,
                r#"UPDATE "public"."pets" SET "sku" = "code""#,
            ]
        );
        assert!(
            after_commit(&steps[1]),
            "the copy runs after the transaction"
        );
        // Done once: both are there, nothing more.
        assert_eq!(
            plan(
                &[renamed],
                &live(&[
                    ("id", "bigint", true),
                    ("code", "text", false),
                    ("sku", "text", true)
                ])
            )
            .unwrap(),
            Vec::<String>::new()
        );
        // The release that renames keeps the new column optional.
        let required = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: sku, type: text, required: true, renamed_from: code }\n",
        );
        assert!(
            plan(&[required], &live(&[("code", "text", false)])).unwrap_err()[0]
                .contains("keeps it optional")
        );
    }

    #[test]
    fn a_table_is_dropped_only_made_here_confirmed_and_named_nowhere() {
        let drops: Vec<donat_metadata::DroppedTable> =
            serde_yaml::from_str("- { name: notes, confirm: 2 }\n").unwrap();
        let rows =
            |owned, held| HashMap::from([(("public".into(), "notes".into()), (owned, held))]);
        let (steps, notes) = table_drop_plan(&drops, &rows(true, 2), None, "{}").unwrap();
        assert!(notes.is_empty());
        // Counted again, and the mark read again, under the lock that drops.
        assert!(destroys(&steps[0]));
        assert_eq!(shown(&steps[0]), r#"DROP TABLE "public"."notes""#);
        assert!(
            steps[0].contains(r#"IF (SELECT count(*) FROM "public"."notes") <> 2 OR"#),
            "{}",
            steps[0]
        );
        assert!(
            steps[0].contains("'donat: made by the configuration'"),
            "{}",
            steps[0]
        );
        // A table named in any spelling the metadata allows is named.
        let mut metadata: donat_metadata::Metadata = serde_json::from_value(serde_json::json!({
            "version": 3,
            "sources": [{ "name": "default", "kind": "postgres", "configuration": {},
                          "tables": [{ "table": "notes" }] }]
        }))
        .unwrap();
        assert!(table_drop_plan(&drops, &rows(true, 2), None, &names_used(&metadata)).is_err());
        metadata.sources[0].tables.clear();
        assert!(table_drop_plan(&drops, &rows(true, 2), None, &names_used(&metadata)).is_ok());
        let refused = table_drop_plan(&drops, &rows(true, 5), None, "{}").unwrap_err();
        assert!(
            refused[0].contains("destroys 5 rows; to drop it, confirm 5"),
            "{refused:?}"
        );
        let refused = table_drop_plan(&drops, &rows(false, 2), None, "{}").unwrap_err();
        assert!(
            refused[0].contains("was not made by the configuration"),
            "{refused:?}"
        );
        let named = r#"{"remote_table":{"schema":"public","name":"notes"}}"#;
        let refused = table_drop_plan(&drops, &rows(true, 2), None, named).unwrap_err();
        assert!(
            refused[0].contains("the release names table"),
            "{refused:?}"
        );
        let (steps, notes) = table_drop_plan(&drops, &rows(true, 2), Some(named), "{}").unwrap();
        assert!(steps.is_empty());
        assert!(
            notes[0].contains("dropped once this release is served"),
            "{notes:?}"
        );
        // Gone already: nothing to do.
        assert_eq!(
            table_drop_plan(&drops, &HashMap::new(), None, "{}").unwrap(),
            (vec![], vec![])
        );
    }

    #[test]
    fn a_column_is_dropped_only_confirmed_and_once_nothing_served_names_it() {
        let dropping = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: id, type: bigint }\ndrop_columns:\n  - { name: note, confirm: 2 }\n",
        );
        let there = live(&[
            ("id", "bigint", false),
            ("note", "text", true),
            ("Mixed", "text", true),
        ]);
        let counts = HashMap::from([(("public".into(), "pets".into(), "note".into()), 3)]);
        let refused =
            drop_plan(std::slice::from_ref(&dropping), &there, &counts, None, "{}").unwrap_err();
        assert!(
            refused[0].contains("destroys 3 values; to drop it, confirm 3"),
            "{refused:?}"
        );
        let counts = HashMap::from([(("public".into(), "pets".into(), "note".into()), 2)]);
        let (steps, notes) =
            drop_plan(std::slice::from_ref(&dropping), &there, &counts, None, "{}").unwrap();
        assert!(notes.is_empty());
        assert_eq!(
            shown(&steps[0]),
            r#"ALTER TABLE "public"."pets" DROP COLUMN "note""#
        );
        assert!(
            steps[0].contains(r#"IF (SELECT count("note") FROM "public"."pets") <> 2 THEN"#),
            "{}",
            steps[0]
        );
        // Named by the release being served: kept for now, and said.
        let (steps, notes) = drop_plan(
            std::slice::from_ref(&dropping),
            &there,
            &counts,
            Some(r#"{"columns":["id","note"]}"#),
            "{}",
        )
        .unwrap();
        assert!(steps.is_empty());
        assert!(
            notes[0].contains("dropped once this release is served"),
            "{notes:?}"
        );
        // Named by the release that drops it: refused.
        let refused = drop_plan(
            std::slice::from_ref(&dropping),
            &there,
            &counts,
            None,
            r#"{"filter":{"note":1}}"#,
        )
        .unwrap_err();
        assert!(
            refused[0].contains("the release names column `note`"),
            "{refused:?}"
        );
        // A name the configuration does not write is not dropped.
        let mixed = table(
            "table: { schema: public, name: pets }\ncolumns:\n  - { name: id, type: bigint }\ndrop_columns:\n  - { name: Mixed, confirm: 0 }\n",
        );
        assert!(
            drop_plan(&[mixed], &there, &counts, None, "{}").unwrap_err()[0]
                .contains("not a column name")
        );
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
