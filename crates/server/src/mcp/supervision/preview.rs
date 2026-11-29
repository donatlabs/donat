//! `preview_call`: what a call of a published tool would do, without doing it.
//!
//! The call runs exactly as `tools/call` would run it — as the caller, through
//! the tool's own argument check, the same routing, allowlist gate and
//! planner, one statement per root — inside a transaction that is always
//! rolled back. What it returned and how many rows it changed in each table
//! the caller may read are what the preview answers.
//!
//! Only a write whose every effect is transactional is previewed: a table
//! insert, update or delete, or a saved mutation of one Postgres source. A
//! command's idempotency claim, its process start requests and an event
//! trigger's journal row are written by the same statement and rolled back
//! with it; a `NOTIFY` is delivered at commit only. An action's handler, a
//! remote schema and a signed upload link work outside the database, so those
//! are refused. A sequence a write draws from advances anyway — Postgres does
//! not roll sequences back — and the tool's description says so.
//!
//! The counts come from `pg_stat_xact_user_tables`, read before and after the
//! call in the same transaction. Read once, the view is not "this
//! transaction's" actions: a backend's counts of earlier transactions stay in
//! it until the backend reports them, which a pooled connection may not have
//! done yet. The difference of two reads inside one transaction is exact,
//! because a backend reports nothing while a transaction is open. Each read is
//! one fixed statement and builds the answer in the database.

use donat_metadata::supervision::{PREVIEW_CALL, is_supervision_tool_name};
use donat_metadata::{METRIC_TOOL_NAMES, Metadata, knowledge};
use donat_schema::{MultiSourcePlan, Session};
use serde_json::{Map as JsonMap, Value as Json, json};

use super::Effect;
use crate::gql::{self, PlannedOperation, PostgresMutation};
use crate::mcp::{tool_arguments, tool_err, tool_ok};
use crate::state::{SharedState, SourceRuntime};

/// What the description of `preview_call` says, word for word (spec 014
/// §5.1).
const DESCRIPTION: &str = "Show what a call of one of your tools would do, without doing it. The call runs exactly as it would - as you, with your permissions - and is then undone: nothing it changed is kept, nothing it would start is started, nothing is sent anywhere. Returns {\"result\": ..., \"changes\": [...], \"approval\": ...}: `result` is what the call would have returned, `changes` counts the rows it would have inserted, updated and deleted in each table you may read, and `approval` says whether the call would wait for a person's approval. Ids, numbers drawn from a sequence and times in a preview are not the ones the call will get, and a preview reserves nothing: the call can still fail or do something else if the data changes before you make it. Only the tools listed in `tool` can be previewed.";

/// The counts of every table this backend has written to and not yet
/// reported, by relation id: the baseline the call's counts are taken from.
const BASELINE: &str = "select s.relid::bigint, s.n_tup_ins, s.n_tup_upd, s.n_tup_del
  from pg_stat_xact_user_tables s";

/// What the call changed: the counts now, less the baseline, for every table
/// whose counts moved.
const CHANGES: &str = "select c.schemaname::text, c.relname::text, c.inserted, c.updated, c.deleted
  from (select s.schemaname, s.relname,
               s.n_tup_ins - coalesce(b.ins, 0) as inserted,
               s.n_tup_upd - coalesce(b.upd, 0) as updated,
               s.n_tup_del - coalesce(b.del, 0) as deleted
          from pg_stat_xact_user_tables s
          left join unnest($1::bigint[], $2::bigint[], $3::bigint[], $4::bigint[])
                 as b(relid, ins, upd, del)
            on b.relid = s.relid::bigint) c
 where c.inserted + c.updated + c.deleted > 0
 order by c.schemaname, c.relname";

/// The definition `tools/list` gives `preview_call`, with the tools the
/// caller may preview as the `enum` of its `tool` argument.
pub(crate) fn tool_def(previewable: &[&str]) -> Json {
    json!({
        "name": PREVIEW_CALL,
        "description": DESCRIPTION,
        "annotations": {
            "title": "Preview Call",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "tool": { "type": "string", "enum": previewable, "description": "The tool to preview." },
                "arguments": { "type": "object", "description": "The arguments you would call it with." }
            },
            "required": ["tool"],
            "additionalProperties": false
        }
    })
}

