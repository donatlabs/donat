//! Editing by meaning (spec 022 phase 2): an editor's agent says what it
//! wants — track this table, let this role read these columns — and the verb
//! writes it into the document that declares it. Pure functions from the
//! draft's documents to the documents they change; nothing here touches the
//! database.

use std::collections::BTreeMap;

use serde_yaml::{Mapping, Value};

/// One document a verb writes: its text before (none when it is new) and
/// after.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Edit {
    pub path: String,
    pub before: Option<String>,
    pub after: String,
}

/// A schema, table, column or role name the verbs write into a document.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 63
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
}

fn checked<'a>(what: &str, name: &'a str) -> Result<&'a str, String> {
    if is_name(name) {
        Ok(name)
    } else {
        Err(format!(
            "`{name}` is not a {what} name: letters, digits and `_`, starting with a letter or `_`, at most 63 characters"
        ))
    }
}

fn tables_path(source: &str) -> String {
    format!("databases/{source}/tables/tables.yaml")
}

/// The sources the draft declares tables for, by the `tables.yaml` each has.
fn sources(documents: &BTreeMap<String, String>) -> Vec<String> {
    documents
        .keys()
        .filter_map(|path| {
            path.strip_prefix("databases/")?
                .strip_suffix("/tables/tables.yaml")
                .filter(|source| !source.contains('/'))
                .map(str::to_string)
        })
        .collect()
}

fn parse(path: &str, content: &str) -> Result<Value, String> {
    serde_yaml::from_str(content).map_err(|error| format!("`{path}` is not YAML: {error}"))
}

fn render(value: &Value) -> String {
    serde_yaml::to_string(value).expect("a YAML value renders")
}

/// The `schema.name` a table entry declares: `table: {schema, name}`, or
/// `table: name` in `public`.
fn table_of(entry: &Value) -> Option<(String, String)> {
    match entry.get("table")? {
        Value::String(name) => Some(("public".to_string(), name.clone())),
        table => Some((
            table
                .get("schema")
                .and_then(Value::as_str)
                .unwrap_or("public")
                .to_string(),
            table.get("name")?.as_str()?.to_string(),
        )),
    }
}

/// Where one tracked table is declared: the document, and — when that is the
/// source's `tables.yaml` itself — its place in the list.
struct Declared {
    path: String,
    index: Option<usize>,
}

/// A table's `(schema, name)`, and where it is declared.
type Tracked = ((String, String), Declared);

/// Every table a source's `tables.yaml` declares, in its own entry or in a
/// file it includes.
fn declared(documents: &BTreeMap<String, String>, source: &str) -> Result<Vec<Tracked>, String> {
    let path = tables_path(source);
    let Some(content) = documents.get(&path) else {
        return Ok(Vec::new());
    };
    let list = parse(&path, content)?;
    let mut tables = Vec::new();
    for (index, entry) in list.as_sequence().into_iter().flatten().enumerate() {
        if let Some(include) = included_file(entry) {
            let included = format!("databases/{source}/tables/{include}");
            if let Some(table) = documents
                .get(&included)
                .and_then(|content| parse(&included, content).ok())
                .as_ref()
                .and_then(table_of)
            {
                tables.push((
                    table,
                    Declared {
                        path: included,
                        index: None,
                    },
                ));
            }
        } else if let Some(table) = table_of(entry) {
            tables.push((
                table,
                Declared {
                    path: path.clone(),
                    index: Some(index),
                },
            ));
        }
    }
    Ok(tables)
}

/// The file an entry of `tables.yaml` includes, in either spelling the loader
/// reads: the quoted `"!include x.yaml"` or the tag `!include x.yaml`.
fn included_file(entry: &Value) -> Option<String> {
    match entry {
        Value::String(text) => text
            .strip_prefix("!include ")
            .map(|file| file.trim().to_string()),
        Value::Tagged(tagged) if tagged.tag == "include" => {
            tagged.value.as_str().map(|file| file.trim().to_string())
        }
        _ => None,
    }
}

fn unknown_source(documents: &BTreeMap<String, String>, source: &str) -> String {
    format!(
        "the configuration has no source `{source}`; its sources are: {}",
        sources(documents).join(", ")
    )
}

/// Track `schema.name` in `source`: its own document, and its line in the
/// source's `tables.yaml`. A table already tracked there changes nothing.
pub fn add_table(
    documents: &BTreeMap<String, String>,
    source: &str,
    schema: &str,
    name: &str,
) -> Result<Vec<Edit>, String> {
    let schema = checked("schema", schema)?;
    let name = checked("table", name)?;
    let list_path = tables_path(source);
    let Some(list_text) = documents.get(&list_path) else {
        return Err(unknown_source(documents, source));
    };
    if declared(documents, source)?
        .iter()
        .any(|((s, n), _)| s == schema && n == name)
    {
        return Ok(Vec::new());
    }
    let file = format!("{schema}_{name}.yaml");
    let path = format!("databases/{source}/tables/{file}");
    if documents.contains_key(&path) {
        return Err(format!(
            "`{path}` exists and declares another table; rename it before tracking `{schema}.{name}`"
        ));
    }
    let mut table = Mapping::new();
    table.insert("schema".into(), schema.into());
    table.insert("name".into(), name.into());
    let mut entry = Mapping::new();
    entry.insert("table".into(), Value::Mapping(table));

    let mut list = parse(&list_path, list_text)?;
    let Some(items) = list.as_sequence_mut() else {
        return Err(format!("`{list_path}` is not a list of tables"));
    };
    items.push(Value::String(format!("!include {file}")));
    Ok(vec![
        Edit {
            path,
            before: None,
            after: render(&Value::Mapping(entry)),
        },
        Edit {
            path: list_path,
            before: Some(list_text.clone()),
            after: render(&list),
        },
    ])
}

