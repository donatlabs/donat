//! The engine's journal tools (ADR api-surfaces 025): `list_calls`,
//! `call_totals` and `describe_journal`, published by `journal:` in
//! `mcp.yaml` to the roles it names.
//!
//! Every answer is scoped by the verified session and by nothing a call
//! says. The tenant is the caller's claim, read through the registry's
//! serving gate in a tenanted deployment, and is applied to every statement.
//! A reader declared `rows: own` reads the calls its own person made, so its
//! session must name one; `rows: shared` reads every call of its tenant. A
//! role the section does not name is told the tool does not exist, as for a
//! tool nobody published.
//!
//! Each tool is one statement. The SQL is assembled from fixed fragments —
//! which filters a call gave and which groupings it asked for — and every
//! value, a recorded variable's name among them, is a parameter.

use donat_metadata::journal::{CALL_TOTALS, DESCRIBE_JOURNAL, JournalRows, LIST_CALLS};
use donat_schema::Session;
use serde_json::{Map as JsonMap, Value as Json, json};
use tokio_postgres::types::ToSql;

use crate::journal::JournalStore;
use crate::mcp::{tool_arguments, tool_err, tool_ok};
use crate::state::{Engine, SharedState};

/// How many calls a page holds when it is not told.
const DEFAULT_LIMIT: i64 = 50;
/// The most calls one page holds.
const MAX_LIMIT: i64 = 100;
/// How many groups a page of totals holds when it is not told.
const DEFAULT_TOTALS_LIMIT: i64 = 100;
/// The most groups one page of totals holds.
const MAX_TOTALS_LIMIT: i64 = 1_000;
/// The most groupings one `call_totals` asks for.
const MAX_GROUPINGS: usize = 3;
const SURFACES: [&str; 3] = ["graphql", "mcp", "rest"];
const STATUSES: [&str; 3] = ["ok", "refused", "error"];
/// The groupings every deployment has, in the order a refusal names them.
const GROUPINGS: [&str; 6] = ["person", "role", "tool", "surface", "status", "day"];
/// A time as the tools show one: UTC, to the millisecond.
const TIME_FORMAT: &str = "'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'";

/// The filters both reading tools take.
const FILTERS: [&str; 7] = ["from", "to", "tool", "subject", "role", "surface", "status"];

fn filter_properties() -> JsonMap<String, Json> {
    let mut properties = JsonMap::new();
    properties.insert(
        "from".into(),
        json!({ "type": "string", "format": "date-time", "description": "Calls that started at or after this time, such as 2026-12-01T00:00:00Z." }),
    );
    properties.insert(
        "to".into(),
        json!({ "type": "string", "format": "date-time", "description": "Calls that started before this time." }),
    );
    properties.insert(
        "tool".into(),
        json!({ "type": "string", "description": "Only calls of this operation: a tool's name, a RESTified endpoint's name, or a GraphQL operation as listed (`query product`)." }),
    );
    properties.insert(
        "subject".into(),
        json!({ "type": "string", "description": "Only calls this person made." }),
    );
    properties.insert(
        "role".into(),
        json!({ "type": "string", "description": "Only calls made in this role." }),
    );
    properties.insert(
        "surface".into(),
        json!({ "type": "string", "enum": SURFACES }),
    );
    properties.insert(
        "status".into(),
        json!({ "type": "string", "enum": STATUSES }),
    );
    properties
}

