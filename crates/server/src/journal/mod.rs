//! The call journal (ADR api-surfaces 025): one row in `donat.call_log` for
//! every call into the engine, where `journal:` in `mcp.yaml` declares one.
//!
//! A call is a GraphQL operation (over HTTP or a websocket), a RESTified
//! endpoint, or an MCP `tools/call`, made under a session that a verified
//! token or an authentication hook established. What a row says about who
//! called is read from that session and from nothing the call said: its role,
//! the person `journal.subject` names, its tenant claim — kept as the tenant
//! registry spells it — and the session variables `journal.record` names. No
//! argument and no result is kept.
//!
//! Writing never blocks or fails the call it records. A call is encoded and
//! pushed onto a bounded in-memory queue ([`queue::CallQueue`]) under a lock
//! nothing awaits inside; a drainable loop writes the queue every
//! `DONAT_CALL_LOG_FLUSH_MILLISECONDS` (one second by default), one
//! multi-row `INSERT` per bounded batch, and once more when the deployment
//! stops. A queue over its budget drops its oldest calls, counts them and
//! says so in the log. A request that no session was resolved for — a token
//! refused, a rate ceiling reached — is the operator's log's business, not
//! the journal's: there is nobody to journal it under.

pub(crate) mod queue;
mod sweep;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, StatusCode};
use donat_catalog::Catalog;
use donat_metadata::Metadata;
use donat_metadata::journal::{
    JOURNAL_TABLE_NAME, JOURNAL_TABLE_SCHEMA, JournalRows, McpJournal, journal_source,
};
use donat_schema::Session;
use serde_json::{Map as JsonMap, Value as Json, json};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::mcp::tenant_gate::ServingGate;
use crate::state::{AppState, Engine, SharedState, SourceRuntime};
use queue::{CallQueue, QueueBudget};

pub use sweep::spawn as spawn_sweep;

/// How often the queue is written unless the deployment says otherwise.
const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// The variable that says otherwise, in milliseconds.
const FLUSH_INTERVAL_VARIABLE: &str = "DONAT_CALL_LOG_FLUSH_MILLISECONDS";
/// How many calls the queue holds before the oldest go, unless the
/// deployment says otherwise.
const DEFAULT_QUEUE_MAX_ROWS: usize = 100_000;
const QUEUE_MAX_ROWS_VARIABLE: &str = "DONAT_CALL_LOG_QUEUE_MAX_ROWS";
/// How many bytes of encoded calls the queue holds before the oldest go.
const DEFAULT_QUEUE_MAX_BYTES: usize = 32 * 1024 * 1024;
const QUEUE_MAX_BYTES_VARIABLE: &str = "DONAT_CALL_LOG_QUEUE_MAX_BYTES";
/// The most rows one insert statement writes.
const STATEMENT_MAX_ROWS: usize = 500;
/// The most bytes of payload one insert statement carries.
const STATEMENT_MAX_BYTES: usize = 1024 * 1024;
/// The longest operation text kept, in bytes. A GraphQL document with a
/// hundred root fields is still one call; its row stays small.
const MAX_OPERATION_BYTES: usize = 512;
/// The longest value kept of a recorded session variable, of the person and
/// of a caller's request id, in bytes.
const MAX_VALUE_BYTES: usize = 256;
/// What a claim that is present and says nothing becomes in a session.
const NULL_CLAIM: &str = "null";

/// Where a call came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Graphql,
    Mcp,
    Rest,
}

impl Surface {
    pub fn as_str(self) -> &'static str {
        match self {
            Surface::Graphql => "graphql",
            Surface::Mcp => "mcp",
            Surface::Rest => "rest",
        }
    }
}

/// What became of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// It was answered.
    Ok,
    /// The engine, a permission or the data's own rules declined it.
    Refused,
    /// The engine or the database could not finish it.
    Error,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Refused => "refused",
            Status::Error => "error",
        }
    }
}

/// The error codes that say a call could not be finished, rather than that
/// it was declined: what the engine answers when the database or the engine
/// itself failed. Every other code is a refusal — the request was not
/// admissible as asked.
const ERROR_CODES: [&str; 3] = ["unexpected", "data-exception", "unavailable"];

/// The status an error code means; a failure that carries no code is an
/// error.
pub(crate) fn status_of_code(code: Option<&str>) -> Status {
    match code {
        Some(code) if !ERROR_CODES.contains(&code) => Status::Refused,
        _ => Status::Error,
    }
}

/// The first error code of a GraphQL-shaped body, or of a REST error body.
fn first_error_code(body: &Json) -> Option<String> {
    body.get("errors")
        .and_then(Json::as_array)
        .and_then(|errors| errors.first())
        .and_then(|error| error.pointer("/extensions/code"))
        .or_else(|| body.get("code"))
        .and_then(Json::as_str)
        .map(str::to_string)
}

