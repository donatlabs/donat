//! The configuration tools (ADR platform/010, spec 022 phase 2): the roles the
//! current release names as `editors` read and write the deployment's draft.
//!
//! Nobody else sees them. `tools/list` leaves them out for every other role,
//! and a call by another role is answered exactly as an unknown tool is — the
//! caller learns nothing about the configuration, not even that it exists. A
//! role comes from the verified session only, as for every other tool.
//!
//! The draft never changes what this process serves: these tools write rows
//! in `donat_config`, and publishing a draft is phase 3.

use donat_schema::Session;
use serde_json::{Value as Json, json};

use super::{tool_arguments, tool_err, tool_ok};
use crate::config_store::{Editing, draft, secret, verbs};
use crate::state::SharedState;

pub(crate) const LIST: &str = "config_list_documents";
pub(crate) const READ: &str = "config_read_document";
pub(crate) const WRITE: &str = "config_write_document";
pub(crate) const DELETE: &str = "config_delete_document";
pub(crate) const DIFF: &str = "config_diff";
pub(crate) const ADD_TABLE: &str = "config_add_table";
pub(crate) const GRANT_SELECT: &str = "config_grant_select";
pub(crate) const EDITORS: &str = "config_editors";
pub(crate) const SET_EDITORS: &str = "config_set_editors";
pub(crate) const PUBLISH: &str = "config_publish";
pub(crate) const RELEASES: &str = "config_releases";
pub(crate) const REPUBLISH: &str = "config_republish";
pub(crate) const CREATE_TABLE: &str = "config_create_table";
pub(crate) const ADD_COLUMN: &str = "config_add_column";
pub(crate) const SET_SECRET: &str = "config_set_secret";
pub(crate) const SECRETS: &str = "config_secrets";
pub(crate) const DELETE_SECRET: &str = "config_delete_secret";
pub(crate) const ADD_INDEX: &str = "config_add_index";
pub(crate) const ADD_SOURCE: &str = "config_add_source";
pub(crate) const TABLES: &str = "config_tables";
pub(crate) const RENAME_COLUMN: &str = "config_rename_column";
pub(crate) const DROP_COLUMN: &str = "config_drop_column";
pub(crate) const DROP_TABLE: &str = "config_drop_table";

const NAMES: [&str; 23] = [
    LIST,
    READ,
    WRITE,
    DELETE,
    DIFF,
    ADD_TABLE,
    GRANT_SELECT,
    EDITORS,
    SET_EDITORS,
    PUBLISH,
    RELEASES,
    REPUBLISH,
    CREATE_TABLE,
    ADD_COLUMN,
    SET_SECRET,
    SECRETS,
    DELETE_SECRET,
    ADD_INDEX,
    ADD_SOURCE,
    TABLES,
    RENAME_COLUMN,
    DROP_COLUMN,
    DROP_TABLE,
];

/// The tools, for a role the current release names as an editor; none for
/// any other role, and none when the process does not serve from a release.
pub(crate) fn tool_defs(state: &SharedState, session: &Session) -> Vec<Json> {
    match editing_for(state, session) {
        Some(_) => defs(),
        None => Vec::new(),
    }
}

/// What the caller may edit, when they are an editor: a role the current
/// release names, reached through a verified session — never the role an
/// unauthenticated request runs as, whatever the release says (boot refuses
/// that release; this holds even if it did not).
fn editing_for(state: &SharedState, session: &Session) -> Option<Editing> {
    let editing = state.configuration.read().ok()?.clone()?;
    let anonymous = state.unauthorized_role.as_deref() == Some(session.role.as_str());
    (editing.admits(&session.role) && !anonymous).then_some(editing)
}