fn annotations(title: &str) -> Json {
    json!({
        "title": title,
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

/// The definition `tools/list` gives `list_calls`.
pub(crate) fn list_calls_def(rows: JournalRows) -> Json {
    let whose = match rows {
        JournalRows::Own => "Only calls you made are listed.",
        JournalRows::Shared => "Every call made in your tenant is listed.",
    };
    let mut properties = filter_properties();
    properties.insert(
        "limit".into(),
        json!({ "type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": "At most this many; 50 when left out." }),
    );
    properties.insert(
        "after".into(),
        json!({ "type": "string", "description": "The `next` a previous call returned." }),
    );
    json!({
        "name": LIST_CALLS,
        "description": format!("List calls made into this deployment, newest first: when each started (`started_at`, UTC), how long it took (`duration_ms`), where it came in (`surface`: graphql, mcp or rest), what it called (`operation`; a GraphQL request's own name is `operation_name`), who made it (`role`, `subject`, and the session values the deployment records in `recorded`), and how it ended (`status`: ok, refused or error, with `error_code`). Arguments and results are never kept. {whose} Returns {{\"calls\": [...], \"next\": ...}}: while `next` is not null there are more - call again with `after` set to it."),
        "annotations": annotations("List Calls"),
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "additionalProperties": false
        }
    })
}

/// The definition `tools/list` gives `call_totals`.
pub(crate) fn call_totals_def(store: &JournalStore, rows: JournalRows) -> Json {
    let whose = match rows {
        JournalRows::Own => "Only calls you made are counted.",
        JournalRows::Shared => "Every call made in your tenant is counted.",
    };
    let groupings: Vec<String> = GROUPINGS
        .iter()
        .map(|grouping| grouping.to_string())
        .chain(store.record.iter().cloned())
        .collect();
    let mut properties = filter_properties();
    properties.insert(
        "by".into(),
        json!({
            "type": "array",
            "items": { "type": "string", "enum": groupings },
            "minItems": 1,
            "maxItems": MAX_GROUPINGS,
            "uniqueItems": true,
            "description": "What to count per: person, role, tool, surface, status, day (UTC), or a session value the deployment records. [\"tool\"] when left out."
        }),
    );
    properties.insert(
        "limit".into(),
        json!({ "type": "integer", "minimum": 1, "maximum": MAX_TOTALS_LIMIT, "description": "At most this many groups; 100 when left out." }),
    );
    properties.insert(
        "after".into(),
        json!({ "type": "string", "description": "The `next` a previous call returned." }),
    );
    json!({
        "name": CALL_TOTALS,
        "description": format!("Count calls made into this deployment per person, role, tool, surface, status, day or recorded session value, most calls first. Each group carries its keys and `calls`, `ok`, `refused`, `error` and `average_ms`. {whose} Returns {{\"totals\": [...], \"next\": ...}}: while `next` is not null there are more groups - call again with `after` set to it."),
        "annotations": annotations("Call Totals"),
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "additionalProperties": false
        }
    })
}

/// The definition `tools/list` gives `describe_journal`.
pub(crate) fn describe_journal_def() -> Json {
    json!({
        "name": DESCRIBE_JOURNAL,
        "description": "Say what this deployment journals: how many days a call is kept (`retention_days`), which session variable names the person (`subject`), which session values are recorded beside each call (`recorded`), which roles read the journal and whose calls each reads (`readers`, `rows`: own or shared), and whose calls you read (`your_rows`).",
        "annotations": annotations("Describe Journal"),
        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
    })
}

/// The journal tools `role` is listed, in order.
pub(crate) fn tool_defs(engine: &Engine, role: &str) -> Vec<Json> {
    let Some(store) = &engine.journal else {
        return Vec::new();
    };
    let Some(rows) = store.rows_of(role) else {
        return Vec::new();
    };
    vec![
        list_calls_def(rows),
        call_totals_def(store, rows),
        describe_journal_def(),
    ]
}

/// Answer a call of one of the journal tools, or nothing when `name` is not
/// one, the deployment keeps no journal, or the journal is not published to
/// the caller's role — in which case the name is nobody's for this caller and
/// the call is an unknown tool like any other.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if ![LIST_CALLS, CALL_TOTALS, DESCRIBE_JOURNAL].contains(&name) {
        return None;
    }
    let engine = state.engine_snapshot().await;
    let store = engine.journal.clone()?;
    let rows = store.rows_of(&session.role)?;
    let answer = match name {
        DESCRIBE_JOURNAL => describe_journal(&store, rows, params),
        LIST_CALLS => list_calls(&engine, &store, rows, session, params).await,
        _ => call_totals(&engine, &store, rows, session, params).await,
    };
    Some(match answer {
        Ok(result) => tool_ok(result),
        Err(message) => tool_err(message, None),
    })
}