/// The outcome of a response with this status and body.
fn outcome_of(http: StatusCode, body: Option<&Json>) -> (Status, Option<String>) {
    let has_errors = body
        .and_then(|body| body.get("errors"))
        .and_then(Json::as_array)
        .is_some_and(|errors| !errors.is_empty());
    if http.is_success() && !has_errors {
        return (Status::Ok, None);
    }
    let code = body.and_then(first_error_code);
    let status = match &code {
        Some(code) => status_of_code(Some(code)),
        None if http.is_server_error() => Status::Error,
        None if http.is_client_error() => Status::Refused,
        None => Status::Error,
    };
    (status, code)
}

/// What an observed MCP call said about how it ended, besides its own words.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Observed {
    /// The first GraphQL error code any execution inside the call answered.
    code: Option<String>,
    /// Whether the engine itself could not finish something the call needed:
    /// a statement of an engine tool that failed.
    failed: bool,
}

tokio::task_local! {
    static OBSERVED: std::cell::RefCell<Observed>;
}

/// Run `call` and return what it returned with what was observed inside it:
/// an MCP tool reports a refusal in its own words, and the first GraphQL error
/// code, or a failure of the engine's own, says which kind it was.
pub(crate) async fn observing<T>(call: impl std::future::Future<Output = T>) -> (T, Observed) {
    OBSERVED
        .scope(std::cell::RefCell::new(Observed::default()), async move {
            let answer = call.await;
            let observed = OBSERVED.with(|observed| std::mem::take(&mut *observed.borrow_mut()));
            (answer, observed)
        })
        .await
}

/// Note a GraphQL response for the call being observed, if one is.
pub(crate) fn observe(response: &Json) {
    let _ = OBSERVED.try_with(|observed| {
        let mut observed = observed.borrow_mut();
        if observed.code.is_none() {
            observed.code = first_error_code(response);
        }
    });
}

/// Note, for the call being observed if one is, that the engine could not
/// finish something it needed — a statement of an engine tool failed. Such a
/// call is journalled as an error, not as a refusal.
pub(crate) fn note_failure() {
    let _ = OBSERVED.try_with(|observed| observed.borrow_mut().failed = true);
}

/// When a call started: the wall clock it is journalled at, and the clock its
/// duration is measured on.
#[derive(Debug, Clone, Copy)]
pub struct CallStart {
    at: chrono::DateTime<chrono::Utc>,
    clock: Instant,
}

impl CallStart {
    pub fn now() -> Self {
        Self {
            at: chrono::Utc::now(),
            clock: Instant::now(),
        }
    }
}

/// The queue every surface pushes onto, shared by the engine snapshots a
/// deployment serves over its life.
#[derive(Debug)]
pub struct CallJournal {
    queue: Mutex<CallQueue>,
    wake: tokio::sync::Notify,
}

impl Default for CallJournal {
    fn default() -> Self {
        let budget = QueueBudget {
            max_rows: env_count(QUEUE_MAX_ROWS_VARIABLE).unwrap_or(DEFAULT_QUEUE_MAX_ROWS),
            max_bytes: env_count(QUEUE_MAX_BYTES_VARIABLE).unwrap_or(DEFAULT_QUEUE_MAX_BYTES),
        };
        Self::with_budget(budget)
    }
}

/// A positive count from the environment.
fn env_count(name: &str) -> Option<usize> {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|count| *count > 0)
}