/// Let `role` read `columns` of `table` (`schema.name`, or a name in
/// `public`), with `filter` as its row filter when one is given: a new select
/// permission, or the columns added to the one the role has.
pub fn grant_select(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: &str,
    role: &str,
    columns: &[String],
    filter: Option<&serde_json::Value>,
) -> Result<Vec<Edit>, String> {
    let (schema, name) = table.split_once('.').unwrap_or(("public", table));
    let role = checked("role", role)?;
    if columns.is_empty() {
        return Err("name at least one column the role may read".to_string());
    }
    for column in columns {
        checked("column", column)?;
    }
    if !documents.contains_key(&tables_path(source)) {
        return Err(unknown_source(documents, source));
    }
    let tables = declared(documents, source)?;
    let Some((_, at)) = tables.iter().find(|((s, n), _)| s == schema && n == name) else {
        let known: Vec<String> = tables
            .iter()
            .map(|((s, n), _)| format!("{s}.{n}"))
            .collect();
        return Err(format!(
            "source `{source}` tracks no table `{schema}.{name}`; it tracks: {}",
            if known.is_empty() {
                "none yet (config_add_table tracks one)".to_string()
            } else {
                known.join(", ")
            }
        ));
    };
    let before = documents[&at.path].clone();
    let mut document = parse(&at.path, &before)?;
    let entry = match at.index {
        Some(index) => &mut document[index],
        None => &mut document,
    };
    let Some(entry) = entry.as_mapping_mut() else {
        return Err(format!(
            "`{}` does not declare the table as a mapping",
            at.path
        ));
    };
    let filter = filter
        .map(|filter| serde_yaml::to_value(filter).map_err(|error| error.to_string()))
        .transpose()?;
    let permissions = entry
        .entry("select_permissions".into())
        .or_insert_with(|| Value::Sequence(Vec::new()));
    let Some(permissions) = permissions.as_sequence_mut() else {
        return Err(format!("`{}`: select_permissions is not a list", at.path));
    };
    match permissions
        .iter_mut()
        .find(|permission| permission.get("role").and_then(Value::as_str) == Some(role))
    {
        Some(permission) => {
            let Some(body) = permission
                .get_mut("permission")
                .and_then(Value::as_mapping_mut)
            else {
                return Err(format!(
                    "`{}`: the permission of `{role}` has no body",
                    at.path
                ));
            };
            // `'*'` already admits every column; a permission with no list
            // gets these.
            if let Value::Sequence(granted) = body
                .entry("columns".into())
                .or_insert_with(|| Value::Sequence(Vec::new()))
            {
                for column in columns {
                    if !granted.iter().any(|c| c.as_str() == Some(column)) {
                        granted.push(column.as_str().into());
                    }
                }
            }
            if let Some(filter) = filter {
                body.insert("filter".into(), filter);
            }
        }
        None => {
            let mut body = Mapping::new();
            body.insert(
                "columns".into(),
                Value::Sequence(columns.iter().map(|c| c.as_str().into()).collect()),
            );
            body.insert(
                "filter".into(),
                filter.unwrap_or_else(|| Value::Mapping(Mapping::new())),
            );
            let mut permission = Mapping::new();
            permission.insert("role".into(), role.into());
            permission.insert("permission".into(), Value::Mapping(body));
            permissions.push(Value::Mapping(permission));
        }
    }
    let after = render(&document);
    if after == before {
        return Ok(Vec::new());
    }
    Ok(vec![Edit {
        path: at.path.clone(),
        before: Some(before),
        after,
    }])
}

/// A column the verbs write, checked before it is: its name and its type.
fn checked_column(column: &donat_metadata::DeclaredColumn) -> Result<Value, String> {
    checked("column", &column.name)?;
    super::schema::canonical_type(&column.column_type)?;
    serde_yaml::to_value(column).map_err(|error| error.to_string())
}

/// Create a table the configuration owns: tracked in `source` like
/// [`add_table`], with its `columns` and `primary_key` declared, so the applier
/// creates it when the release is published.
/// A table the configuration is asked to create.
pub struct NewTable<'a> {
    pub schema: &'a str,
    pub name: &'a str,
    pub columns: &'a [donat_metadata::DeclaredColumn],
    pub primary_key: &'a [String],
    pub unique: &'a [Vec<String>],
    pub indexes: &'a [Vec<String>],
}