fn describe_journal(
    store: &JournalStore,
    rows: JournalRows,
    params: &Json,
) -> Result<Json, String> {
    tool_arguments(params, &[])?;
    let readers: Vec<Json> = store
        .declared
        .permissions
        .iter()
        .map(|reader| json!({ "role": reader.role, "rows": reader.rows.as_str() }))
        .collect();
    Ok(json!({
        "retention_days": store.declared.retention_days,
        "subject": store.subject,
        "recorded": store.record,
        "readers": readers,
        "your_rows": rows.as_str(),
        "surfaces": SURFACES,
        "tenanted": store.gate.is_some(),
    }))
}

/// A statement under construction: its text and its parameters, numbered in
/// the order they are added.
struct Statement {
    values: Vec<Box<dyn ToSql + Sync + Send>>,
}

impl Statement {
    fn new() -> Self {
        Self { values: Vec::new() }
    }

    /// Add a parameter and return its placeholder.
    fn bind(&mut self, value: impl ToSql + Sync + Send + 'static) -> String {
        self.values.push(Box::new(value));
        format!("${}", self.values.len())
    }

    fn params(&self) -> Vec<&(dyn ToSql + Sync)> {
        self.values
            .iter()
            .map(|value| value.as_ref() as &(dyn ToSql + Sync))
            .collect()
    }
}

/// An optional string argument.
fn string_argument(args: &Json, key: &str) -> Result<Option<String>, String> {
    match args.get(key).filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .map(|value| Some(value.to_string()))
            .ok_or_else(|| format!("{key} must be a string")),
    }
}

/// An optional argument that must be one of `allowed`.
fn enum_argument(args: &Json, key: &str, allowed: &[&str]) -> Result<Option<String>, String> {
    match string_argument(args, key) {
        Ok(Some(value)) if allowed.contains(&value.as_str()) => Ok(Some(value)),
        Ok(None) => Ok(None),
        _ => Err(format!("{key} must be one of {}", allowed.join(", "))),
    }
}

/// An optional time argument, as text Postgres reads as `timestamptz`.
fn time_argument(args: &Json, key: &str) -> Result<Option<String>, String> {
    let refused = || format!("{key} must be a time such as 2026-12-01T00:00:00Z");
    match string_argument(args, key).map_err(|_| refused())? {
        None => Ok(None),
        Some(value) => chrono::DateTime::parse_from_rfc3339(&value)
            .map(|time| Some(time.to_rfc3339()))
            .map_err(|_| refused()),
    }
}

/// An optional `limit` from 1 to `max`.
fn limit_argument(args: &Json, default: i64, max: i64) -> Result<i64, String> {
    match args.get("limit").filter(|limit| !limit.is_null()) {
        None => Ok(default),
        Some(limit) => limit
            .as_i64()
            .filter(|limit| (1..=max).contains(limit))
            .ok_or_else(|| format!("limit must be an integer from 1 to {max}")),
    }
}

/// `with c as (…)`: the caller's tenant, through the serving gate in a
/// tenanted deployment. Nothing when a tenanted request names no tenant.
fn caller_tenant(
    engine: &Engine,
    store: &JournalStore,
    session: &Session,
    statement: &mut Statement,
) -> Result<String, String> {
    match (&store.gate, &store.serving) {
        (Some(gate), Some(serving)) => {
            let tenant =
                crate::gql::session_tenant(engine, session).ok_or_else(|| no_tenant(engine))?;
            // The gate's text numbers its own two parameters: they go first.
            debug_assert!(statement.values.is_empty());
            statement.bind(tenant);
            statement.bind(serving.clone());
            Ok(format!(
                "with c as (\n    {}\n)",
                gate.served_key(1, 2, "    ")
            ))
        }
        _ => Ok("with c as (select ''::text as tenant)".to_string()),
    }
}

fn no_tenant(engine: &Engine) -> String {
    format!(
        "this deployment is tenanted and the request carries no {}. A tenant is read from a verified token and from nothing else.",
        engine
            .metadata
            .tenancy
            .as_ref()
            .map(|tenancy| tenancy.variable_key())
            .unwrap_or_default()
    )
}