impl CallJournal {
    pub(crate) fn with_budget(budget: QueueBudget) -> Self {
        Self {
            queue: Mutex::new(CallQueue::new(budget)),
            wake: tokio::sync::Notify::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CallQueue> {
        // A panic while holding this lock cannot leave a queue half-pushed in
        // a way that matters: the worst is one call counted twice in bytes.
        self.queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Queue one encoded call. Never waits on anything but the lock, which
    /// nothing holds across an await.
    fn push(&self, row: String) {
        let waiting = {
            let mut queue = self.lock();
            queue.push(row);
            queue.len()
        };
        if waiting >= STATEMENT_MAX_ROWS {
            self.wake.notify_one();
        }
    }
}

/// What the snapshot journals, decided when the engine compiled its state.
pub(crate) struct JournalStore {
    /// The Postgres source whose database holds `donat.call_log`.
    pub(crate) source: String,
    /// What the deployment declared, as it declared it.
    pub(crate) declared: McpJournal,
    /// The session variable that names a person, as a session spells it.
    pub(crate) subject: String,
    /// The session variables recorded beside each call, as a session spells
    /// them — and as `recorded` and `call_totals` name them.
    pub(crate) record: Vec<String>,
    /// The tenant claim's variable, as a session spells it; nothing without
    /// tenancy.
    pub(crate) tenant_variable: Option<String>,
    /// The registry statuses a tenant is served in, with tenancy.
    pub(crate) serving: Option<Vec<String>>,
    /// The registry, with tenancy: where a claim becomes a tenant.
    pub(crate) gate: Option<ServingGate>,
    /// The one statement a flush batch is written with: `$1` is the batch.
    pub(crate) insert: String,
    /// Every tool name a call may be journalled under: the tools `mcp.yaml`
    /// publishes and the engine's own. A name the caller made up is the
    /// caller's text, which a reader's agent would read; it is not kept.
    pub(crate) tools: std::collections::HashSet<String>,
}

impl std::fmt::Debug for JournalStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JournalStore")
            .field("source", &self.source)
            .field("subject", &self.subject)
            .field("record", &self.record)
            .finish_non_exhaustive()
    }
}

impl JournalStore {
    /// The store of the deployment's journal, or nothing when it keeps none
    /// or the source's database was not read — a `donat validate` of another
    /// source, where no call is answered.
    pub(crate) fn compile(
        metadata: &Metadata,
        catalogs: &std::collections::HashMap<String, Catalog>,
    ) -> Result<Option<Self>, String> {
        let Some(declared) = &metadata.mcp.journal else {
            return Ok(None);
        };
        let Some(source) = journal_source(metadata) else {
            return Ok(None);
        };
        let Some(catalog) = catalogs.get(source) else {
            return Ok(None);
        };
        if catalog
            .table(JOURNAL_TABLE_SCHEMA, JOURNAL_TABLE_NAME)
            .is_none()
        {
            return Err(table_problem(source));
        }
        let gate = metadata
            .tenancy
            .as_ref()
            .map(|tenancy| ServingGate::resolve(tenancy, catalog))
            .transpose()?;
        Ok(Some(Self {
            source: source.to_string(),
            declared: declared.clone(),
            subject: declared.subject.to_ascii_lowercase(),
            record: declared
                .record
                .iter()
                .map(|variable| variable.to_ascii_lowercase())
                .collect(),
            tenant_variable: metadata
                .tenancy
                .as_ref()
                .map(|tenancy| tenancy.variable_key()),
            serving: metadata
                .tenancy
                .as_ref()
                .map(|tenancy| tenancy.registry.status.serving.clone()),
            insert: insert_statement(gate.as_ref()),
            gate,
            tools: known_tools(metadata),
        }))
    }

    /// Whose calls `role` reads, when the journal is published to it.
    pub(crate) fn rows_of(&self, role: &str) -> Option<JournalRows> {
        self.declared.reader(role).map(|reader| reader.rows)
    }

    /// The person a session speaks for, when it says.
    pub(crate) fn subject_of<'a>(&self, session: &'a Session) -> Option<&'a str> {
        session
            .var(&self.subject)
            .filter(|subject| !subject.is_empty() && *subject != NULL_CLAIM)
    }

    /// The pool of the source the table is in.
    pub(crate) fn pool<'a>(
        &self,
        engine: &'a Engine,
    ) -> Result<&'a deadpool_postgres::Pool, String> {
        match engine.runtimes.get(&self.source) {
            Some(SourceRuntime::Postgres { pool, .. }) => Ok(pool),
            _ => Err(format!("source `{}` has no Postgres pool", self.source)),
        }
    }

    /// One call, encoded as the insert statement reads it.
    fn encode(&self, session: &Session, start: &CallStart, call: Call<'_>) -> String {
        let duration_ms = i32::try_from(start.clock.elapsed().as_millis()).unwrap_or(i32::MAX);
        let mut recorded = JsonMap::new();
        for variable in &self.record {
            if let Some(value) = session.var(variable) {
                recorded.insert(
                    variable.clone(),
                    Json::String(clean(&bounded(value, MAX_VALUE_BYTES))),
                );
            }
        }
        let tenant = self
            .tenant_variable
            .as_ref()
            .and_then(|variable| session.var(variable))
            .filter(|claim| !claim.is_empty())
            .map(clean);
        json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "started_at": start.at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
            "duration_ms": duration_ms,
            "surface": call.surface.as_str(),
            "operation": call.operation.map(|operation| clean(&bounded(&operation, MAX_OPERATION_BYTES))),
            "operation_name": call.operation_name.map(|name| clean(&bounded(&name, MAX_OPERATION_BYTES))),
            "role": clean(&session.role),
            // Neither the person nor the tenant is cut: a reader is matched
            // against them whole.
            "subject": self.subject_of(session).map(clean),
            "tenant": tenant,
            "recorded": recorded,
            "status": call.status.as_str(),
            "error_code": call.error_code.map(|code| clean(&bounded(&code, MAX_VALUE_BYTES))),
            "request_id": request_id(call.headers),
        })
        .to_string()
    }
}

/// Why a deployment that declares a journal cannot keep it in `source`.
pub(crate) fn table_problem(source: &str) -> String {
    format!(
        "the journal needs {JOURNAL_TABLE_SCHEMA}.{JOURNAL_TABLE_NAME} in source `{source}`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
    )
}