/// Whether `name` is one of the engine's own tools.
fn is_engine_tool(name: &str) -> bool {
    knowledge::is_context_tool_name(name)
        || METRIC_TOOL_NAMES.contains(&name)
        || is_supervision_tool_name(name)
}

/// What one previewable call is, once its tool and arguments were checked.
struct Call {
    /// The GraphQL document the tool runs.
    query: String,
    variables: JsonMap<String, Json>,
    /// A table tool's result is its one root's value; a saved tool's is the
    /// GraphQL `data`.
    table_tool: bool,
}

/// The tool `tool`'s own path from arguments to a GraphQL document, with its
/// own refusals: what `tools/call` does before it executes.
fn build_call(
    engine: &crate::state::Engine,
    session: &Session,
    tool: &str,
    arguments: &Json,
) -> Result<Call, Json> {
    let metadata = &engine.metadata;
    let params = json!({ "arguments": arguments });
    if let Some(saved) = metadata.mcp.tools.iter().find(|saved| saved.name == tool) {
        let variables = crate::mcp::tool_arbitrary_arguments(&params)
            .map_err(|message| tool_err(message, None))?;
        let query = saved
            .source
            .saved_query
            .as_ref()
            .and_then(|source| crate::mcp::saved_query_text(metadata, source))
            .ok_or_else(|| tool_err("configured saved query was not found", None))?;
        return Ok(Call {
            query: query.to_string(),
            variables: variables.as_object().cloned().unwrap_or_default(),
            table_tool: false,
        });
    }
    let (table, operation) = metadata
        .mcp
        .table_tools
        .iter()
        .flat_map(|entry| entry.operations.iter().map(move |op| (&entry.table, op)))
        .find(|(_, operation)| operation.name == tool)
        .ok_or_else(|| tool_err(not_published(tool, &session.role), None))?;
    let (query, variables) = crate::mcp::table_tool_gql(
        metadata,
        &engine.catalogs,
        table,
        operation.operation,
        &params,
        &session.role,
        session.backend_request,
    )
    .map_err(|message| tool_err(message, None))?;
    Ok(Call {
        query,
        variables,
        table_tool: true,
    })
}

fn not_published(tool: &str, role: &str) -> String {
    format!("tool `{tool}` is not published to role `{role}`")
}

/// Whether `metadata` publishes the tool `tool` to `role`.
fn published_to(metadata: &Metadata, tool: &str, role: &str) -> bool {
    let inherited = &metadata.inherited_roles;
    metadata
        .mcp
        .tools
        .iter()
        .filter(|saved| saved.name == tool)
        .map(|saved| saved.permissions.as_slice())
        .chain(
            metadata
                .mcp
                .table_tools
                .iter()
                .flat_map(|entry| &entry.operations)
                .filter(|operation| operation.name == tool)
                .map(|operation| operation.permissions.as_slice()),
        )
        .any(|permissions| crate::mcp::mcp_role_allowed(permissions, inherited, role))
}

/// The refusal for a tool whose effect cannot be previewed, or nothing when
/// it can be run and rolled back.
fn effect_refusal(tool: &str, effect: &Effect) -> Option<String> {
    match effect {
        Effect::Write { .. } | Effect::Unplannable => None,
        Effect::Reads => Some(format!(
            "tool `{tool}` only reads; call it instead of previewing it"
        )),
        Effect::Action => Some(format!(
            "tool `{tool}` runs an action, which calls a handler outside the database; it cannot be previewed"
        )),
        Effect::Remote => Some(format!(
            "tool `{tool}` is answered by a remote schema; it cannot be previewed"
        )),
        Effect::NotPostgres { source } => Some(format!(
            "tool `{tool}` writes source `{source}`, which is not Postgres; only a Postgres write can be undone"
        )),
    }
}