/// The conditions every reading statement shares: the tenant, the caller's
/// own person for `own`, and the filters a call gave.
fn conditions(
    tool: &str,
    store: &JournalStore,
    rows: JournalRows,
    session: &Session,
    args: &Json,
    statement: &mut Statement,
) -> Result<Vec<String>, String> {
    let mut conditions = vec!["l.tenant = c.tenant".to_string()];
    if rows == JournalRows::Own {
        let subject = store.subject_of(session).ok_or_else(|| {
            format!(
                "{tool} needs to know who is asking: the request carries no {}",
                store.subject
            )
        })?;
        conditions.push(format!(
            "l.subject = {}",
            statement.bind(subject.to_string())
        ));
    }
    if let Some(from) = time_argument(args, "from")? {
        conditions.push(format!(
            "l.started_at >= {}::text::timestamptz",
            statement.bind(from)
        ));
    }
    if let Some(to) = time_argument(args, "to")? {
        conditions.push(format!(
            "l.started_at < {}::text::timestamptz",
            statement.bind(to)
        ));
    }
    for (key, column) in [
        ("tool", "operation"),
        ("subject", "subject"),
        ("role", "role"),
    ] {
        if let Some(value) = string_argument(args, key)? {
            conditions.push(format!("l.{column} = {}", statement.bind(value)));
        }
    }
    if let Some(surface) = enum_argument(args, "surface", &SURFACES)? {
        conditions.push(format!("l.surface = {}", statement.bind(surface)));
    }
    if let Some(status) = enum_argument(args, "status", &STATUSES)? {
        conditions.push(format!("l.status = {}", statement.bind(status)));
    }
    Ok(conditions)
}

/// A `list_calls` page position: the start, in microseconds since the epoch,
/// and the id of the last call a page listed.
fn calls_cursor(raw: &str) -> Option<(i64, uuid::Uuid)> {
    let (micros, id) = raw.split_once('.')?;
    Some((micros.parse().ok()?, uuid::Uuid::parse_str(id).ok()?))
}

fn unreadable(tool: &str, error: String) -> String {
    // A failure to read is said, and is not an empty answer: an agent told
    // that nobody called would say so. It is the engine's failure, and is
    // journalled as one.
    crate::journal::note_failure();
    tracing::warn!(target: "donat::journal", %error, tool, "the call journal could not be read");
    format!("{tool} could not read the journal")
}

/// The statement of one `list_calls` call.
fn list_statement(
    engine: &Engine,
    store: &JournalStore,
    rows: JournalRows,
    session: &Session,
    args: &Json,
) -> Result<(String, Statement, i64), String> {
    let mut statement = Statement::new();
    let caller = caller_tenant(engine, store, session, &mut statement)?;
    let mut conditions = conditions(LIST_CALLS, store, rows, session, args, &mut statement)?;
    let limit = limit_argument(args, DEFAULT_LIMIT, MAX_LIMIT)?;
    if let Some(after) = string_argument(args, "after").map_err(|_| after_refusal())? {
        let (micros, id) = calls_cursor(&after).ok_or_else(after_refusal)?;
        conditions.push(format!(
            "(l.started_at, l.id) < ('epoch'::timestamptz + {}::bigint * interval '1 microsecond', {}::uuid)",
            statement.bind(micros),
            statement.bind(id)
        ));
    }
    let sql = format!(
        "\
{caller}
select l.id, to_char(l.started_at at time zone 'UTC', {TIME_FORMAT}) as started_at,
       (extract(epoch from l.started_at) * 1000000)::bigint as cursor_micros,
       l.duration_ms, l.surface, l.operation, l.operation_name, l.role, l.subject,
       l.recorded, l.status, l.error_code, l.request_id
  from donat.call_log l, c
 where {conditions}
 order by l.started_at desc, l.id desc
 limit {limit}",
        conditions = conditions.join("\n   and "),
        limit = statement.bind(limit + 1),
    );
    Ok((sql, statement, limit))
}

fn after_refusal() -> String {
    "after must be the `next` a previous call returned".to_string()
}