/// Why `donat validate` refuses the journal against these catalogs, if it
/// does.
pub(crate) fn journal_problem(
    metadata: &Metadata,
    catalogs: &std::collections::HashMap<String, Catalog>,
) -> Option<String> {
    JournalStore::compile(metadata, catalogs).err()
}

/// Why a deployment may not start with `unauthorized_role` as the role its
/// unauthenticated requests run as, when the journal is published to it.
///
/// `own` would be nobody's calls, or everybody's who arrives the same way,
/// and `shared` would hand every call of the deployment to whoever asks.
pub fn unauthorized_journal_role(
    metadata: &Metadata,
    unauthorized_role: Option<&str>,
) -> Option<String> {
    let role = unauthorized_role?;
    let reader = metadata.mcp.journal.as_ref()?.reader(role)?;
    Some(format!(
        "journal.permissions names `{role}` (rows: {}), the role an unauthenticated request runs as; the journal is read by a person",
        reader.rows.as_str()
    ))
}

/// Every tool name a call may be journalled under, for `metadata`.
pub(crate) fn known_tools(metadata: &Metadata) -> std::collections::HashSet<String> {
    let published = metadata
        .mcp
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .chain(
            metadata
                .mcp
                .table_tools
                .iter()
                .flat_map(|entry| &entry.operations)
                .map(|operation| operation.name.as_str()),
        );
    published
        .map(str::to_string)
        .chain(engine_tools().map(str::to_string))
        .collect()
}

/// The engine's own tools, whatever a deployment publishes.
fn engine_tools() -> impl Iterator<Item = &'static str> {
    use donat_metadata::{cubes, journal, knowledge, skills, supervision, unanswered};
    knowledge::CONTEXT_TOOL_NAMES
        .iter()
        .chain([knowledge::STORE_QUERY_TOOL].iter())
        .chain(knowledge::FACT_TOOL_NAMES.iter())
        .chain(skills::SKILL_TOOL_NAMES.iter())
        .chain(cubes::METRIC_TOOL_NAMES.iter())
        .chain(supervision::SUPERVISION_TOOL_NAMES.iter())
        .chain(journal::JOURNAL_TOOL_NAMES.iter())
        .chain(unanswered::UNANSWERED_TOOL_NAMES.iter())
        .chain([donat_metadata::upstreams::DESCRIBE_UPSTREAMS].iter())
        .chain([donat_metadata::upstreams::DESCRIBE_MY_CONNECTIONS].iter())
        .copied()
}

/// `value` with every control character replaced: a NUL, which `jsonb`
/// refuses, would fail the whole batch it is written in.
fn clean(value: &str) -> String {
    if !value.chars().any(char::is_control) {
        return value.to_string();
    }
    value
        .chars()
        .map(|ch| if ch.is_control() { '\u{fffd}' } else { ch })
        .collect()
}

/// `value`, cut to at most `max` bytes on a character boundary.
fn bounded(value: &str, max: usize) -> String {
    if value.len() <= max {
        return value.to_string();
    }
    let mut end = max;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

/// The caller's own `X-Request-Id`, when it is one a person can read.
fn request_id(headers: &HeaderMap) -> Option<String> {
    let id = headers.get("x-request-id")?.to_str().ok()?.trim();
    (!id.is_empty() && id.len() <= MAX_VALUE_BYTES && !id.chars().any(char::is_control))
        .then(|| id.to_string())
}

/// The statement one batch is written with. `$1` is the batch, a JSON array
/// of encoded calls, sent as text. An id already written — a flush retried
/// after an answer that never came — is written once.
pub(crate) fn insert_statement(gate: Option<&ServingGate>) -> String {
    let tenant = match gate {
        Some(gate) => gate.registry_spelling("r.tenant"),
        None => "''".to_string(),
    };
    format!(
        "\
insert into donat.call_log
       (id, started_at, duration_ms, surface, operation, operation_name, role, subject,
        tenant, recorded, status, error_code, request_id)
select r.id, r.started_at, r.duration_ms, r.surface, r.operation, r.operation_name, r.role,
       r.subject, {tenant}, coalesce(r.recorded, '{{}}'::jsonb), r.status, r.error_code,
       r.request_id
  from jsonb_to_recordset($1::text::jsonb) as r(
           id uuid, started_at timestamptz, duration_ms integer, surface text, operation text,
           operation_name text, role text, subject text, tenant text, recorded jsonb,
           status text, error_code text, request_id text)
on conflict (id) do nothing"
    )
}

/// What a surface knows about one call besides the session.
struct Call<'a> {
    surface: Surface,
    operation: Option<String>,
    operation_name: Option<String>,
    status: Status,
    error_code: Option<String>,
    headers: &'a HeaderMap,
}