fn defs() -> Vec<Json> {
    let annotations = |title: &str, read_only: bool, destructive: bool| {
        json!({ "title": title, "readOnlyHint": read_only, "destructiveHint": destructive,
                "idempotentHint": true, "openWorldHint": false })
    };
    let path = json!({ "type": "string", "description": "The document's path in the configuration, e.g. `databases/default/tables/tables.yaml`." });
    let empty = json!({ "type": "object", "properties": {}, "additionalProperties": false });
    vec![
        json!({
            "name": LIST,
            "title": "List the configuration's documents",
            "annotations": annotations("List the configuration's documents", true, false),
            "description": "List the documents of this deployment's configuration draft — its databases, tables, permissions and the rest, one YAML document each — with their sizes. The draft starts as a copy of the configuration being served and changes only when you write it; nothing you write is served until the draft is published. Returns {\"documents\": [{\"path\", \"bytes\"}]}.",
            "inputSchema": empty,
        }),
        json!({
            "name": READ,
            "title": "Read a configuration document",
            "annotations": annotations("Read a configuration document", true, false),
            "description": "Read one document of the configuration draft. Returns {\"path\", \"content\"}.",
            "inputSchema": { "type": "object", "properties": { "path": path }, "required": ["path"], "additionalProperties": false },
        }),
        json!({
            "name": WRITE,
            "title": "Write a configuration document",
            "annotations": annotations("Write a configuration document", false, false),
            "description": format!("Write one document of the configuration draft, replacing what the draft has at that path. The content is YAML in the format of a donat metadata directory, at most {} bytes. Nothing is served until the draft is published; call config_diff to see what you changed.", draft::MAX_DOCUMENT_BYTES),
            "inputSchema": {
                "type": "object",
                "properties": { "path": path, "content": { "type": "string", "description": "The whole document, as YAML." } },
                "required": ["path", "content"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": DELETE,
            "title": "Delete a configuration document",
            "annotations": annotations("Delete a configuration document", false, true),
            "description": "Delete one document of the configuration draft. Nothing is served differently until the draft is published. Returns {\"deleted\": true} or {\"deleted\": false} when the draft has no such document.",
            "inputSchema": { "type": "object", "properties": { "path": path }, "required": ["path"], "additionalProperties": false },
        }),
        json!({
            "name": DIFF,
            "title": "What the draft changes",
            "annotations": annotations("What the draft changes", true, false),
            "description": "Every document the draft has differently from the configuration being served: added, changed or deleted, with the text before and after. Show it to the person before they publish. Returns {\"release\", \"changes\": [{\"path\", \"kind\", \"before\", \"after\"}]}.",
            "inputSchema": empty,
        }),
        json!({
            "name": ADD_TABLE,
            "title": "Track a table",
            "annotations": annotations("Track a table", false, false),
            "description": "Track a table of one of the deployment's databases in the configuration draft, so roles can be granted access to it: the table's own document and its line in the source's tables list. A table already tracked changes nothing. Nobody can read it until a role is granted columns (config_grant_select). Returns {\"edits\": [{\"path\", \"before\", \"after\"}]}, the documents it wrote.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string", "description": "The database, as the configuration names it; `default` for the deployment's own." },
                    "schema": { "type": "string", "description": "The table's Postgres schema, usually `public`." },
                    "name": { "type": "string", "description": "The table's name." }
                },
                "required": ["source", "schema", "name"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": GRANT_SELECT,
            "title": "Let a role read a table",
            "annotations": annotations("Let a role read a table", false, false),
            "description": "Let a role read some columns of a tracked table, in the configuration draft: a new select permission, or the columns added to the one the role has. `filter` limits the rows, in the metadata's boolean expression form (e.g. {\"owner_id\": {\"_eq\": \"X-Donat-User-Id\"}} for a person's own rows); without one a new permission admits every row, so say why when that is meant. Returns {\"edits\": [...]}, the documents it wrote.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "table": { "type": "string", "description": "`schema.name`, or a name in `public`." },
                    "role": { "type": "string" },
                    "columns": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "filter": { "type": "object" }
                },
                "required": ["source", "table", "role", "columns"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": EDITORS,
            "title": "Who edits the configuration",
            "annotations": annotations("Who edits the configuration", true, false),
            "description": "The roles that may change this deployment's configuration: those the configuration being served names, and those the draft names, which become the editors once the draft is published. Returns {\"served\": [role], \"draft\": [role]}.",
            "inputSchema": empty,
        }),
        json!({
            "name": SET_EDITORS,
            "title": "Choose who edits the configuration",
            "annotations": annotations("Choose who edits the configuration", false, false),
            "description": "Set the roles that may change this deployment's configuration, in the draft: they become the editors once the draft is published. At least one; a role left out loses these tools after publishing, so keep the person's own role unless they say otherwise. Returns {\"edits\": [...]}.",
            "inputSchema": {
                "type": "object",
                "properties": { "editors": { "type": "array", "items": { "type": "string" }, "minItems": 1 } },
                "required": ["editors"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": PUBLISH,
            "title": "Publish the draft",
            "annotations": annotations("Publish the draft", false, false),
            "description": "Publish the configuration draft: it becomes a release waiting for the applier, which checks it against the database and makes it the configuration being served, or refuses it and says why (config_releases). Show the person config_diff and have them agree before you publish. While the release waits, the draft cannot be changed. Returns {\"release\", \"state\": \"queued\"}.",
            "inputSchema": empty,
        }),
        json!({
            "name": RELEASES,
            "title": "Releases of the configuration",
            "annotations": annotations("Releases of the configuration", true, false),
            "description": "The latest releases of the configuration, newest first: which one is served (`current`), which waits for the applier (`queued`), which were refused and why (`outcome`). Returns {\"releases\": [{\"number\", \"state\", \"current\", \"outcome\", \"created_by\", \"created_at\", \"decided_at\"}]}.",
            "inputSchema": empty,
        }),
        json!({
            "name": REPUBLISH,
            "title": "Publish an earlier release again",
            "annotations": annotations("Publish an earlier release again", false, true),
            "description": "Undo a change by publishing an earlier release again: a new release with that release's documents, decided by the applier like any other. Refused while the draft has changes that are not published, unless `discard_draft` is true — once applied, the draft is that release. Returns {\"release\", \"state\": \"queued\"}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "release": { "type": "integer", "description": "The number of a release that was served once." },
                    "discard_draft": { "type": "boolean" }
                },
                "required": ["release"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": CREATE_TABLE,
            "title": "Create a table",
            "annotations": annotations("Create a table", false, false),
            "description": "Create a new table in one of the deployment's databases, in the configuration draft: its columns, its primary key. The applier creates it in the database when the draft is published; nobody can read it until a role is granted columns (config_grant_select). Column types: text, integer, bigint, smallint, boolean, uuid, jsonb, date, timestamptz, double precision, numeric, numeric(p,s), varchar(n). `required: true` means every row has a value; `default` is a literal or {\"function\": \"now\" | \"gen_random_uuid\" | \"current_date\"}; `generated: \"identity\"` numbers the rows (an integer key). Returns {\"edits\": [...]}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string", "description": "The database; `default` for the deployment's own." },
                    "schema": { "type": "string", "description": "Usually `public`." },
                    "name": { "type": "string", "description": "Lower-case letters, digits and `_`." },
                    "columns": { "type": "array", "minItems": 1, "items": column_schema() },
                    "primary_key": { "type": "array", "items": { "type": "string" } },
                    "unique": { "type": "array", "description": "Sets of columns no two rows share.", "items": { "type": "array", "items": { "type": "string" } } },
                    "indexes": { "type": "array", "description": "The column lists the table is looked up by; each becomes an index.", "items": { "type": "array", "items": { "type": "string" } } }
                },
                "required": ["source", "schema", "name", "columns"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": ADD_COLUMN,
            "title": "Add a column",
            "annotations": annotations("Add a column", false, false),
            "description": "Add a column to a table the configuration created (config_create_table), in the draft; the applier adds it when the draft is published. A required column needs a default, since the rows already there need a value. Columns of a table whose shape is the database's are not changed here. Returns {\"edits\": [...]}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "table": { "type": "string", "description": "`schema.name`, or a name in `public`." },
                    "column": column_schema()
                },
                "required": ["source", "table", "column"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": SET_SECRET,
            "title": "Keep a secret",
            "annotations": annotations("Keep a secret", false, false),
            "description": "Keep a secret — an API key, a token, a password — as the value of a variable a declaration reads (`value_from_env: APP_STRIPE_KEY`, `from_env: …`). It is sealed, takes effect on every serving process within half a minute, and no configuration tool shows it again: config_secrets lists only names (a declaration that sends the variable somewhere sends it there, as with any environment variable). Ask the person for the value; never invent one, and never repeat it back. A variable the deployment's environment sets is changed there, not here. Returns {\"kept\": variable}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "variable": { "type": "string", "description": "Upper-case letters, digits and `_`, e.g. APP_STRIPE_KEY." },
                    "value": { "type": "string" }
                },
                "required": ["variable", "value"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": SECRETS,
            "title": "The kept secrets",
            "annotations": annotations("The kept secrets", true, false),
            "description": "The secrets kept for this deployment, by variable, with who wrote each and when — never a value. Returns {\"secrets\": [{\"variable\", \"updated_by\", \"updated_at\"}]}.",
            "inputSchema": empty,
        }),
        json!({
            "name": DELETE_SECRET,
            "title": "Stop keeping a secret",
            "annotations": annotations("Stop keeping a secret", false, true),
            "description": "Stop keeping a secret: a declaration that reads its variable no longer gets a value from it. Returns {\"deleted\": true | false}.",
            "inputSchema": {
                "type": "object",
                "properties": { "variable": { "type": "string" } },
                "required": ["variable"],
                "additionalProperties": false
            },
        }),
        add_index_def(),
    ]
    .into_iter()
    .chain(source_defs())
    .chain(column_change_defs())
    .collect::<Vec<_>>()
}

fn source_defs() -> Vec<Json> {
    let annotations = |title: &str, read_only: bool| {
        json!({ "title": title, "readOnlyHint": read_only, "destructiveHint": false,
                "idempotentHint": true, "openWorldHint": false })
    };
    vec![
        json!({
            "name": ADD_SOURCE,
            "title": "Connect a database",
            "annotations": annotations("Connect a database", false),
            "description": "Connect another Postgres database to this deployment, in the draft, as a source its tables can be tracked from (config_add_table) and read by roles (config_grant_select). Its address is read from a variable: keep the address as a secret first (config_set_secret, e.g. APP_CRM_DATABASE_URL = postgresql://…), then name that variable here. Nothing is installed in that database while it is only read. Returns {\"edits\": [...]}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "The source's name: lower-case letters, digits and `_`." },
                    "url_variable": { "type": "string", "description": "The variable holding the database's address." }
                },
                "required": ["name", "url_variable"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": TABLES,
            "title": "The configuration's tables",
            "annotations": annotations("The configuration's tables", true),
            "description": "Every database (source) of the configuration draft and the tables it declares: `owned` tables have their columns declared (the applier creates and changes them), the others are tracked and their shape is the database's. Returns {\"sources\": [{\"source\", \"tables\": [{\"table\", \"owned\", \"columns\"}]}]}.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        }),
    ]
}

fn column_change_defs() -> Vec<Json> {
    let annotations = |title: &str, destructive: bool| {
        json!({ "title": title, "readOnlyHint": false, "destructiveHint": destructive,
                "idempotentHint": false, "openWorldHint": false })
    };
    vec![
        json!({
            "name": RENAME_COLUMN,
            "title": "Rename a column",
            "annotations": annotations("Rename a column", false),
            "description": "Rename a column of a table the configuration created, in the draft. When the draft is published the applier adds the column under its new name and copies the values over; the old column stays, unread, until it is dropped (config_drop_column) in a later release. Returns {\"edits\": [...]}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" }, "table": { "type": "string" },
                    "from": { "type": "string" }, "to": { "type": "string" }
                },
                "required": ["source", "table", "from", "to"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": DROP_COLUMN,
            "title": "Drop a column",
            "annotations": annotations("Drop a column", true),
            "description": "Drop a column of a table the configuration created, in the draft, destroying its values. `confirm` is how many values it destroys: publish with your best count and the applier refuses with the real number if it differs — say that number to the person, and drop only once they agree. The release that drops it must name it nowhere else; if the release being served still does, the column goes once the new release is served. Returns {\"edits\": [...]}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" }, "table": { "type": "string" },
                    "column": { "type": "string" },
                    "confirm": { "type": "integer", "minimum": 0, "description": "The number of values it destroys." }
                },
                "required": ["source", "table", "column", "confirm"],
                "additionalProperties": false
            },
        }),
        json!({
            "name": DROP_TABLE,
            "title": "Drop a table",
            "annotations": annotations("Drop a table", true),
            "description": "Drop a table the configuration created, in the draft, destroying its rows: it leaves the source's tables and `drop_tables` names it. `confirm` is how many rows it destroys: publish with your best count and the applier refuses with the real number if it differs — say that number to the person, and drop only once they agree. Take out every relationship and grant that names it first; a table the database had before the configuration is never dropped. If the release being served still names it, the table goes once the new release is served. Returns {\"edits\": [...]}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "table": { "type": "string", "description": "`schema.name`, or `name` in public." },
                    "confirm": { "type": "integer", "minimum": 0, "description": "The number of rows it destroys." }
                },
                "required": ["source", "table", "confirm"],
                "additionalProperties": false
            },
        }),
    ]
}