/// Answer a call of `preview_call`, or nothing when `name` is not it — or
/// when the deployment has no `preview:` section, in which case the name is
/// nobody's and the call is an unknown tool like any other.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if name != PREVIEW_CALL {
        return None;
    }
    // A snapshot, not the lock: nothing below holds the engine while the
    // database is waited on.
    let engine = state.engine_snapshot().await;
    engine.metadata.mcp.preview.as_ref()?;
    if !engine
        .mcp_supervision
        .previews(&engine.metadata, &session.role)
    {
        return Some(tool_err("tool is not available for this role", None));
    }
    let args = match tool_arguments(params, &["tool", "arguments"]) {
        Ok(args) => args,
        Err(message) => return Some(tool_err(message, None)),
    };
    let Some(tool) = args
        .get("tool")
        .and_then(Json::as_str)
        .filter(|tool| !tool.is_empty())
    else {
        return Some(tool_err("tool must be a non-empty string", None));
    };
    if is_engine_tool(tool) {
        return Some(tool_err(
            format!("tool `{tool}` is one of the engine's own tools and cannot be previewed"),
            None,
        ));
    }
    // A tool nobody published and one published to somebody else are one
    // sentence: the caller learns nothing about tools it may not call.
    let Some(supervision) = engine
        .mcp_supervision
        .tool(tool)
        .filter(|_| published_to(&engine.metadata, tool, &session.role))
    else {
        return Some(tool_err(not_published(tool, &session.role), None));
    };
    if let Some(refusal) = effect_refusal(tool, &supervision.effect) {
        return Some(tool_err(refusal, None));
    }
    let arguments = args.get("arguments").cloned().unwrap_or(Json::Null);
    let call = match build_call(&engine, session, tool, &arguments) {
        Ok(call) => call,
        Err(refusal) => return Some(refusal),
    };
    // Whether the call would wait for a person, judged before anything runs:
    // a condition that cannot be judged refuses the call, so it refuses its
    // preview too.
    let approval = match &supervision.approval {
        None => Json::Null,
        Some(approval) => {
            let waits = match &approval.condition {
                None => true,
                Some(condition) => match condition.holds(&engine.rule_catalog, &call.variables) {
                    Ok(waits) => waits,
                    Err(refusal) => return Some(tool_err(refusal, None)),
                },
            };
            if waits {
                json!({
                    "by": approval.by,
                    "condition": approval
                        .condition
                        .as_ref()
                        .and_then(|condition| condition.description.clone()),
                })
            } else {
                Json::Null
            }
        }
    };
    drop(engine);
    Some(run(state, session, tool, call, approval).await)
}