async fn list_calls(
    engine: &Engine,
    store: &JournalStore,
    rows: JournalRows,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let allowed: Vec<&str> = FILTERS.iter().copied().chain(["limit", "after"]).collect();
    let args = tool_arguments(params, &allowed)?;
    let (sql, statement, limit) = list_statement(engine, store, rows, session, &args)?;
    let client = store
        .pool(engine)
        .map_err(|error| unreadable(LIST_CALLS, error))?
        .get()
        .await
        .map_err(|error| unreadable(LIST_CALLS, error.to_string()))?;
    let found = client
        .query(sql.as_str(), &statement.params())
        .await
        .map_err(|error| unreadable(LIST_CALLS, crate::journal::database_error(&error)))?;
    let more = found.len() as i64 > limit;
    let page = &found[..found.len().min(limit as usize)];
    let next = more.then(|| page.last()).flatten().map(|row| {
        format!(
            "{}.{}",
            row.get::<_, i64>("cursor_micros"),
            row.get::<_, uuid::Uuid>("id")
        )
    });
    let calls: Vec<Json> = page
        .iter()
        .map(|row| {
            json!({
                "id": row.get::<_, uuid::Uuid>("id").to_string(),
                "started_at": row.get::<_, String>("started_at"),
                "duration_ms": row.get::<_, i32>("duration_ms"),
                "surface": row.get::<_, String>("surface"),
                "operation": row.get::<_, Option<String>>("operation"),
                "operation_name": row.get::<_, Option<String>>("operation_name"),
                "role": row.get::<_, String>("role"),
                "subject": row.get::<_, Option<String>>("subject"),
                "recorded": row.get::<_, Json>("recorded"),
                "status": row.get::<_, String>("status"),
                "error_code": row.get::<_, Option<String>>("error_code"),
                "request_id": row.get::<_, Option<String>>("request_id"),
            })
        })
        .collect();
    Ok(json!({ "calls": calls, "next": next }))
}

/// One grouping of `call_totals`: the key it is answered under and the
/// expression it groups by.
fn grouping(store: &JournalStore, name: &str, statement: &mut Statement) -> Option<String> {
    Some(match name {
        "person" => "l.subject".to_string(),
        "role" => "l.role".to_string(),
        "tool" => "l.operation".to_string(),
        "surface" => "l.surface".to_string(),
        "status" => "l.status".to_string(),
        "day" => "to_char(l.started_at at time zone 'UTC', 'YYYY-MM-DD')".to_string(),
        recorded if store.record.iter().any(|variable| variable == recorded) => {
            format!(
                "l.recorded ->> {}::text",
                statement.bind(recorded.to_string())
            )
        }
        _ => return None,
    })
}

fn unknown_grouping(store: &JournalStore) -> String {
    if store.record.is_empty() {
        "by may name person, role, tool, surface, status or day".to_string()
    } else {
        format!(
            "by may name person, role, tool, surface, status, day, or a recorded session variable: {}",
            store.record.join(", ")
        )
    }
}

/// The groupings a `call_totals` call asks for, `["tool"]` when it names
/// none.
fn groupings(store: &JournalStore, args: &Json) -> Result<Vec<String>, String> {
    let Some(by) = args.get("by").filter(|by| !by.is_null()) else {
        return Ok(vec!["tool".to_string()]);
    };
    let names = by
        .as_array()
        .filter(|names| (1..=MAX_GROUPINGS).contains(&names.len()))
        .ok_or_else(|| "by must name one to three groupings".to_string())?;
    let mut groupings: Vec<String> = Vec::new();
    for name in names {
        let name = name
            .as_str()
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| unknown_grouping(store))?;
        if !GROUPINGS.contains(&name.as_str()) && !store.record.contains(&name) {
            return Err(unknown_grouping(store));
        }
        if groupings.contains(&name) {
            return Err(format!("by names `{name}` twice"));
        }
        groupings.push(name);
    }
    Ok(groupings)
}