fn add_index_def() -> Json {
    json!({
        "name": ADD_INDEX,
        "title": "Add an index",
        "annotations": { "title": "Add an index", "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
        "description": "Add an index to a table the configuration created, in the draft, for a lookup it is read by often (a column people filter or sort on). The applier builds it without blocking reads or writes when the draft is published. Returns {\"edits\": [...]}.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "source": { "type": "string" },
                "table": { "type": "string", "description": "`schema.name`, or a name in `public`." },
                "columns": { "type": "array", "minItems": 1, "items": { "type": "string" } }
            },
            "required": ["source", "table", "columns"],
            "additionalProperties": false
        },
    })
}

fn column_schema() -> Json {
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "type": { "type": "string" },
            "required": { "type": "boolean" },
            "default": {},
            "generated": { "type": "string", "enum": ["identity"] },
            "unique": { "type": "boolean", "description": "No two rows share a value." },
            "check": {
                "type": "object",
                "description": "What every value must be: {min, max} for a number, {min_length, max_length} for text, {one_of: [values]}.",
                "properties": {
                    "min": { "type": "number" }, "max": { "type": "number" },
                    "min_length": { "type": "integer", "minimum": 0 }, "max_length": { "type": "integer", "minimum": 0 },
                    "one_of": { "type": "array", "items": { "type": ["string", "number"] } }
                },
                "additionalProperties": false
            },
            "references": {
                "type": "object",
                "description": "The value is a row of another table: {table, column, on_delete: restrict | cascade | set_null}.",
                "properties": {
                    "table": { "type": "string" },
                    "column": { "type": "string" },
                    "on_delete": { "type": "string", "enum": ["restrict", "cascade", "set_null"] }
                },
                "required": ["table", "column"],
                "additionalProperties": false
            }
        },
        "required": ["name", "type"],
        "additionalProperties": false
    })
}