pub fn create_table(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: NewTable<'_>,
) -> Result<Vec<Edit>, String> {
    let NewTable {
        schema,
        name,
        columns,
        primary_key,
        unique,
        indexes,
    } = table;
    if columns.is_empty() {
        return Err("declare at least one column".to_string());
    }
    let declared_columns = columns
        .iter()
        .map(checked_column)
        .collect::<Result<Vec<_>, _>>()?;
    for key in primary_key
        .iter()
        .chain(unique.iter().flatten())
        .chain(indexes.iter().flatten())
    {
        if !columns.iter().any(|column| &column.name == key) {
            return Err(format!("`{key}` is not one of the columns"));
        }
    }
    if declared(documents, source)?
        .iter()
        .any(|((s, n), _)| s == schema && n == name)
    {
        return Err(format!(
            "`{schema}.{name}` is already in the configuration; add a column to it with config_add_column"
        ));
    }
    let mut edits = add_table(documents, source, schema, name)?;
    let file = edits
        .iter_mut()
        .find(|edit| edit.before.is_none())
        .ok_or("the table's document was not written")?;
    let mut entry = parse(&file.path, &file.after)?;
    if let Some(mapping) = entry.as_mapping_mut() {
        mapping.insert("columns".into(), Value::Sequence(declared_columns));
        let names =
            |list: &[String]| Value::Sequence(list.iter().map(|c| c.as_str().into()).collect());
        if !primary_key.is_empty() {
            mapping.insert("primary_key".into(), names(primary_key));
        }
        if !unique.is_empty() {
            mapping.insert(
                "unique".into(),
                Value::Sequence(unique.iter().map(|set| names(set)).collect()),
            );
        }
        if !indexes.is_empty() {
            mapping.insert(
                "indexes".into(),
                Value::Sequence(
                    indexes
                        .iter()
                        .map(|columns| {
                            let mut index = Mapping::new();
                            index.insert("columns".into(), names(columns));
                            Value::Mapping(index)
                        })
                        .collect(),
                ),
            );
        }
    }
    file.after = render(&entry);
    Ok(edits)
}

/// Add a column to a table the configuration owns. The same column declared
/// the same way changes nothing; a table whose shape is the database's —
/// tracked, with no columns declared — is refused.
pub fn add_column(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: &str,
    column: &donat_metadata::DeclaredColumn,
) -> Result<Vec<Edit>, String> {
    let (schema, name) = table.split_once('.').unwrap_or(("public", table));
    let value = checked_column(column)?;
    if !documents.contains_key(&tables_path(source)) {
        return Err(unknown_source(documents, source));
    }
    let tables = declared(documents, source)?;
    let Some((_, at)) = tables.iter().find(|((s, n), _)| s == schema && n == name) else {
        let known: Vec<String> = tables
            .iter()
            .map(|((s, n), _)| format!("{s}.{n}"))
            .collect();
        return Err(format!(
            "source `{source}` has no table `{schema}.{name}`; it has: {}",
            if known.is_empty() {
                "none yet (config_create_table creates one)".to_string()
            } else {
                known.join(", ")
            }
        ));
    };
    let before = documents[&at.path].clone();
    let mut document = parse(&at.path, &before)?;
    let entry = match at.index {
        Some(index) => &mut document[index],
        None => &mut document,
    };
    let Some(entry) = entry.as_mapping_mut() else {
        return Err(format!(
            "`{}` does not declare the table as a mapping",
            at.path
        ));
    };
    let Some(Value::Sequence(columns)) = entry.get_mut("columns") else {
        return Err(format!(
            "`{schema}.{name}`'s shape is the database's: the configuration tracks it and declares no columns, so it adds none"
        ));
    };
    match columns
        .iter()
        .find(|existing| existing.get("name").and_then(Value::as_str) == Some(column.name.as_str()))
    {
        Some(existing) if existing == &value => return Ok(Vec::new()),
        Some(_) => {
            return Err(format!(
                "`{schema}.{name}` already declares a column `{}`, declared differently; changing a column is not done yet",
                column.name
            ));
        }
        None => columns.push(value),
    }
    let after = render(&document);
    Ok(vec![Edit {
        path: at.path.clone(),
        before: Some(before),
        after,
    }])
}

/// The table document a column verb edits, parsed, with the entry found:
/// `(path, before, document, index of the entry in the document or None)`.
fn owned_table(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: &str,
) -> Result<(String, String, Value, Option<usize>), String> {
    let (schema, name) = table.split_once('.').unwrap_or(("public", table));
    if !documents.contains_key(&tables_path(source)) {
        return Err(unknown_source(documents, source));
    }
    let tables = declared(documents, source)?;
    let Some((_, at)) = tables.iter().find(|((s, n), _)| s == schema && n == name) else {
        return Err(format!("source `{source}` has no table `{schema}.{name}`"));
    };
    let before = documents[&at.path].clone();
    let document = parse(&at.path, &before)?;
    Ok((at.path.clone(), before, document, at.index))
}

fn entry_of(document: &mut Value, index: Option<usize>) -> Option<&mut Mapping> {
    match index {
        Some(index) => document[index].as_mapping_mut(),
        None => document.as_mapping_mut(),
    }
}