/// Plan the call as the caller and run it in a transaction that is rolled
/// back, whatever happens.
async fn run(
    state: &SharedState,
    session: &Session,
    tool: &str,
    call: Call,
    approval: Json,
) -> Json {
    let table_tool = call.table_tool;
    // The tool's own refusal of a planner error: a saved tool attaches the
    // GraphQL errors, a table tool does not.
    let refused = |body: Json| {
        if table_tool {
            tool_err("graphql error", None)
        } else {
            tool_err("graphql error", Some(body))
        }
    };
    if gql::query_too_deep(&call.query) {
        return refused(json!({ "errors": [{
            "extensions": { "path": "$", "code": "validation-failed" },
            "message": format!("query exceeds maximum nesting depth of {}", gql::MAX_QUERY_DEPTH),
        }] }));
    }
    let document = match graphql_parser::parse_query::<String>(&call.query) {
        Ok(document) => document.into_static(),
        Err(error) => {
            return refused(json!({ "errors": [{
                "extensions": { "path": "$", "code": "validation-failed" },
                "message": format!("not a valid graphql query: {error}"),
            }] }));
        }
    };
    let (engine, plan) = match gql::plan_operation(
        state,
        session,
        false,
        &document,
        &call.variables,
        None,
    )
    .await
    {
        PlannedOperation::Remote { .. } => {
            return tool_err(
                format!("tool `{tool}` is answered by a remote schema; it cannot be previewed"),
                None,
            );
        }
        PlannedOperation::Action { .. } => {
            return tool_err(
                format!(
                    "tool `{tool}` runs an action, which calls a handler outside the database; it cannot be previewed"
                ),
                None,
            );
        }
        PlannedOperation::Answered(body) if body.get("errors").is_some() => {
            return refused(body);
        }
        PlannedOperation::Answered(body) => {
            return previewed(tool, result_of(table_tool, &body), Vec::new(), approval);
        }
        PlannedOperation::Planned { engine, plan } => (engine, plan),
    };
    let MultiSourcePlan::Mutation {
        source,
        roots,
        response,
    } = plan
    else {
        return tool_err(
            format!("tool `{tool}` only reads; call it instead of previewing it"),
            None,
        );
    };
    let Some(source) = source else {
        // Nothing but `__typename`: answered without a source.
        let data = gql::assemble_multi_source_response(&response, std::iter::empty());
        return previewed(
            tool,
            result_of(table_tool, &json!({ "data": data })),
            Vec::new(),
            approval,
        );
    };
    if roots
        .iter()
        .any(|root| matches!(root, donat_ir::MutationRoot::RequestFileUpload { .. }))
    {
        return tool_err(
            format!(
                "tool `{tool}` requests a file upload, which hands out a link that works outside the database; it cannot be previewed"
            ),
            None,
        );
    }
    let Some(SourceRuntime::Postgres { pool, .. }) = engine.runtimes.get(&source).cloned() else {
        return tool_err(
            format!(
                "tool `{tool}` writes source `{source}`, which is not Postgres; only a Postgres write can be undone"
            ),
            None,
        );
    };
    let readable = readable_tables(&engine.metadata, &source, &session.role);
    let mutation = PostgresMutation::render(&roots, state.stringify_numerics);
    drop(engine);

    let mut client = match pool.get().await {
        Ok(client) => client,
        Err(error) => {
            return refused(json!({ "errors": [{
                "extensions": { "path": "$", "code": "unexpected" },
                "message": format!("connection pool error: {error}"),
            }] }));
        }
    };
    let tx = match client.transaction().await {
        Ok(tx) => tx,
        Err(error) => return refused(mutation.transaction_error_json(&error)),
    };
    let outcome = rolled_back_run(&tx, &mutation).await;
    // Always undone: on success, on a refusal, and on a failed read.
    if let Err(error) = tx.rollback().await {
        tracing::warn!(target: "donat::mcp", %error, "rolling back a preview");
    }
    match outcome {
        Ok((data, changes)) => {
            let data = gql::assemble_multi_source_response(&response, [Json::Object(data)]);
            let changes = changes
                .into_iter()
                .filter_map(|(schema, table, inserted, updated, deleted)| {
                    readable
                        .iter()
                        .find(|(s, t, _)| *s == schema && *t == table)
                        .map(|(_, _, name)| {
                            json!({
                                "table": name,
                                "inserted": inserted,
                                "updated": updated,
                                "deleted": deleted,
                            })
                        })
                })
                .collect();
            previewed(
                tool,
                result_of(table_tool, &json!({ "data": data })),
                changes,
                approval,
            )
        }
        Err(body) => tool_err("the call would fail", Some(body)),
    }
}

/// Every table of `source` the role may select, as `(schema, table, name)`:
/// `name` is how `describe_table` names it.
fn readable_tables(metadata: &Metadata, source: &str, role: &str) -> Vec<(String, String, String)> {
    metadata
        .sources
        .iter()
        .filter(|candidate| candidate.name == source)
        .flat_map(|candidate| &candidate.tables)
        .filter(|entry| {
            !donat_metadata::select_permissions(
                &metadata.inherited_roles,
                &entry.select_permissions,
                role,
            )
            .is_empty()
        })
        .map(|entry| {
            (
                entry.table.schema().to_string(),
                entry.table.name().to_string(),
                donat_schema::table_base_name(entry),
            )
        })
        .collect()
}

type Counted = (String, String, i64, i64, i64);