/// Queue `call` when the deployment keeps a journal.
async fn record<'a>(
    state: &AppState,
    session: &Session,
    start: &CallStart,
    call: impl FnOnce() -> Call<'a>,
) {
    let call = call();
    // The request's span says which surface answered it and as which role
    // (ADR operations/013): the role, and no other claim.
    crate::otlp::trace::note_call(call.surface.as_str(), &session.role);
    // Every call is counted, whether or not the deployment keeps a journal.
    crate::telemetry::observe(crate::telemetry::Observation {
        surface: call.surface.as_str(),
        role: &session.role,
        status: call.status.as_str(),
        error_code: call.error_code.as_deref(),
        tool: match call.surface {
            Surface::Mcp => call.operation.as_deref(),
            _ => None,
        },
        elapsed: start.clock.elapsed(),
    });
    let store = state.engine.read().await.journal.clone();
    let Some(store) = store else {
        return;
    };
    let row = store.encode(session, start, call);
    state.call_journal.push(row);
}

/// Journal one GraphQL operation: `body` is the request, `response` what it
/// was answered.
pub async fn record_graphql(
    state: &AppState,
    session: &Session,
    start: &CallStart,
    headers: &HeaderMap,
    body: &Json,
    http: StatusCode,
    response: &Json,
) {
    record(state, session, start, || {
        let (status, error_code) = outcome_of(http, Some(response));
        let requested = body.get("operationName").and_then(Json::as_str);
        let operation = body
            .get("query")
            .and_then(Json::as_str)
            .and_then(|query| graphql_operation(query, requested));
        // The name is the caller's text: kept only when the document holds an
        // operation by that name, which makes it a GraphQL name.
        let operation_name = requested
            .filter(|_| operation.is_some())
            .map(str::to_string);
        Call {
            surface: Surface::Graphql,
            operation,
            operation_name,
            status,
            error_code,
            headers,
        }
    })
    .await;
}

/// Journal one call of the RESTified endpoint `endpoint`.
pub async fn record_rest(
    state: &AppState,
    session: &Session,
    start: &CallStart,
    headers: &HeaderMap,
    endpoint: &str,
    http: StatusCode,
    body: Option<&Json>,
) {
    record(state, session, start, || {
        let (status, error_code) = outcome_of(http, body);
        Call {
            surface: Surface::Rest,
            operation: Some(endpoint.to_string()),
            operation_name: None,
            status,
            error_code,
            headers,
        }
    })
    .await;
}

/// Journal one MCP `tools/call` of `tool`: `result` is the tool result, and
/// `observed` the first GraphQL error code it saw.
pub(crate) async fn record_mcp(
    state: &AppState,
    session: &Session,
    start: &CallStart,
    headers: &HeaderMap,
    tool: Option<&str>,
    result: &Json,
    observed: Observed,
) {
    let known = {
        let engine = state.engine.read().await;
        engine
            .journal
            .as_ref()
            .zip(tool)
            .is_some_and(|(store, tool)| store.tools.contains(tool))
    };
    record(state, session, start, || {
        let (status, error_code) = if result.get("isError") == Some(&Json::Bool(true)) {
            match observed {
                // The engine could not finish something the call needed.
                Observed { failed: true, code } => (Status::Error, code),
                Observed {
                    code: Some(code), ..
                } => (status_of_code(Some(&code)), Some(code)),
                // Refused by the tool itself before anything ran: an unknown
                // tool, an argument it would not take.
                Observed { code: None, .. } => (Status::Refused, None),
            }
        } else {
            (Status::Ok, None)
        };
        Call {
            surface: Surface::Mcp,
            operation: tool.filter(|_| known).map(str::to_string),
            operation_name: None,
            status,
            error_code,
            headers,
        }
    })
    .await;
}

/// A GraphQL operation as the journal names it: its kind and its root fields,
/// `query product, category`. Nothing when the document does not parse or
/// holds no operation of that name.
pub(crate) fn graphql_operation(query: &str, operation_name: Option<&str>) -> Option<String> {
    use graphql_parser::query::{Definition, OperationDefinition};

    if crate::gql::query_too_deep(query) {
        return None;
    }
    let document = graphql_parser::parse_query::<String>(query).ok()?;
    let operations: Vec<&OperationDefinition<String>> = document
        .definitions
        .iter()
        .filter_map(|definition| match definition {
            Definition::Operation(operation) => Some(operation),
            Definition::Fragment(_) => None,
        })
        .collect();
    let operation = match operation_name {
        Some(wanted) => operations.iter().find(|operation| {
            let name = match operation {
                OperationDefinition::Query(query) => query.name.as_deref(),
                OperationDefinition::Mutation(mutation) => mutation.name.as_deref(),
                OperationDefinition::Subscription(subscription) => subscription.name.as_deref(),
                OperationDefinition::SelectionSet(_) => None,
            };
            name == Some(wanted)
        })?,
        None => operations.first()?,
    };
    let (kind, selection) = match operation {
        OperationDefinition::Query(query) => ("query", &query.selection_set),
        OperationDefinition::SelectionSet(selection) => ("query", selection),
        OperationDefinition::Mutation(mutation) => ("mutation", &mutation.selection_set),
        OperationDefinition::Subscription(subscription) => {
            ("subscription", &subscription.selection_set)
        }
    };
    let mut fields = Vec::new();
    root_fields(&document, selection, &mut fields, 0);
    Some(format!("{kind} {}", fields.join(", ")))
}