/// Rename a column of a table the configuration owns: the declaration
/// carries the new name and `renamed_from`, and the applier adds the new
/// column, copies the values and keeps the old one until it is dropped.
pub fn rename_column(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: &str,
    from: &str,
    to: &str,
) -> Result<Vec<Edit>, String> {
    checked("column", to)?;
    let (path, before, mut document, index) = owned_table(documents, source, table)?;
    let entry = entry_of(&mut document, index).ok_or("the table is not declared as a mapping")?;
    let Some(Value::Sequence(columns)) = entry.get_mut("columns") else {
        return Err(format!(
            "`{table}`'s shape is the database's: the configuration renames none of its columns"
        ));
    };
    if columns
        .iter()
        .any(|c| c.get("name").and_then(Value::as_str) == Some(to))
    {
        return Err(format!("`{table}` already declares a column `{to}`"));
    }
    let Some(column) = columns
        .iter_mut()
        .find(|c| c.get("name").and_then(Value::as_str) == Some(from))
        .and_then(Value::as_mapping_mut)
    else {
        return Err(format!("`{table}` declares no column `{from}`"));
    };
    // Renamed twice before it is published: the database still has the
    // first name, so that is the one the values come from.
    let original = column
        .get("renamed_from")
        .and_then(Value::as_str)
        .unwrap_or(from)
        .to_string();
    column.insert("name".into(), to.into());
    column.insert("renamed_from".into(), original.into());
    let after = render(&document);
    Ok(vec![Edit {
        path,
        before: Some(before),
        after,
    }])
}

/// Drop a column of a table the configuration owns: it leaves the
/// declaration and is listed in `drop_columns` with `confirm`, the number of
/// values it destroys — the applier says that number when it differs.
pub fn drop_column(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: &str,
    column: &str,
    confirm: i64,
) -> Result<Vec<Edit>, String> {
    let (path, before, mut document, index) = owned_table(documents, source, table)?;
    let entry = entry_of(&mut document, index).ok_or("the table is not declared as a mapping")?;
    let Some(Value::Sequence(columns)) = entry.get_mut("columns") else {
        return Err(format!(
            "`{table}`'s shape is the database's: the configuration drops none of its columns"
        ));
    };
    let declared = columns.len();
    columns.retain(|c| c.get("name").and_then(Value::as_str) != Some(column));
    let removed = columns.len() < declared;
    if columns.is_empty() {
        return Err(format!(
            "`{table}` would declare no column; a table keeps at least one"
        ));
    }
    // Not declared any more: dropped already in this draft (its count is
    // corrected, as the applier said it), or never there.
    let already = entry
        .get("drop_columns")
        .and_then(Value::as_sequence)
        .is_some_and(|drops| {
            drops
                .iter()
                .any(|d| d.get("name").and_then(Value::as_str) == Some(column))
        });
    // The old name of a renamed column: no longer declared, still in the
    // database until it is dropped.
    let renamed_away = entry
        .get("columns")
        .and_then(Value::as_sequence)
        .is_some_and(|columns| {
            columns
                .iter()
                .any(|c| c.get("renamed_from").and_then(Value::as_str) == Some(column))
        });
    if !removed && !already && !renamed_away {
        return Err(format!("`{table}` declares no column `{column}`"));
    }
    let mut dropped = Mapping::new();
    dropped.insert("name".into(), column.into());
    dropped.insert("confirm".into(), confirm.into());
    let drops = entry
        .entry("drop_columns".into())
        .or_insert_with(|| Value::Sequence(Vec::new()));
    if let Some(drops) = drops.as_sequence_mut() {
        drops.retain(|d| d.get("name").and_then(Value::as_str) != Some(column));
        drops.push(Value::Mapping(dropped));
    }
    let after = render(&document);
    Ok(vec![Edit {
        path,
        before: Some(before),
        after,
    }])
}