fn column_arg(value: Option<&Json>) -> Result<donat_metadata::DeclaredColumn, String> {
    serde_json::from_value(value.cloned().ok_or("missing required argument 'column'")?).map_err(
        |error| format!("a column is {{name, type, required?, default?, generated?}}: {error}"),
    )
}

/// What the draft must be before it is queued: documents the loader reads,
/// and at least one editor, so the configuration can be changed again.
fn publishable(documents: &[crate::config_store::Document]) -> Result<(), String> {
    match crate::config_store::editors(documents) {
        Err(error) => return Err(format!("{error:#}")),
        Ok(editors) if editors.is_empty() => {
            return Err(
                "configuration.yaml names no editor: nobody could change the configuration again"
                    .to_string(),
            );
        }
        Ok(_) => {}
    }
    let dir = crate::config_store::PrivateDir::new("donat-publish")
        .map_err(|error| format!("{error:#}"))?;
    crate::config_store::write_dir(dir.path(), documents).map_err(|error| format!("{error:#}"))?;
    donat_metadata::load_metadata_dir(dir.path())
        .map(|_| ())
        .map_err(|error| format!("the draft does not load, so it was not published: {error}"))
}

fn text<'a>(args: &'a Json, name: &str) -> Result<&'a str, String> {
    args.get(name)
        .and_then(Json::as_str)
        .ok_or_else(|| format!("missing required argument '{name}' (a string)"))
}