/// The statement of one `call_totals` call.
fn totals_statement(
    engine: &Engine,
    store: &JournalStore,
    rows: JournalRows,
    session: &Session,
    args: &Json,
) -> Result<(String, Statement, Vec<String>, i64, i64), String> {
    let mut statement = Statement::new();
    let caller = caller_tenant(engine, store, session, &mut statement)?;
    let conditions = conditions(CALL_TOTALS, store, rows, session, args, &mut statement)?;
    let names = groupings(store, args)?;
    let limit = limit_argument(args, DEFAULT_TOTALS_LIMIT, MAX_TOTALS_LIMIT)?;
    let offset = match string_argument(args, "after").map_err(|_| after_refusal())? {
        None => 0,
        Some(after) => after
            .parse::<i64>()
            .ok()
            .filter(|offset| *offset > 0)
            .ok_or_else(after_refusal)?,
    };
    let expressions: Vec<String> = names
        .iter()
        .map(|name| grouping(store, name, &mut statement).expect("checked above"))
        .collect();
    let keys: Vec<String> = expressions
        .iter()
        .enumerate()
        .map(|(index, expression)| format!("{expression} as g{index}"))
        .collect();
    let positions: Vec<String> = (1..=expressions.len()).map(|n| n.to_string()).collect();
    let order: Vec<String> = (0..expressions.len())
        .map(|index| format!("g{index} asc nulls last"))
        .collect();
    let sql = format!(
        "\
{caller}
select {keys},
       count(*) as calls,
       count(*) filter (where l.status = 'ok') as ok,
       count(*) filter (where l.status = 'refused') as refused,
       count(*) filter (where l.status = 'error') as error,
       round(avg(l.duration_ms))::bigint as average_ms
  from donat.call_log l, c
 where {conditions}
 group by {positions}
 order by calls desc, {order}
 limit {limit} offset {offset}",
        keys = keys.join(", "),
        conditions = conditions.join("\n   and "),
        positions = positions.join(", "),
        order = order.join(", "),
        limit = statement.bind(limit + 1),
        offset = statement.bind(offset),
    );
    Ok((sql, statement, names, limit, offset))
}