/// Add an index on `columns` of a table the configuration owns; the same
/// index declared again changes nothing.
pub fn add_index(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: &str,
    columns: &[String],
) -> Result<Vec<Edit>, String> {
    let (schema, name) = table.split_once('.').unwrap_or(("public", table));
    if columns.is_empty() {
        return Err("name the columns the index is on".to_string());
    }
    if !documents.contains_key(&tables_path(source)) {
        return Err(unknown_source(documents, source));
    }
    let tables = declared(documents, source)?;
    let Some((_, at)) = tables.iter().find(|((s, n), _)| s == schema && n == name) else {
        return Err(format!("source `{source}` has no table `{schema}.{name}`"));
    };
    let before = documents[&at.path].clone();
    let mut document = parse(&at.path, &before)?;
    let entry = match at.index {
        Some(index) => &mut document[index],
        None => &mut document,
    };
    let Some(entry) = entry.as_mapping_mut() else {
        return Err(format!(
            "`{}` does not declare the table as a mapping",
            at.path
        ));
    };
    let declared_columns: Vec<String> = match entry.get("columns") {
        Some(Value::Sequence(declared)) => declared
            .iter()
            .filter_map(|column| {
                column
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect(),
        _ => {
            return Err(format!(
                "`{schema}.{name}`'s shape is the database's: the configuration tracks it and declares no columns, so it adds no index"
            ));
        }
    };
    if let Some(missing) = columns.iter().find(|c| !declared_columns.contains(c)) {
        return Err(format!("`{schema}.{name}` declares no column `{missing}`"));
    }
    let mut index = Mapping::new();
    index.insert(
        "columns".into(),
        Value::Sequence(columns.iter().map(|c| c.as_str().into()).collect()),
    );
    let index = Value::Mapping(index);
    let indexes = entry
        .entry("indexes".into())
        .or_insert_with(|| Value::Sequence(Vec::new()));
    let Some(indexes) = indexes.as_sequence_mut() else {
        return Err(format!("`{}`: indexes is not a list", at.path));
    };
    if indexes.contains(&index) {
        return Ok(Vec::new());
    }
    indexes.push(index);
    let after = render(&document);
    Ok(vec![Edit {
        path: at.path.clone(),
        before: Some(before),
        after,
    }])
}

/// Connect another Postgres database as source `name`, its address read from
/// `url_variable` (a variable the deployment sets, or a secret the editors
/// keep): its entry in `databases/databases.yaml` and an empty tables list.
/// It is only read until a table there is granted more than reads.
pub fn add_source(
    documents: &BTreeMap<String, String>,
    name: &str,
    url_variable: &str,
) -> Result<Vec<Edit>, String> {
    if !super::is_role_name(name) {
        return Err(format!(
            "`{name}` is not a source name: lower-case letters, digits and `_`, starting with a letter"
        ));
    }
    // The rules a kept secret follows: the engine's own settings and names
    // outside the deployment's prefix are not the application's to name.
    let prefix = std::env::var(crate::metadata_env::VARIABLE).ok();
    if let Some(refusal) = super::secret::variable_refusal(url_variable, prefix.as_deref(), false) {
        return Err(refusal);
    }
    let path = "databases/databases.yaml";
    let Some(text) = documents.get(path) else {
        return Err(format!("the configuration has no `{path}`"));
    };
    let mut list = parse(path, text)?;
    let Some(sources) = list.as_sequence_mut() else {
        return Err(format!("`{path}` is not a list of databases"));
    };
    if sources
        .iter()
        .any(|source| source.get("name").and_then(Value::as_str) == Some(name))
    {
        return Err(format!("the configuration already has a source `{name}`"));
    }
    let entry: Value = serde_yaml::from_str(&format!(
        "name: {name}\nkind: postgres\nconfiguration:\n  connection_info:\n    database_url:\n      from_env: {url_variable}\ntables: \"!include {name}/tables/tables.yaml\"\n"
    ))
    .map_err(|error| error.to_string())?;
    sources.push(entry);
    let tables = tables_path(name);
    let mut edits = vec![Edit {
        path: path.to_string(),
        before: Some(text.clone()),
        after: render(&list),
    }];
    if !documents.contains_key(&tables) {
        edits.push(Edit {
            path: tables,
            before: None,
            after: "[]\n".to_string(),
        });
    }
    Ok(edits)
}

/// Drop a table the configuration made: it leaves the source's tables (its
/// file goes too) and `drop_tables` in `databases.yaml` names it with the
/// rows it destroys. The applier drops it only when the database says the
/// same number, the release names it nowhere else, and the configuration
/// made it; while the release being served still names it, the drop waits.
pub fn drop_table(
    documents: &BTreeMap<String, String>,
    source: &str,
    table: &str,
    confirm: i64,
) -> Result<Vec<Edit>, String> {
    let (schema, name) = table.split_once('.').unwrap_or(("public", table));
    let mut edits = Vec::new();
    match owned_table(documents, source, table) {
        Ok((path, before, document, index)) => {
            let entry = match index {
                Some(index) => document[index].clone(),
                None => document.clone(),
            };
            if entry.get("columns").and_then(Value::as_sequence).is_none() {
                return Err(format!(
                    "`{schema}.{name}` is the database's, tracked as it is: the configuration drops only tables it made — take it out with config_write_document instead"
                ));
            }
            let list_path = tables_path(source);
            let mut list = parse(&list_path, &documents[&list_path])?;
            let file = path
                .strip_prefix(&format!("databases/{source}/tables/"))
                .map(str::to_string);
            if let Some(entries) = list.as_sequence_mut() {
                entries.retain(|entry| match index {
                    Some(_) => table_of(entry) != Some((schema.to_string(), name.to_string())),
                    None => included_file(entry) != file,
                });
            }
            edits.push(Edit {
                path: list_path.clone(),
                before: Some(documents[&list_path].clone()),
                after: render(&list),
            });
            if index.is_none() {
                // The table's own file: deleted (an empty `after`).
                edits.push(Edit {
                    path,
                    before: Some(before),
                    after: String::new(),
                });
            }
        }
        // Not declared any more: dropped already in this draft, its count
        // corrected below.
        Err(refusal) => {
            if !documents.contains_key(&tables_path(source)) {
                return Err(refusal);
            }
        }
    }
    let path = "databases/databases.yaml";
    let Some(text) = documents.get(path) else {
        return Err(format!("the configuration has no `{path}`"));
    };
    let mut list = parse(path, text)?;
    let entry = list
        .as_sequence_mut()
        .and_then(|sources| {
            sources
                .iter_mut()
                .find(|entry| entry.get("name").and_then(Value::as_str) == Some(source))
        })
        .and_then(Value::as_mapping_mut)
        .ok_or_else(|| unknown_source(documents, source))?;
    let drops = entry
        .entry("drop_tables".into())
        .or_insert_with(|| Value::Sequence(Vec::new()));
    let Some(drops) = drops.as_sequence_mut() else {
        return Err(format!("`{path}`: drop_tables is not a list"));
    };
    let already = drops.iter().any(|d| {
        d.get("name").and_then(Value::as_str) == Some(name)
            && d.get("schema").and_then(Value::as_str).unwrap_or("public") == schema
    });
    if edits.is_empty() && !already {
        return Err(format!("source `{source}` has no table `{schema}.{name}`"));
    }
    drops.retain(|d| {
        !(d.get("name").and_then(Value::as_str) == Some(name)
            && d.get("schema").and_then(Value::as_str).unwrap_or("public") == schema)
    });
    let mut dropped = Mapping::new();
    dropped.insert("schema".into(), schema.into());
    dropped.insert("name".into(), name.into());
    dropped.insert("confirm".into(), confirm.into());
    drops.push(Value::Mapping(dropped));
    edits.push(Edit {
        path: path.to_string(),
        before: Some(text.clone()),
        after: render(&list),
    });
    Ok(edits)
}

/// The tables each source declares, as `config_tables` lists them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SourceTables {
    pub source: String,
    pub tables: Vec<DeclaredTable>,
}

/// One table of a source: owned (its columns declared) or tracked.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DeclaredTable {
    pub table: String,
    pub owned: bool,
    pub columns: Vec<String>,
}