/// Run a verb over the draft and write what it changed — the read, the verb
/// and the writes in one transaction, so a concurrent edit is never lost.
async fn edit(
    url: &str,
    session: &Session,
    verb: impl FnOnce(&std::collections::BTreeMap<String, String>) -> Result<Vec<verbs::Edit>, String>,
) -> Result<Json, String> {
    let edits = draft::edit(url, &actor(session), verb)
        .await
        .map_err(|error| format!("{error:#}"))?;
    Ok(json!({ "edits": edits }))
}

/// Who the journal names for a write: the person, when the session names one,
/// and the role they act as.
fn actor(session: &Session) -> String {
    match session.var("x-donat-user-id") {
        Some(person) => format!("{person} as {}", session.role),
        None => session.role.clone(),
    }
}

fn path_arg(args: &Json) -> Result<&str, String> {
    args.get("path")
        .and_then(Json::as_str)
        .ok_or_else(|| "missing required argument 'path' (a string)".to_string())
}

/// Answer a configuration tool; `None` when `name` is not one, or the caller
/// is not an editor — the caller then answers as for an unknown tool.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if !NAMES.contains(&name) {
        return None;
    }
    let editing = editing_for(state, session)?;
    Some(match answer(&editing, session, name, params).await {
        Ok(result) => tool_ok(result),
        Err(message) => tool_err(message, None),
    })
}