async fn call_totals(
    engine: &Engine,
    store: &JournalStore,
    rows: JournalRows,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let allowed: Vec<&str> = FILTERS
        .iter()
        .copied()
        .chain(["by", "limit", "after"])
        .collect();
    let args = tool_arguments(params, &allowed)?;
    let (sql, statement, names, limit, offset) =
        totals_statement(engine, store, rows, session, &args)?;
    let client = store
        .pool(engine)
        .map_err(|error| unreadable(CALL_TOTALS, error))?
        .get()
        .await
        .map_err(|error| unreadable(CALL_TOTALS, error.to_string()))?;
    let found = client
        .query(sql.as_str(), &statement.params())
        .await
        .map_err(|error| unreadable(CALL_TOTALS, crate::journal::database_error(&error)))?;
    let more = found.len() as i64 > limit;
    let page = &found[..found.len().min(limit as usize)];
    let totals: Vec<Json> = page
        .iter()
        .map(|row| {
            let mut group = JsonMap::new();
            for (index, name) in names.iter().enumerate() {
                group.insert(name.clone(), json!(row.get::<_, Option<String>>(index)));
            }
            for count in ["calls", "ok", "refused", "error"] {
                group.insert(count.into(), json!(row.get::<_, i64>(count)));
            }
            group.insert(
                "average_ms".into(),
                json!(row.get::<_, Option<i64>>("average_ms")),
            );
            Json::Object(group)
        })
        .collect();
    let next = more.then(|| (offset + limit).to_string());
    Ok(json!({ "totals": totals, "next": next }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(record: &[&str]) -> JournalStore {
        JournalStore {
            source: "default".to_string(),
            declared: serde_yaml::from_str(
                "permissions:\n  - { role: staff, rows: own }\n  - { role: manager, rows: shared }\n",
            )
            .unwrap(),
            subject: "x-donat-user-id".to_string(),
            record: record.iter().map(|name| name.to_string()).collect(),
            tenant_variable: None,
            serving: None,
            gate: None,
            insert: crate::journal::insert_statement(None),
            tools: Default::default(),
        }
    }

    fn session(role: &str, subject: Option<&str>) -> Session {
        let mut vars = std::collections::HashMap::new();
        vars.insert("x-donat-role".to_string(), role.to_string());
        if let Some(subject) = subject {
            vars.insert("x-donat-user-id".to_string(), subject.to_string());
        }
        Session {
            role: role.to_string(),
            vars,
            backend_request: false,
        }
    }

    fn engine() -> Engine {
        Engine::bootstrap(serde_json::from_value(json!({ "version": 3 })).expect("empty metadata"))
    }

    #[test]
    fn the_list_statement_for_own_and_shared() {
        let store = store(&[]);
        let engine = engine();
        let (own, statement, _) = list_statement(
            &engine,
            &store,
            JournalRows::Own,
            &session("staff", Some("alice")),
            &json!({ "tool": "products_lookup", "from": "2026-12-01T00:00:00Z" }),
        )
        .unwrap();
        assert_eq!(statement.values.len(), 4, "subject, from, tool, limit");
        insta::assert_snapshot!("list_calls_own", own);
        let (shared, _, _) = list_statement(
            &engine,
            &store,
            JournalRows::Shared,
            &session("manager", Some("carol")),
            &json!({ "after": "1700000000000000.6f1c1b8e-3f7a-4d2e-9a51-2b0c8d7e4f10" }),
        )
        .unwrap();
        insta::assert_snapshot!("list_calls_shared_after", shared);
    }

    #[test]
    fn an_own_reader_must_name_a_person() {
        let error = list_statement(
            &engine(),
            &store(&[]),
            JournalRows::Own,
            &session("staff", None),
            &json!({}),
        )
        .err()
        .expect("refused");
        assert_eq!(
            error,
            "list_calls needs to know who is asking: the request carries no x-donat-user-id"
        );
    }

    #[test]
    fn the_totals_statement_groups_by_fixed_expressions_and_bound_names() {
        let store = store(&["x-donat-team-id"]);
        let (sql, statement, names, _, _) = totals_statement(
            &engine(),
            &store,
            JournalRows::Shared,
            &session("manager", Some("carol")),
            &json!({ "by": ["X-Donat-Team-Id", "day"], "status": "ok" }),
        )
        .unwrap();
        assert_eq!(names, ["x-donat-team-id", "day"]);
        assert_eq!(
            statement.values.len(),
            4,
            "status, the variable's name, limit, offset"
        );
        insta::assert_snapshot!("call_totals_by_team_and_day", sql);
    }

    #[test]
    fn groupings_are_checked() {
        let store = store(&["x-donat-team-id"]);
        assert_eq!(groupings(&store, &json!({})).unwrap(), ["tool"]);
        assert_eq!(
            groupings(&store, &json!({ "by": ["x-donat-secret"] })).unwrap_err(),
            "by may name person, role, tool, surface, status, day, or a recorded session variable: x-donat-team-id"
        );
        assert_eq!(
            groupings(&self::store(&[]), &json!({ "by": ["team"] })).unwrap_err(),
            "by may name person, role, tool, surface, status or day"
        );
        assert_eq!(
            groupings(&store, &json!({ "by": ["a", "b", "c", "d"] })).unwrap_err(),
            "by must name one to three groupings"
        );
        assert_eq!(
            groupings(&store, &json!({ "by": ["role", "role"] })).unwrap_err(),
            "by names `role` twice"
        );
    }

    #[test]
    fn a_cursor_is_read_back_exactly() {
        let id = uuid::Uuid::new_v4();
        assert_eq!(
            calls_cursor(&format!("1700000000123456.{id}")),
            Some((1_700_000_000_123_456, id))
        );
        assert_eq!(calls_cursor("yesterday"), None);
        assert_eq!(calls_cursor("12.not-a-uuid"), None);
    }

    #[test]
    fn describe_journal_says_what_was_declared() {
        let store = store(&["x-donat-team-id"]);
        assert_eq!(
            describe_journal(&store, JournalRows::Own, &json!({})).unwrap(),
            json!({
                "retention_days": 30,
                "subject": "x-donat-user-id",
                "recorded": ["x-donat-team-id"],
                "readers": [
                    { "role": "staff", "rows": "own" },
                    { "role": "manager", "rows": "shared" }
                ],
                "your_rows": "own",
                "surfaces": ["graphql", "mcp", "rest"],
                "tenanted": false
            })
        );
    }
}
