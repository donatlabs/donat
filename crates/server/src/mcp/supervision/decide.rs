//! What becomes of a call that waits (spec 014 §8, §9): the requester's
//! `list_my_calls`.
//!
//! Every answer here is scoped by the verified session and by nothing a call
//! says: the role, the person and the tenant the request was kept under.

use donat_metadata::supervision::LIST_MY_CALLS;
use donat_schema::Session;
use serde_json::{Map as JsonMap, Value as Json, json};
use uuid::Uuid;

use super::{no_tenant, tenant_of};
use crate::mcp::{tool_arguments, tool_err, tool_ok};
use crate::state::{Engine, SharedState};

/// How many calls a list returns when it is not told.
const DEFAULT_LIMIT: i64 = 50;
/// The most calls one list returns.
const MAX_LIMIT: i64 = 200;
/// What a request's status can be, in the order the tools name them.
const STATUSES: [&str; 5] = ["pending", "executed", "rejected", "failed", "expired"];

/// The definition `tools/list` gives `list_my_calls`: to every role a
/// supervised tool is published to.
pub(crate) fn list_my_calls_def() -> Json {
    json!({
        "name": LIST_MY_CALLS,
        "description": "List the calls you made that had to wait for a person's approval, newest first, with what became of each: pending (waiting), executed (approved and made; `result` is what it returned), rejected (`rejection` says why), failed (approved, and refused when it ran; `error` says why) or expired (nobody decided within 7 days; it was not made). Give `id` to see one call. Only your own calls are listed. Returns {\"calls\": [...]}.",
        "annotations": {
            "title": "List My Calls",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "format": "uuid", "description": "One call's id." },
                "status": { "type": "string", "enum": STATUSES },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIMIT,
                    "description": "At most this many; 50 when left out."
                }
            },
            "additionalProperties": false
        }
    })
}

/// Answer a call of one of the engine's tools for calls that wait, or nothing
/// when `name` is not one — or when the deployment supervises no tool, in
/// which case the name is nobody's and the call is an unknown tool like any
/// other.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if name != LIST_MY_CALLS {
        return None;
    }
    // A snapshot, not the lock: nothing below holds the engine while the
    // database is waited on.
    let engine = state.engine_snapshot().await;
    engine.mcp_supervision.store()?;
    Some(match list_my_calls(&engine, session, params).await {
        Ok(result) => tool_ok(result),
        Err(message) => tool_err(message, None),
    })
}

/// An optional `id` argument: a UUID, as text.
fn id_argument(args: &Json) -> Result<Option<Uuid>, String> {
    match args.get("id").filter(|id| !id.is_null()) {
        None => Ok(None),
        Some(id) => id
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .map(Some)
            .ok_or_else(|| "id must be a UUID".to_string()),
    }
}

/// An optional `limit` argument: an integer from 1 to [`MAX_LIMIT`].
fn limit_argument(args: &Json) -> Result<i64, String> {
    match args.get("limit").filter(|limit| !limit.is_null()) {
        None => Ok(DEFAULT_LIMIT),
        Some(limit) => limit
            .as_i64()
            .filter(|limit| (1..=MAX_LIMIT).contains(limit))
            .ok_or_else(|| format!("limit must be an integer from 1 to {MAX_LIMIT}")),
    }
}

/// `list_my_calls`: the caller's own requests at this desk in this tenant.
async fn list_my_calls(engine: &Engine, session: &Session, params: &Json) -> Result<Json, String> {
    let supervision = &engine.mcp_supervision;
    let store = supervision
        .store()
        .ok_or("tool is not available for this role")?;
    if !supervision.asks(&engine.metadata, &session.role) {
        return Err("tool is not available for this role".to_string());
    }
    let args = tool_arguments(params, &["id", "status", "limit"])?;
    let id = id_argument(&args)?;
    let status = match args.get("status").filter(|status| !status.is_null()) {
        None => None,
        Some(status) => Some(
            status
                .as_str()
                .filter(|status| STATUSES.contains(status))
                .ok_or_else(|| format!("status must be one of {}", STATUSES.join(", ")))?
                .to_string(),
        ),
    };
    let limit = limit_argument(&args)?;
    let subject = store.subject_of(session).ok_or_else(|| {
        format!(
            "{LIST_MY_CALLS} needs to know who is asking: the request carries no {}",
            store.subject
        )
    })?;
    let tenant = tenant_of(engine, session).ok_or_else(|| no_tenant(engine))?;

    let unreadable = |error: String| {
        // A failure to read is said, and is not an empty list: an agent told
        // that nothing waits would tell the user nothing waits.
        tracing::warn!(target: "donat::mcp", %error, "calls waiting for approval could not be read");
        format!("{LIST_MY_CALLS} could not read your calls")
    };
    let client = store
        .pool(engine)
        .map_err(unreadable)?
        .get()
        .await
        .map_err(|error| unreadable(error.to_string()))?;
    let role = session.role.as_str();
    let mut values: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&role, &subject, &tenant, &id, &status, &limit];
    if let Some(serving) = &store.serving {
        values.push(serving);
    }
    let rows = client
        .query(store.list_mine.as_str(), &values)
        .await
        .map_err(|error| unreadable(super::database_error(error)))?;
    let calls = rows
        .iter()
        .map(|row| {
            let decided_by = row
                .get::<_, Option<String>>("decider_role")
                .map(|role| json!({ "role": role, "subject": row.get::<_, Option<String>>("decider_subject") }));
            let mut call = JsonMap::new();
            call.insert("id".into(), json!(row.get::<_, Uuid>("id").to_string()));
            call.insert("tool".into(), json!(row.get::<_, String>("tool")));
            call.insert("arguments".into(), row.get::<_, Json>("arguments"));
            call.insert("status".into(), json!(row.get::<_, String>("status")));
            call.insert("requested_at".into(), json!(row.get::<_, String>("requested_at")));
            call.insert("expires_at".into(), json!(row.get::<_, String>("expires_at")));
            call.insert("decided_at".into(), json!(row.get::<_, Option<String>>("decided_at")));
            call.insert("decided_by".into(), decided_by.unwrap_or(Json::Null));
            call.insert("rejection".into(), json!(row.get::<_, Option<String>>("rejection")));
            call.insert(
                "result".into(),
                row.get::<_, Option<Json>>("result").unwrap_or(Json::Null),
            );
            call.insert(
                "error".into(),
                row.get::<_, Option<Json>>("error").unwrap_or(Json::Null),
            );
            if row.get::<_, bool>("result_omitted") {
                call.insert("result_omitted".into(), Json::Bool(true));
            }
            Json::Object(call)
        })
        .collect::<Vec<_>>();
    Ok(json!({ "calls": calls }))
}