/// The baseline, the call, and what the call changed, in `tx`.
async fn rolled_back_run(
    tx: &tokio_postgres::Transaction<'_>,
    mutation: &PostgresMutation<'_>,
) -> Result<(JsonMap<String, Json>, Vec<Counted>), Json> {
    let statistics_error = |error: tokio_postgres::Error| {
        tracing::warn!(target: "donat::mcp", %error, "reading a preview's counts");
        json!({ "errors": [{
            "extensions": { "path": "$", "code": "unexpected" },
            "message": "the preview could not count what the call changed",
        }] })
    };
    let baseline = tx.query(BASELINE, &[]).await.map_err(statistics_error)?;
    let mut relids = Vec::with_capacity(baseline.len());
    let mut inserted = Vec::with_capacity(baseline.len());
    let mut updated = Vec::with_capacity(baseline.len());
    let mut deleted = Vec::with_capacity(baseline.len());
    for row in &baseline {
        relids.push(row.get::<_, i64>(0));
        inserted.push(row.get::<_, i64>(1));
        updated.push(row.get::<_, i64>(2));
        deleted.push(row.get::<_, i64>(3));
    }
    let data = gql::run_postgres_mutation(tx, mutation).await?;
    let changes = tx
        .query(CHANGES, &[&relids, &inserted, &updated, &deleted])
        .await
        .map_err(statistics_error)?
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)))
        .collect();
    Ok((data, changes))
}

/// What `tools/call` would have put in `structuredContent`: a table tool's
/// one root's value, a saved tool's GraphQL `data`.
fn result_of(table_tool: bool, body: &Json) -> Json {
    let data = body.get("data").cloned().unwrap_or(Json::Null);
    if table_tool {
        return data
            .as_object()
            .and_then(|data| data.values().next().cloned())
            .unwrap_or(Json::Null);
    }
    data
}

fn previewed(tool: &str, result: Json, changes: Vec<Json>, approval: Json) -> Json {
    tool_ok(json!({
        "tool": tool,
        "committed": false,
        "result": result,
        "changes": changes,
        "approval": approval,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio_postgres::NoTls;

    use super::*;

    /// The changes the two statements report around `statements`, run in one
    /// transaction of a connection that has just written to the same table.
    #[tokio::test]
    async fn a_preview_counts_its_own_writes_and_nothing_an_earlier_transaction_did() {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let admin = std::env::var("PG_URL").unwrap_or_else(|_| {
            "postgresql://postgres:postgres@127.0.0.1:15433/postgres".to_string()
        });
        let name = format!(
            "donat_preview_counts_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let (admin_client, connection) = tokio_postgres::connect(&admin, NoTls)
            .await
            .expect("isolated Postgres is available");
        let admin_connection = tokio::spawn(connection);
        admin_client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .await
            .expect("drop a stale database");
        admin_client
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .await
            .expect("create the database");
        let url = format!("{}/{name}", admin.rsplit_once('/').expect("a db path").0);
        let (mut client, connection) = tokio_postgres::connect(&url, NoTls)
            .await
            .expect("connect to the database");
        let connection = tokio::spawn(connection);

        // Earlier transactions of the same connection write to `pet`; their
        // counts may not have been reported yet when the preview begins.
        client
            .batch_execute(
                "CREATE TABLE pet (id INT PRIMARY KEY, n INT NOT NULL DEFAULT 0);
                 INSERT INTO pet (id) VALUES (1), (2);
                 UPDATE pet SET n = n + 1;",
            )
            .await
            .expect("the earlier writes");

        let tx = client.transaction().await.expect("begin");
        let baseline = tx.query(BASELINE, &[]).await.expect("the baseline");
        let column =
            |index: usize| -> Vec<i64> { baseline.iter().map(|row| row.get(index)).collect() };
        let (relids, inserted, updated, deleted) = (column(0), column(1), column(2), column(3));
        // A row written inside a data-modifying CTE, and an upsert that
        // inserts one row and updates another: all counted.
        tx.batch_execute(
            "WITH x AS (INSERT INTO pet (id) VALUES (3) RETURNING id) SELECT count(*) FROM x;
             INSERT INTO pet (id) VALUES (1), (4) ON CONFLICT (id) DO UPDATE SET n = pet.n + 1;
             DELETE FROM pet WHERE id = 2;",
        )
        .await
        .expect("the call's writes");
        let changes: Vec<(String, String, i64, i64, i64)> = tx
            .query(CHANGES, &[&relids, &inserted, &updated, &deleted])
            .await
            .expect("the changes")
            .iter()
            .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)))
            .collect();
        tx.rollback().await.expect("roll back");
        assert_eq!(
            changes,
            vec![("public".to_string(), "pet".to_string(), 2, 1, 1)]
        );

        drop(client);
        connection.abort();
        admin_client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .await
            .expect("drop the database");
        admin_connection.abort();
    }
}