/// The field names of a root selection set, in order and once each, through
/// the fragments it spreads.
fn root_fields<'a>(
    document: &'a graphql_parser::query::Document<'a, String>,
    selection: &'a graphql_parser::query::SelectionSet<'a, String>,
    fields: &mut Vec<String>,
    depth: usize,
) {
    use graphql_parser::query::{Definition, Selection};

    // A fragment that spreads itself is refused by the planner; here it only
    // has to end.
    if depth > 8 {
        return;
    }
    for item in &selection.items {
        match item {
            Selection::Field(field) => {
                if !fields.contains(&field.name) {
                    fields.push(field.name.clone());
                }
            }
            Selection::InlineFragment(fragment) => {
                root_fields(document, &fragment.selection_set, fields, depth + 1);
            }
            Selection::FragmentSpread(spread) => {
                if let Some(fragment) =
                    document
                        .definitions
                        .iter()
                        .find_map(|definition| match definition {
                            Definition::Fragment(fragment)
                                if fragment.name == spread.fragment_name =>
                            {
                                Some(fragment)
                            }
                            _ => None,
                        })
                {
                    root_fields(document, &fragment.selection_set, fields, depth + 1);
                }
            }
        }
    }
}

/// How often the queue is written: what the environment names in
/// milliseconds — at least ten — or a second.
fn flush_interval(raw: Option<&str>) -> Duration {
    raw.and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|millis| Duration::from_millis(millis.max(10)))
        .unwrap_or(DEFAULT_FLUSH_INTERVAL)
}

/// Start writing the queue, or nothing when the deployment keeps no journal.
pub async fn spawn(state: SharedState, shutdown: CancellationToken, tasks: &TaskTracker) {
    if state.engine_snapshot().await.journal.is_none() {
        return;
    }
    tasks.spawn(async move { run(state, shutdown).await });
}

async fn run(state: SharedState, shutdown: CancellationToken) {
    let interval = flush_interval(std::env::var(FLUSH_INTERVAL_VARIABLE).ok().as_deref());
    tracing::info!(
        target: "donat::journal",
        interval_ms = interval.as_millis() as u64,
        "call journal writer started"
    );
    loop {
        flush(&state).await;
        tokio::select! {
            keep = crate::shutdown::idle(interval, &shutdown) => {
                if !keep {
                    // What was queued until the deployment began to stop. What
                    // a request still in flight queues after this is written
                    // by `flush_remaining`, once the listener has drained.
                    flush(&state).await;
                    tracing::info!(target: "donat::journal", "call journal writer stopped");
                    return;
                }
            }
            _ = state.call_journal.wake.notified() => {}
        }
    }
}

/// Write what is still queued: called once the listener has answered every
/// request it held, so the last calls of a draining replica are kept.
pub async fn flush_remaining(state: &AppState) {
    flush(state).await;
}

/// Write everything queued, one statement per bounded batch. A batch the
/// database refuses goes back on the queue, with every batch after it, for
/// the next flush.
async fn flush(state: &AppState) {
    let journal = &state.call_journal;
    let (rows, dropped) = {
        let mut queue = journal.lock();
        (queue.take_all(), queue.take_dropped())
    };
    if dropped > 0 {
        tracing::warn!(
            target: "donat::journal",
            dropped,
            "the call journal dropped calls over its budget"
        );
    }
    if rows.is_empty() {
        return;
    }
    let engine = state.engine_snapshot().await;
    let Some(store) = engine.journal.clone() else {
        // A redeploy took the journal away: nobody promised to keep these.
        return;
    };
    let client = match store.pool(&engine) {
        Ok(pool) => pool.get().await.map_err(|error| error.to_string()),
        Err(error) => Err(error),
    };
    let client = match client {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(target: "donat::journal", %error, calls = rows.len(), "the call journal could not be written; it will be tried again");
            journal.lock().put_back(rows);
            return;
        }
    };
    let batches = queue::write_batches(&rows, STATEMENT_MAX_BYTES, STATEMENT_MAX_ROWS);
    for batch in batches {
        let payload = queue::payload(&rows[batch.clone()]);
        let written = client.execute(store.insert.as_str(), &[&payload]).await;
        // A batch the database refuses for what one of its rows holds — not
        // because it is unreachable or busy — would be refused again on every
        // flush and hold back every call behind it. Its rows are written one
        // by one, and a row refused alone is dropped and counted.
        if let Err(error) = &written
            && refuses_the_data(error)
        {
            let mut refused = 0u64;
            for row in &rows[batch.clone()] {
                let alone = queue::payload(std::slice::from_ref(row));
                if client
                    .execute(store.insert.as_str(), &[&alone])
                    .await
                    .is_err()
                {
                    refused += 1;
                }
            }
            if refused > 0 {
                tracing::warn!(
                    target: "donat::journal",
                    error = %database_error(error),
                    refused,
                    "the call journal dropped calls the database refused"
                );
            }
            continue;
        }
        if let Err(error) = written {
            let unwritten = rows[batch.start..].to_vec();
            tracing::warn!(
                target: "donat::journal",
                error = %crate::journal::database_error(&error),
                calls = unwritten.len(),
                "the call journal could not be written; it will be tried again"
            );
            journal.lock().put_back(unwritten);
            return;
        }
    }
}