async fn answer(
    editing: &Editing,
    session: &Session,
    name: &str,
    params: &Json,
) -> Result<Json, String> {
    let url = editing.database_url.as_str();
    let failed = |error: anyhow::Error| format!("{error:#}");
    match name {
        LIST => {
            tool_arguments(params, &[])?;
            let documents = draft::list(url).await.map_err(failed)?;
            Ok(
                json!({ "documents": documents.iter().map(|(path, bytes)| json!({ "path": path, "bytes": bytes })).collect::<Vec<_>>() }),
            )
        }
        READ => {
            let args = tool_arguments(params, &["path"])?;
            let path = path_arg(&args)?;
            match draft::read(url, path).await.map_err(failed)? {
                Some(content) => Ok(json!({ "path": path, "content": content })),
                None => Err(format!(
                    "the draft has no document `{path}`; config_list_documents lists those it has"
                )),
            }
        }
        WRITE => {
            let args = tool_arguments(params, &["path", "content"])?;
            let path = path_arg(&args)?;
            let content = args
                .get("content")
                .and_then(Json::as_str)
                .ok_or("missing required argument 'content' (a string)")?;
            draft::write(url, path, content, &actor(session))
                .await
                .map_err(failed)?;
            Ok(json!({ "written": path }))
        }
        DELETE => {
            let args = tool_arguments(params, &["path"])?;
            let path = path_arg(&args)?;
            let deleted = draft::delete(url, path, &actor(session))
                .await
                .map_err(failed)?;
            Ok(json!({ "deleted": deleted }))
        }
        ADD_TABLE => {
            let args = tool_arguments(params, &["source", "schema", "name"])?;
            let (source, schema, table) = (
                text(&args, "source")?,
                text(&args, "schema")?,
                text(&args, "name")?,
            );
            edit(url, session, |documents| {
                verbs::add_table(documents, source, schema, table)
            })
            .await
        }
        GRANT_SELECT => {
            let args = tool_arguments(params, &["source", "table", "role", "columns", "filter"])?;
            let (source, table, role) = (
                text(&args, "source")?,
                text(&args, "table")?,
                text(&args, "role")?,
            );
            let columns: Vec<String> = args
                .get("columns")
                .and_then(Json::as_array)
                .and_then(|columns| {
                    columns
                        .iter()
                        .map(|c| c.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or("'columns' must be a list of column names")?;
            let filter = match args.get("filter") {
                None | Some(Json::Null) => None,
                Some(filter @ Json::Object(_)) => Some(filter),
                Some(_) => return Err("'filter' must be an object".to_string()),
            };
            edit(url, session, |documents| {
                verbs::grant_select(documents, source, table, role, &columns, filter)
            })
            .await
        }
        EDITORS => {
            tool_arguments(params, &[])?;
            let configuration: Vec<_> = draft::read(url, "configuration.yaml")
                .await
                .map_err(failed)?
                .map(|content| crate::config_store::Document {
                    path: "configuration.yaml".into(),
                    content,
                })
                .into_iter()
                .collect();
            let draft_editors = crate::config_store::editors(&configuration).map_err(failed)?;
            Ok(json!({ "served": editing.editors, "draft": draft_editors }))
        }
        SET_EDITORS => {
            let args = tool_arguments(params, &["editors"])?;
            let editors: Vec<String> = args
                .get("editors")
                .and_then(Json::as_array)
                .and_then(|editors| {
                    editors
                        .iter()
                        .map(|e| e.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or("'editors' must be a list of role names")?;
            edit(url, session, |documents| {
                verbs::set_editors(documents, &editors)
            })
            .await
        }
        CREATE_TABLE => {
            let args = tool_arguments(
                params,
                &[
                    "source",
                    "schema",
                    "name",
                    "columns",
                    "primary_key",
                    "unique",
                    "indexes",
                ],
            )?;
            let sets = |key: &str| -> Result<Vec<Vec<String>>, String> {
                match args.get(key) {
                    None | Some(Json::Null) => Ok(Vec::new()),
                    Some(value) => value
                        .as_array()
                        .and_then(|sets| {
                            sets.iter()
                                .map(|set| {
                                    set.as_array().and_then(|columns| {
                                        columns
                                            .iter()
                                            .map(|c| c.as_str().map(str::to_string))
                                            .collect()
                                    })
                                })
                                .collect()
                        })
                        .ok_or_else(|| format!("'{key}' must be a list of lists of column names")),
                }
            };
            let unique = sets("unique")?;
            let indexes = sets("indexes")?;
            let (source, schema, table) = (
                text(&args, "source")?,
                text(&args, "schema")?,
                text(&args, "name")?,
            );
            let columns = args
                .get("columns")
                .and_then(Json::as_array)
                .ok_or("'columns' must be a list of columns")?
                .iter()
                .map(|column| column_arg(Some(column)))
                .collect::<Result<Vec<_>, _>>()?;
            let primary_key: Vec<String> = match args.get("primary_key") {
                None | Some(Json::Null) => Vec::new(),
                Some(keys) => keys
                    .as_array()
                    .and_then(|keys| {
                        keys.iter()
                            .map(|k| k.as_str().map(str::to_string))
                            .collect()
                    })
                    .ok_or("'primary_key' must be a list of column names")?,
            };
            edit(url, session, |documents| {
                verbs::create_table(
                    documents,
                    source,
                    verbs::NewTable {
                        schema,
                        name: table,
                        columns: &columns,
                        primary_key: &primary_key,
                        unique: &unique,
                        indexes: &indexes,
                    },
                )
            })
            .await
        }
        ADD_COLUMN => {
            let args = tool_arguments(params, &["source", "table", "column"])?;
            let (source, table) = (text(&args, "source")?, text(&args, "table")?);
            let column = column_arg(args.get("column"))?;
            edit(url, session, |documents| {
                verbs::add_column(documents, source, table, &column)
            })
            .await
        }
        SET_SECRET => {
            let args = tool_arguments(params, &["variable", "value"])?;
            let variable = text(&args, "variable")?;
            let value = text(&args, "value")?;
            let prefix = std::env::var(crate::metadata_env::VARIABLE).ok();
            if let Some(refusal) = secret::variable_refusal(
                variable,
                prefix.as_deref(),
                std::env::var_os(variable).is_some(),
            ) {
                return Err(refusal);
            }
            if value.is_empty() || value.len() > secret::MAX_VALUE_BYTES {
                return Err(format!(
                    "a secret's value is 1 to {} bytes",
                    secret::MAX_VALUE_BYTES
                ));
            }
            let key = crate::credentials::SealingKey::from_env().map_err(|_| {
                "this deployment has no DONAT_CREDENTIAL_KEY, so a secret cannot be kept sealed; it is set where the deployment is configured".to_string()
            })?;
            secret::put(url, &key, variable, value, &actor(session))
                .await
                .map_err(failed)?;
            // This process holds it at once; the others on their next look.
            secret::hold_one(variable, value.to_string());
            Ok(json!({ "kept": variable }))
        }
        SECRETS => {
            tool_arguments(params, &[])?;
            Ok(json!({ "secrets": secret::list(url).await.map_err(failed)? }))
        }
        DELETE_SECRET => {
            let args = tool_arguments(params, &["variable"])?;
            let variable = text(&args, "variable")?;
            let deleted = secret::delete(url, variable, &actor(session))
                .await
                .map_err(failed)?;
            if deleted {
                secret::let_go(variable);
            }
            Ok(json!({ "deleted": deleted }))
        }
        ADD_INDEX => {
            let args = tool_arguments(params, &["source", "table", "columns"])?;
            let (source, table) = (text(&args, "source")?, text(&args, "table")?);
            let columns: Vec<String> = args
                .get("columns")
                .and_then(Json::as_array)
                .and_then(|columns| {
                    columns
                        .iter()
                        .map(|c| c.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or("'columns' must be a list of column names")?;
            edit(url, session, |documents| {
                verbs::add_index(documents, source, table, &columns)
            })
            .await
        }
        RENAME_COLUMN => {
            let args = tool_arguments(params, &["source", "table", "from", "to"])?;
            let (source, table, from, to) = (
                text(&args, "source")?,
                text(&args, "table")?,
                text(&args, "from")?,
                text(&args, "to")?,
            );
            edit(url, session, |documents| {
                verbs::rename_column(documents, source, table, from, to)
            })
            .await
        }
        DROP_COLUMN => {
            let args = tool_arguments(params, &["source", "table", "column", "confirm"])?;
            let (source, table, column) = (
                text(&args, "source")?,
                text(&args, "table")?,
                text(&args, "column")?,
            );
            let confirm = args
                .get("confirm")
                .and_then(Json::as_i64)
                .filter(|n| *n >= 0)
                .ok_or("'confirm' must be the number of values the column holds")?;
            edit(url, session, |documents| {
                verbs::drop_column(documents, source, table, column, confirm)
            })
            .await
        }
        DROP_TABLE => {
            let args = tool_arguments(params, &["source", "table", "confirm"])?;
            let (source, table) = (text(&args, "source")?, text(&args, "table")?);
            let confirm = args
                .get("confirm")
                .and_then(Json::as_i64)
                .filter(|n| *n >= 0)
                .ok_or("'confirm' must be the number of rows the table holds")?;
            edit(url, session, |documents| {
                verbs::drop_table(documents, source, table, confirm)
            })
            .await
        }
        ADD_SOURCE => {
            let args = tool_arguments(params, &["name", "url_variable"])?;
            let (name, variable) = (text(&args, "name")?, text(&args, "url_variable")?);
            edit(url, session, |documents| {
                verbs::add_source(documents, name, variable)
            })
            .await
        }
        TABLES => {
            tool_arguments(params, &[])?;
            let documents = draft::read_all(url).await.map_err(failed)?;
            Ok(json!({ "sources": verbs::list_tables(&documents)? }))
        }
        PUBLISH => {
            tool_arguments(params, &[])?;
            let release = draft::publish(url, &actor(session), |documents| {
                // Writing and loading the draft is file work: off the runtime.
                tokio::task::block_in_place(|| publishable(documents))
            })
            .await
            .map_err(failed)?;
            Ok(json!({ "release": release, "state": "queued" }))
        }
        RELEASES => {
            tool_arguments(params, &[])?;
            let releases = draft::releases(url, 50).await.map_err(failed)?;
            Ok(json!({ "releases": releases }))
        }
        REPUBLISH => {
            let args = tool_arguments(params, &["release", "discard_draft"])?;
            let release = args
                .get("release")
                .and_then(Json::as_i64)
                .ok_or("missing required argument 'release' (a release number)")?;
            let discard = args
                .get("discard_draft")
                .and_then(Json::as_bool)
                .unwrap_or(false);
            let queued = draft::republish(url, release, discard, &actor(session))
                .await
                .map_err(failed)?;
            Ok(json!({ "release": queued, "state": "queued" }))
        }
        _ => {
            tool_arguments(params, &[])?;
            let changes = draft::diff(url).await.map_err(failed)?;
            Ok(json!({ "release": editing.release, "changes": changes }))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_names_are_the_ones_the_loader_reserves() {
        assert_eq!(super::NAMES, donat_metadata::CONFIGURATION_TOOL_NAMES);
    }
}