/// Every source of the draft and the tables it declares.
pub fn list_tables(documents: &BTreeMap<String, String>) -> Result<Vec<SourceTables>, String> {
    let mut out = Vec::new();
    for source in sources(documents) {
        let mut tables = Vec::new();
        for ((schema, name), at) in declared(documents, &source)? {
            let document = parse(&at.path, &documents[&at.path])?;
            let entry = match at.index {
                Some(index) => document[index].clone(),
                None => document,
            };
            let columns: Vec<String> = entry
                .get("columns")
                .and_then(Value::as_sequence)
                .map(|columns| {
                    columns
                        .iter()
                        .filter_map(|c| c.get("name").and_then(Value::as_str).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            tables.push(DeclaredTable {
                table: format!("{schema}.{name}"),
                owned: !columns.is_empty(),
                columns,
            });
        }
        out.push(SourceTables { source, tables });
    }
    Ok(out)
}

/// Make `editors` the roles that edit the configuration: `configuration.yaml`
/// with its `editors` replaced and whatever else it says kept. The list is
/// never empty — a configuration nobody may edit is one nobody can fix.
pub fn set_editors(
    documents: &BTreeMap<String, String>,
    editors: &[String],
) -> Result<Vec<Edit>, String> {
    if editors.is_empty() {
        return Err(
            "name at least one editor: a configuration nobody may edit is one nobody can change again"
                .to_string(),
        );
    }
    let mut wanted: Vec<&str> = Vec::new();
    for editor in editors {
        if !super::is_role_name(editor) {
            return Err(format!(
                "`{editor}` is not a role name: lower-case letters, digits and `_`, starting with a letter"
            ));
        }
        if !wanted.contains(&editor.as_str()) {
            wanted.push(editor);
        }
    }
    let path = "configuration.yaml";
    let before = documents.get(path).cloned();
    let mut document = match &before {
        Some(text) => parse(path, text)?,
        None => Value::Mapping(Mapping::new()),
    };
    let Some(mapping) = document.as_mapping_mut() else {
        return Err(format!("`{path}` is not a mapping"));
    };
    mapping.insert(
        "editors".into(),
        Value::Sequence(wanted.iter().map(|editor| (*editor).into()).collect()),
    );
    let after = render(&document);
    if before.as_deref() == Some(after.as_str()) {
        return Ok(Vec::new());
    }
    Ok(vec![Edit {
        path: path.to_string(),
        before,
        after,
    }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_store::first_release;

    fn draft() -> BTreeMap<String, String> {
        first_release("owner", "default")
            .unwrap()
            .into_iter()
            .map(|document| (document.path, document.content))
            .collect()
    }

    fn applied(
        mut documents: BTreeMap<String, String>,
        edits: &[Edit],
    ) -> BTreeMap<String, String> {
        for edit in edits {
            documents.insert(edit.path.clone(), edit.after.clone());
        }
        documents
    }

    #[test]
    fn adding_a_table_writes_its_document_and_its_line_once() {
        let edits = add_table(&draft(), "default", "public", "pets").unwrap();
        insta::assert_yaml_snapshot!(edits);
        let documents = applied(draft(), &edits);
        assert_eq!(
            add_table(&documents, "default", "public", "pets").unwrap(),
            []
        );
        // What it wrote loads as metadata.
        let dir = crate::config_store::PrivateDir::new("donat-test-verbs").unwrap();
        let documents: Vec<_> = documents
            .into_iter()
            .map(|(path, content)| crate::config_store::Document { path, content })
            .collect();
        crate::config_store::write_dir(dir.path(), &documents).unwrap();
        let metadata = donat_metadata::load_metadata_dir(dir.path()).unwrap();
        assert_eq!(metadata.sources[0].tables.len(), 1);
    }

    #[test]
    fn granting_adds_columns_without_repeating_them() {
        let documents = applied(
            draft(),
            &add_table(&draft(), "default", "public", "pets").unwrap(),
        );
        let first = grant_select(
            &documents,
            "default",
            "pets",
            "customer",
            &["name".into()],
            None,
        )
        .unwrap();
        let documents = applied(documents, &first);
        let second = grant_select(
            &documents,
            "default",
            "public.pets",
            "customer",
            &["name".into(), "id".into()],
            Some(&serde_json::json!({ "owner_id": { "_eq": "X-Donat-User-Id" } })),
        )
        .unwrap();
        insta::assert_snapshot!(second[0].after);
        let documents = applied(documents, &second);
        assert_eq!(
            grant_select(
                &documents,
                "default",
                "pets",
                "customer",
                &["id".into()],
                None
            )
            .unwrap(),
            []
        );
    }

    fn column(yaml: &str) -> donat_metadata::DeclaredColumn {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn a_made_table_is_dropped_with_its_file_and_a_tracked_one_is_not() {
        let edits = create_table(
            &draft(),
            "default",
            NewTable {
                schema: "public",
                name: "notes",
                columns: &[column("{ name: id, type: bigint, generated: identity }")],
                primary_key: &["id".into()],
                unique: &[],
                indexes: &[],
            },
        )
        .unwrap();
        let documents = applied(draft(), &edits);
        let dropped = drop_table(&documents, "default", "notes", 3).unwrap();
        let file = "databases/default/tables/public_notes.yaml";
        assert!(
            dropped.iter().any(|e| e.path == file && e.after.is_empty()),
            "{dropped:?}"
        );
        let databases = dropped
            .iter()
            .find(|e| e.path == "databases/databases.yaml")
            .unwrap();
        assert!(
            databases.after.contains("drop_tables"),
            "{}",
            databases.after
        );
        let mut after = documents.clone();
        for edit in &dropped {
            if edit.after.is_empty() {
                after.remove(&edit.path);
            } else {
                after.insert(edit.path.clone(), edit.after.clone());
            }
        }
        assert!(!after["databases/default/tables/tables.yaml"].contains("notes"));
        // Asked again, the count is corrected, not added twice.
        let again = drop_table(&after, "default", "notes", 4).unwrap();
        let databases = &again.last().unwrap().after;
        assert_eq!(databases.matches("name: notes").count(), 1, "{databases}");
        assert!(databases.contains("confirm: 4"), "{databases}");
        // And what it wrote loads.
        let dir = crate::config_store::PrivateDir::new("donat-test-drop-table").unwrap();
        let docs: Vec<_> = after
            .into_iter()
            .map(|(path, content)| crate::config_store::Document { path, content })
            .collect();
        crate::config_store::write_dir(dir.path(), &docs).unwrap();
        let metadata = donat_metadata::load_metadata_dir(dir.path()).unwrap();
        assert_eq!(metadata.sources[0].drop_tables[0].name, "notes");

        // A table tracked as the database has it is never dropped from here.
        let tracked = applied(
            draft(),
            &add_table(&draft(), "default", "public", "pets").unwrap(),
        );
        assert!(
            drop_table(&tracked, "default", "pets", 0)
                .unwrap_err()
                .contains("only tables it made")
        );
    }

    #[test]
    fn a_table_is_created_with_its_columns_and_a_column_added_once() {
        let edits = create_table(
            &draft(),
            "default",
            NewTable {
                schema: "public",
                name: "orders",
                columns: &[
                    column("{ name: id, type: bigint, generated: identity }"),
                    column("{ name: total, type: 'numeric(10,2)', required: true }"),
                ],
                primary_key: &["id".into()],
                unique: &[],
                indexes: &[],
            },
        )
        .unwrap();
        insta::assert_snapshot!(edits[0].after);
        let documents = applied(draft(), &edits);
        let note = column("{ name: note, type: text }");
        let added = add_column(&documents, "default", "orders", &note).unwrap();
        assert!(added[0].after.contains("name: note"), "{}", added[0].after);
        let documents = applied(documents, &added);
        assert_eq!(
            add_column(&documents, "default", "orders", &note).unwrap(),
            []
        );
        assert!(
            add_column(
                &documents,
                "default",
                "orders",
                &column("{ name: note, type: integer }")
            )
            .unwrap_err()
            .contains("declared differently")
        );
        assert!(
            create_table(
                &documents,
                "default",
                NewTable {
                    schema: "public",
                    name: "orders",
                    columns: std::slice::from_ref(&note),
                    primary_key: &[],
                    unique: &[],
                    indexes: &[]
                },
            )
            .unwrap_err()
            .contains("already in the configuration")
        );
        assert!(
            create_table(
                &documents,
                "default",
                NewTable {
                    schema: "public",
                    name: "x",
                    columns: &[column("{ name: a, type: money }")],
                    primary_key: &[],
                    unique: &[],
                    indexes: &[]
                },
            )
            .unwrap_err()
            .contains("is not a type")
        );
    }

    #[test]
    fn a_column_is_renamed_by_its_declaration_and_dropped_with_a_confirmed_count() {
        let edits = create_table(
            &draft(),
            "default",
            NewTable {
                schema: "public",
                name: "orders",
                columns: &[
                    column("{ name: id, type: bigint }"),
                    column("{ name: code, type: text }"),
                    column("{ name: note, type: text }"),
                ],
                primary_key: &[],
                unique: &[],
                indexes: &[],
            },
        )
        .unwrap();
        let documents = applied(draft(), &edits);
        let renamed = rename_column(&documents, "default", "orders", "code", "sku").unwrap();
        assert!(
            renamed[0].after.contains("name: sku"),
            "{}",
            renamed[0].after
        );
        assert!(
            renamed[0].after.contains("renamed_from: code"),
            "{}",
            renamed[0].after
        );
        let documents = applied(documents, &renamed);
        let dropped = drop_column(&documents, "default", "orders", "note", 3).unwrap();
        assert!(
            dropped[0]
                .after
                .contains("drop_columns:\n- name: note\n  confirm: 3"),
            "{}",
            dropped[0].after
        );
        assert!(
            !dropped[0].after.contains("- name: note\n  type"),
            "{}",
            dropped[0].after
        );
        assert!(
            rename_column(&documents, "default", "orders", "nope", "x")
                .unwrap_err()
                .contains("no column `nope`")
        );
    }

    #[test]
    fn an_index_is_added_once_on_declared_columns() {
        let edits = create_table(
            &draft(),
            "default",
            NewTable {
                schema: "public",
                name: "orders",
                columns: &[
                    column("{ name: id, type: bigint }"),
                    column("{ name: placed, type: date }"),
                ],
                primary_key: &[],
                unique: &[],
                indexes: &[],
            },
        )
        .unwrap();
        let documents = applied(draft(), &edits);
        let added = add_index(&documents, "default", "orders", &["placed".into()]).unwrap();
        assert!(
            added[0].after.contains("indexes:\n- columns:\n  - placed"),
            "{}",
            added[0].after
        );
        let documents = applied(documents, &added);
        assert_eq!(
            add_index(&documents, "default", "orders", &["placed".into()]).unwrap(),
            []
        );
        assert!(
            add_index(&documents, "default", "orders", &["nope".into()])
                .unwrap_err()
                .contains("no column `nope`")
        );
    }

    #[test]
    fn a_database_is_connected_once_and_listed_with_its_tables() {
        let edits = add_source(&draft(), "crm", "APP_CRM_DATABASE_URL").unwrap();
        insta::assert_snapshot!(edits[0].after);
        assert_eq!(edits[1].path, "databases/crm/tables/tables.yaml");
        let documents = applied(draft(), &edits);
        assert!(
            add_source(&documents, "crm", "APP_X")
                .unwrap_err()
                .contains("already has a source")
        );
        assert!(
            add_source(&documents, "Bad", "APP_X")
                .unwrap_err()
                .contains("not a source name")
        );
        let documents = applied(
            documents.clone(),
            &add_table(&documents, "crm", "public", "accounts").unwrap(),
        );
        let listed = list_tables(&documents).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].source, "crm");
        assert_eq!(listed[0].tables[0].table, "public.accounts");
        assert!(!listed[0].tables[0].owned);
    }

    #[test]
    fn a_tracked_table_gets_no_column_from_the_configuration() {
        let documents = applied(
            draft(),
            &add_table(&draft(), "default", "public", "pets").unwrap(),
        );
        assert!(
            add_column(
                &documents,
                "default",
                "pets",
                &column("{ name: a, type: text }")
            )
            .unwrap_err()
            .contains("shape is the database's")
        );
    }

    #[test]
    fn the_editors_are_replaced_and_never_emptied() {
        let edits = set_editors(
            &draft(),
            &["owner".into(), "analyst".into(), "owner".into()],
        )
        .unwrap();
        assert_eq!(edits[0].after, "editors:\n- owner\n- analyst\n");
        let documents = applied(draft(), &edits);
        assert_eq!(
            crate::config_store::editors(&[crate::config_store::Document {
                path: "configuration.yaml".into(),
                content: documents["configuration.yaml"].clone(),
            }])
            .unwrap(),
            ["owner", "analyst"]
        );
        assert_eq!(
            set_editors(&documents, &["owner".into(), "analyst".into()]).unwrap(),
            []
        );
        assert!(
            set_editors(&documents, &[])
                .unwrap_err()
                .contains("at least one editor")
        );
        assert!(
            set_editors(&documents, &["Owner".into()])
                .unwrap_err()
                .contains("not a role name")
        );
    }

    #[test]
    fn a_table_included_with_the_tag_is_found() {
        let mut documents = draft();
        documents.insert(
            "databases/default/tables/tables.yaml".into(),
            "- !include public_pets.yaml\n".into(),
        );
        documents.insert(
            "databases/default/tables/public_pets.yaml".into(),
            "table: { schema: public, name: pets }\n".into(),
        );
        assert_eq!(
            add_table(&documents, "default", "public", "pets").unwrap(),
            []
        );
        let edits = grant_select(
            &documents,
            "default",
            "pets",
            "customer",
            &["id".into()],
            None,
        )
        .unwrap();
        assert_eq!(edits[0].path, "databases/default/tables/public_pets.yaml");
    }

    #[test]
    fn what_the_configuration_does_not_have_is_refused_with_what_it_has() {
        let documents = applied(
            draft(),
            &add_table(&draft(), "default", "public", "pets").unwrap(),
        );
        assert_eq!(
            grant_select(
                &documents,
                "default",
                "owners",
                "customer",
                &["id".into()],
                None
            )
            .unwrap_err(),
            "source `default` tracks no table `public.owners`; it tracks: public.pets"
        );
        assert_eq!(
            add_table(&documents, "shop", "public", "pets").unwrap_err(),
            "the configuration has no source `shop`; its sources are: default"
        );
        assert!(
            add_table(&documents, "default", "public", "pets; drop")
                .unwrap_err()
                .contains("is not a table name")
        );
        assert!(
            grant_select(
                &documents,
                "default",
                "pets",
                "customer",
                &["a b".into()],
                None
            )
            .unwrap_err()
            .contains("is not a column name")
        );
    }
}