/// Whether the database refused a statement for the data it carried
/// (SQLSTATE class 22, data exception, or 23, integrity constraint), rather
/// than for being unreachable, busy or out of time.
fn refuses_the_data(error: &tokio_postgres::Error) -> bool {
    error
        .as_db_error()
        .is_some_and(|database| matches!(&database.code().code()[..2], "22" | "23"))
}

/// A database error as one line for the log.
pub(crate) fn database_error(error: &tokio_postgres::Error) -> String {
    match error.as_db_error() {
        Some(database) => format!("{}: {}", database.code().code(), database.message()),
        None => match std::error::Error::source(error) {
            Some(cause) => format!("{error}: {cause}"),
            None => error.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_tool_is_journalled_under_its_name() {
        let known: std::collections::HashSet<&str> = engine_tools().collect();
        for name in [
            "get_instructions",
            "store_query",
            "remember_fact",
            "recall_facts",
            "list_skills",
            "read_skill_file",
            "list_my_calls",
            "describe_upstreams",
            "describe_my_connections",
        ] {
            assert!(known.contains(name), "{name} is not journalled by name");
        }
    }

    #[test]
    fn a_status_is_read_from_the_code() {
        assert_eq!(status_of_code(Some("validation-failed")), Status::Refused);
        assert_eq!(status_of_code(Some("permission-error")), Status::Refused);
        assert_eq!(
            status_of_code(Some("constraint-violation")),
            Status::Refused
        );
        assert_eq!(status_of_code(Some("bad-request")), Status::Refused);
        assert_eq!(status_of_code(Some("data-exception")), Status::Error);
        assert_eq!(status_of_code(Some("unexpected")), Status::Error);
        assert_eq!(status_of_code(None), Status::Error);
    }

    #[test]
    fn an_outcome_is_read_from_the_response() {
        let ok = json!({ "data": { "product": [] } });
        assert_eq!(outcome_of(StatusCode::OK, Some(&ok)), (Status::Ok, None));
        let refused = json!({ "errors": [{ "extensions": { "path": "$", "code": "validation-failed" }, "message": "no" }] });
        assert_eq!(
            outcome_of(StatusCode::OK, Some(&refused)),
            (Status::Refused, Some("validation-failed".to_string()))
        );
        let rest = json!({ "code": "not-found", "error": "endpoint not found" });
        assert_eq!(
            outcome_of(StatusCode::NOT_FOUND, Some(&rest)),
            (Status::Refused, Some("not-found".to_string()))
        );
        assert_eq!(outcome_of(StatusCode::NO_CONTENT, None), (Status::Ok, None));
        assert_eq!(
            outcome_of(StatusCode::BAD_GATEWAY, None),
            (Status::Error, None)
        );
        assert_eq!(
            outcome_of(StatusCode::UNAUTHORIZED, None),
            (Status::Refused, None)
        );
    }

    #[test]
    fn a_graphql_operation_is_named_by_its_kind_and_root_fields() {
        assert_eq!(
            graphql_operation("{ product { id } category { id } product { name } }", None)
                .as_deref(),
            Some("query product, category")
        );
        assert_eq!(
            graphql_operation(
                "query A { a { id } } mutation B { insert_b(objects: []) { affected_rows } }",
                Some("B")
            )
            .as_deref(),
            Some("mutation insert_b")
        );
        assert_eq!(
            graphql_operation(
                "query { ...Roots } fragment Roots on query_root { pet { id } }",
                None
            )
            .as_deref(),
            Some("query pet")
        );
        assert_eq!(
            graphql_operation("subscription S { pet { id } }", None).as_deref(),
            Some("subscription pet")
        );
        assert_eq!(graphql_operation("not graphql", None), None);
        assert_eq!(graphql_operation("query A { a }", Some("Missing")), None);
    }

    #[test]
    fn control_characters_are_replaced() {
        assert_eq!(clean("plain"), "plain");
        assert_eq!(clean("a\u{0}b\nc"), "a\u{fffd}b\u{fffd}c");
    }

    #[test]
    fn values_are_cut_on_a_character_boundary() {
        assert_eq!(bounded("abc", 5), "abc");
        assert_eq!(bounded("ab\u{e9}", 3), "ab");
        assert_eq!(
            bounded(&"x".repeat(600), MAX_OPERATION_BYTES).len(),
            MAX_OPERATION_BYTES
        );
    }

    #[test]
    fn a_request_id_is_kept_only_when_a_person_can_read_it() {
        let mut headers = HeaderMap::new();
        assert_eq!(request_id(&headers), None);
        headers.insert("x-request-id", "req-1".parse().unwrap());
        assert_eq!(request_id(&headers).as_deref(), Some("req-1"));
        headers.insert("x-request-id", "x".repeat(300).parse().unwrap());
        assert_eq!(request_id(&headers), None);
    }

    #[test]
    fn the_role_nobody_authenticated_may_not_read_the_journal() {
        let mut metadata: Metadata =
            serde_json::from_value(json!({ "version": 3 })).expect("empty metadata");
        metadata.mcp.journal = Some(
            serde_yaml::from_str("permissions:\n  - { role: anonymous, rows: shared }\n").unwrap(),
        );
        assert_eq!(
            unauthorized_journal_role(&metadata, Some("anonymous")).as_deref(),
            Some(
                "journal.permissions names `anonymous` (rows: shared), the role an unauthenticated request runs as; the journal is read by a person"
            )
        );
        assert_eq!(unauthorized_journal_role(&metadata, Some("guest")), None);
        assert_eq!(unauthorized_journal_role(&metadata, None), None);
    }

    #[test]
    fn the_flush_interval_is_a_second_unless_told_otherwise() {
        assert_eq!(flush_interval(None), Duration::from_secs(1));
        assert_eq!(flush_interval(Some(" 50 ")), Duration::from_millis(50));
        assert_eq!(flush_interval(Some("1")), Duration::from_millis(10));
        assert_eq!(flush_interval(Some("soon")), Duration::from_secs(1));
    }

    #[tokio::test]
    async fn an_observed_call_reports_the_first_code_it_saw() {
        let (answer, code) = observing(async {
            observe(&json!({ "data": {} }));
            observe(&json!({ "errors": [{ "extensions": { "code": "data-exception" } }] }));
            observe(&json!({ "errors": [{ "extensions": { "code": "validation-failed" } }] }));
            7
        })
        .await;
        assert_eq!(
            (answer, code),
            (
                7,
                Observed {
                    code: Some("data-exception".to_string()),
                    failed: false
                }
            )
        );
        let (_, failed) = observing(async { note_failure() }).await;
        assert!(failed.failed);
        // Outside an observed call, nothing is noted and nothing fails.
        observe(&json!({ "errors": [] }));
    }

    #[test]
    fn the_insert_statements() {
        insta::assert_snapshot!("insert_untenanted", insert_statement(None));
    }

    #[test]
    fn a_call_is_encoded_from_the_session_and_nothing_else() {
        let store = JournalStore {
            source: "default".to_string(),
            declared: serde_yaml::from_str("record: [X-Donat-Team-Id]").unwrap(),
            subject: "x-donat-user-id".to_string(),
            record: vec!["x-donat-team-id".to_string()],
            tenant_variable: Some("x-donat-tenant-id".to_string()),
            serving: Some(vec!["active".to_string()]),
            gate: None,
            insert: insert_statement(None),
            tools: Default::default(),
        };
        let session = Session {
            role: "staff".to_string(),
            vars: [
                ("x-donat-role", "staff"),
                ("x-donat-user-id", "alice"),
                ("x-donat-team-id", "t1"),
                ("x-donat-tenant-id", "acme"),
                ("x-donat-secret", "not recorded"),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
            backend_request: false,
        };
        let headers = HeaderMap::new();
        let row: Json = serde_json::from_str(&store.encode(
            &session,
            &CallStart::now(),
            Call {
                surface: Surface::Mcp,
                operation: Some("products_lookup".to_string()),
                operation_name: None,
                status: Status::Refused,
                error_code: Some("validation-failed".to_string()),
                headers: &headers,
            },
        ))
        .unwrap();
        assert_eq!(row["role"], json!("staff"));
        assert_eq!(row["subject"], json!("alice"));
        assert_eq!(row["tenant"], json!("acme"));
        assert_eq!(row["recorded"], json!({ "x-donat-team-id": "t1" }));
        assert_eq!(row["surface"], json!("mcp"));
        assert_eq!(row["status"], json!("refused"));
        assert_eq!(row["error_code"], json!("validation-failed"));
        assert!(uuid::Uuid::parse_str(row["id"].as_str().unwrap()).is_ok());
        assert_eq!(
            row.as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .len(),
            13,
            "the row holds the columns of the table and nothing else: {row}"
        );
    }
}
