//! `approve_call` (spec 014 §9.3–§9.6): an approved call is made once, as the
//! person who asked it, and only if it is still one they may make and one the
//! approver could make themselves.
//!
//! One transaction on the approval source's pool does all of it:
//!
//! 1. the request is **claimed** — selected `FOR UPDATE` under the same cut
//!    as every approver tool: the approver's tenant, the pairs their role may
//!    decide, not their own call, still waiting and not expired;
//! 2. it is **proven again** against the metadata the engine serves now, with
//!    no statement: still published to the role that asked and still decided
//!    by the approver's role, its arguments still accepted, its condition
//!    still judgeable, and the call **planned** twice — under the approver's
//!    own live session, which proves the operation, the arguments and the
//!    columns are within the approver's permissions, and under the session
//!    the request was kept with, which is the one it runs under;
//! 3. it **runs** behind a savepoint, through the planner and the statements a
//!    live call of the requester takes, with every row filter, column
//!    permission, preset and tenant predicate that call gets;
//! 4. the request is **marked** executed, with what the call returned, or —
//!    when the database refused the call and the savepoint undid it — failed,
//!    with why; and the transaction commits.
//!
//! Exactly once: a second approval or a rejection of the same id waits on the
//! claim's lock and then finds the request decided. The write and the decision
//! commit together or not at all, so there is no moment at which the call ran
//! and the request still waits, or the reverse. A call the database refused
//! is decided too, and not retried by the next approver.
//!
//! A request kept from a session this engine issued remembers the row it was
//! issued for, and the connection or access key it was asked through. Before
//! the call runs, they are read again and held to what every live request of
//! that person is held to — the row still there, not blocked, the same role
//! and tenant, sessions not ended since the session was issued; the
//! connection not ended; the key not revoked or expired, and its role still
//! declared — and the call is refused, nothing written, if any no longer
//! stands. A session from an outside issuer or a hook names no row the engine
//! holds.
//!
//! A database error that says "not now" rather than "not this call" — a
//! serialization failure, a deadlock, a lock or a statement that timed out —
//! leaves the request waiting, and the approver is told to try again.
//!
//! Nothing here names a role. The approver's role is their own verified
//! session's; the requester's role and variables were taken from the verified
//! session of the request that asked, and written by the engine into a table
//! no surface writes. The engine runs that deferred request — it does not
//! build a session — exactly as a process runs a `run_as: caller` command
//! under the caller session it kept when it started.

use std::collections::HashMap;

use donat_metadata::role_admitted;
use donat_metadata::supervision::APPROVE_CALL;
use donat_schema::Session;
use serde_json::{Map as JsonMap, Value as Json, json};
use uuid::Uuid;

use super::decide::{Decider, admitted, decider, not_waiting, required_id, unrecorded};
use super::store::{
    MARK_DISPATCHED, MARK_EXECUTED, MARK_FAILED, MARK_NOT_SENT, MARK_NOT_SENT_EXPIRED,
    MARK_SENT_EXECUTED, MARK_SENT_FAILED,
};
use super::{Call, PlannedWrite, Unplanned, build_call, database_error, plan_write, published_to};
use crate::gql::{self, PostgresMutation};
use crate::mcp::{tool_arguments, tool_err, tool_ok};
use crate::state::{Engine, SharedState};

/// The most of what an approved call returned that is kept for the person
/// who asked, encoded. A larger result is kept as omitted.
const MAX_RESULT_BYTES: usize = 65_536;
/// The most a failed call's `{code, message}` takes, encoded.
const MAX_ERROR_BYTES: usize = 4_096;
/// The savepoint an approved call runs behind.
const SAVEPOINT: &str = "donat_approved_call";
/// The SQLSTATEs that say the database could not run the call just now —
/// a serialization failure, a deadlock, a lock not granted in time, a
/// statement cancelled by its timeout — rather than that it refuses the call.
const TRANSIENT: [&str; 4] = ["40001", "40P01", "55P03", "57014"];

/// The definition `tools/list` gives `approve_call`.
pub(crate) fn approve_call_def() -> Json {
    json!({
        "name": APPROVE_CALL,
        "description": "Approve a call that waits for your approval, and make it. The call runs once, as the person who asked it, with their permissions - not yours - and only if it is still one they may make and one you could make yourself. A call is decided once: a second approval is refused. Returns {\"id\": \"...\", \"status\": \"executed\"}; what the call returned is shown to the person who asked.",
        "annotations": {
            "title": "Approve Call",
            "readOnlyHint": false,
            "destructiveHint": true,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": { "id": { "type": "string", "format": "uuid" } },
            "required": ["id"],
            "additionalProperties": false
        }
    })
}

/// What an approval came to.
enum Approved {
    /// The call was made, and the request says what it returned.
    Executed(Uuid),
    /// The call was refused when it ran; nothing of it remains, and the
    /// request says why.
    Failed(Uuid),
}

/// Answer `approve_call`.
///
/// The approver is not handed what the call returned: it was read under the
/// requester's select permission, which may reach rows the approver's does
/// not. The person who asked reads it with `list_my_calls`.
pub(super) async fn approve_call(
    state: &SharedState,
    engine: &Engine,
    session: &Session,
    params: &Json,
) -> Json {
    match approve(state, engine, session, params).await {
        Ok(Approved::Executed(id)) => {
            tool_ok(json!({ "id": id.to_string(), "status": "executed" }))
        }
        Ok(Approved::Failed(id)) => tool_err(
            format!(
                "call `{id}` was approved and refused when it ran; the person who asked is told why, and it will not run again"
            ),
            Some(json!({ "id": id.to_string(), "status": "failed" })),
        ),
        Err(message) => tool_err(message, None),
    }
}

/// One claimed request, as the claim statement read it.
struct Claimed {
    id: Uuid,
    tool: String,
    arguments: JsonMap<String, Json>,
    requester_role: String,
    /// The person who asked, as the approver's tools name them.
    requester_subject: String,
    session: JsonMap<String, Json>,
    /// The row the session was issued for, and the connection or access key
    /// it is, when this engine issued it.
    issued: Option<crate::auth::session::Issued>,
}

async fn approve(
    state: &SharedState,
    engine: &Engine,
    session: &Session,
    params: &Json,
) -> Result<Approved, String> {
    admitted(engine, session)?;
    let args = tool_arguments(params, &["id"])?;
    let id = required_id(&args)?;
    let who = decider(engine, session, APPROVE_CALL)?;

    let mut client = who
        .store
        .pool(engine)
        .map_err(unrecorded)?
        .get()
        .await
        .map_err(|error| unrecorded(error.to_string()))?;
    let mut tx = client
        .transaction()
        .await
        .map_err(|error| unrecorded(database_error(error)))?;

    // 1. The claim. Leaving without committing — every return below before
    //    the end — rolls the transaction back: the request is left exactly as
    //    it was, still waiting.
    let mut values: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&id, &who.subject, &who.tools, &who.roles, &who.tenant];
    if let Some(serving) = &who.store.serving {
        values.push(serving);
    }
    let Some(row) = tx
        .query_opt(who.store.claim.as_str(), &values)
        .await
        .map_err(|error| unrecorded(database_error(error)))?
    else {
        return Err(not_waiting(id));
    };
    let (Json::Object(arguments), Json::Object(kept_session)) = (
        row.get::<_, Json>("arguments"),
        row.get::<_, Json>("session_json"),
    ) else {
        // The table holds objects only; a row that somehow does not is not a
        // call anybody could make.
        return Err(not_waiting(id));
    };
    let requester_role: String = row.get("requester_role");
    let issued = row
        .get::<_, Option<String>>("engine_user_id")
        .zip(row.get::<_, Option<i64>>("engine_issued_at"))
        .map(|(user_id, issued_at)| crate::auth::session::Issued {
            user_id,
            role: requester_role.clone(),
            tenant: row.get("engine_tenant"),
            issued_at,
            // What was kept is the person, when their session began, and the
            // connection or access key it was asked under: each is read again
            // before the call runs. Which application held the connection is
            // not kept — the connection's row is what ends it.
            client: None,
            grant: row.get("engine_grant_id"),
            key: row.get("engine_key_id"),
            password_change: false,
        });
    let claimed = Claimed {
        id,
        tool: row.get("tool"),
        arguments,
        requester_role,
        requester_subject: row.get("requester_subject"),
        session: kept_session,
        issued,
    };

    // A company MCP server's tool: an HTTP call no rollback undoes.
    if engine
        .mcp_supervision
        .tool(&claimed.tool)
        .is_some_and(|tool| tool.effect == super::Effect::Upstream)
    {
        return approve_upstream(state, engine, &who, tx, claimed).await;
    }

    // 2. The proof, against what the engine serves now.
    let (call, planned) = reprove(state, engine, session, &who, &claimed).await?;
    if let Some(issued) = &claimed.issued
        && !crate::auth::still_stands(state, issued).await
    {
        return Err(format!(
            "call `{id}` cannot run: the session it was asked under has ended since — the account of the person who asked was blocked, given another role or tenant, or signed out everywhere, or the connection or access key it was asked through was ended"
        ));
    }

    // 3. The call, as the person who asked, behind a savepoint.
    let mutation = PostgresMutation::render(&planned.roots, state.stringify_numerics);
    let savepoint = tx
        .savepoint(SAVEPOINT)
        .await
        .map_err(|error| unrecorded(database_error(error)))?;
    let ran = gql::run_postgres_mutation_reporting(&savepoint, &mutation).await;

    // 4. The decision, in the same transaction.
    let approved = match ran {
        Ok(data) => {
            savepoint
                .commit()
                .await
                .map_err(|error| unrecorded(database_error(error)))?;
            let data = gql::assemble_multi_source_response(&planned.response, [Json::Object(data)]);
            let result = call.result_of(data);
            let fits =
                serde_json::to_vec(&result).is_ok_and(|encoded| encoded.len() <= MAX_RESULT_BYTES);
            let (result, omitted) = if fits {
                (Some(result), false)
            } else {
                (None, true)
            };
            let marked = tx
                .execute(
                    MARK_EXECUTED,
                    &[&id, &who.role, &who.subject, &result, &omitted],
                )
                .await
                .map_err(|error| unrecorded(database_error(error)))?;
            if marked != 1 {
                return Err(unrecorded(format!(
                    "marking approval request {id} executed changed {marked} rows"
                )));
            }
            crate::notifications::approval_decided(
                engine,
                &*tx,
                id,
                &claimed.tool,
                crate::notifications::Decision::Approved,
            )
            .await
            .map_err(|error| unrecorded(database_error(error)))?;
            Approved::Executed(id)
        }
        Err(refused)
            if refused
                .sqlstate
                .as_deref()
                .is_some_and(|code| TRANSIENT.contains(&code)) =>
        {
            // Not a refusal of the call: the transaction is left without a
            // commit, so the claim is released and the request still waits.
            let code = refused.sqlstate.unwrap_or_default();
            return Err(format!(
                "call `{id}` could not run just now: the database was busy ({code}). Nothing was written and it still waits; approve it again in a moment"
            ));
        }
        Err(refused) => {
            savepoint
                .rollback()
                .await
                .map_err(|error| unrecorded(database_error(error)))?;
            let error = failure_of(&refused.body);
            let marked = tx
                .execute(MARK_FAILED, &[&id, &who.role, &who.subject, &error])
                .await
                .map_err(|error| unrecorded(database_error(error)))?;
            if marked != 1 {
                return Err(unrecorded(format!(
                    "marking approval request {id} failed changed {marked} rows"
                )));
            }
            crate::notifications::approval_decided(
                engine,
                &*tx,
                id,
                &claimed.tool,
                crate::notifications::Decision::Failed,
            )
            .await
            .map_err(|error| unrecorded(database_error(error)))?;
            Approved::Failed(id)
        }
    };
    tx.commit()
        .await
        .map_err(|error| unrecorded(database_error(error)))?;
    Ok(approved)
}

/// Approve a call of a company MCP server's tool (spec 021 §6). Two
/// transactions, because an HTTP call cannot be undone: the claimed request
/// is proven again and marked `dispatched`, and that commits; then the call is
/// sent, once, as the requester's call — with the deployment's credential, or
/// at an upstream held per person with the requester's own account, never the
/// approver's — and what it came to is recorded. A call that was not sent, or
/// whose requester's account is not connected, waits again; a call sent with no
/// answer stays `dispatched` and is never sent again. At most once.
async fn approve_upstream(
    state: &SharedState,
    engine: &Engine,
    who: &Decider<'_>,
    tx: deadpool_postgres::Transaction<'_>,
    claimed: Claimed,
) -> Result<Approved, String> {
    let id = claimed.id;
    let metadata = &engine.metadata;
    let inherited = &metadata.inherited_roles;
    // Proven again against what the engine serves now: still published to
    // the role that asked. The approver's role was proven by the claim; the
    // call is the requester's, never made with the approver's credential.
    let Some(tool) = metadata
        .mcp
        .upstreams
        .iter()
        .flat_map(|upstream| &upstream.tools)
        .find(|tool| tool.name == claimed.tool)
    else {
        return Err(format!(
            "call `{id}` cannot run: tool `{}` is no longer published",
            claimed.tool
        ));
    };
    if !role_admitted(&tool.permissions, inherited, &claimed.requester_role) {
        return Err(format!(
            "call `{id}` cannot run: tool `{}` is no longer published to role `{}`, which asked for it",
            claimed.tool, claimed.requester_role
        ));
    }
    if let Some(issued) = &claimed.issued
        && !crate::auth::still_stands(state, issued).await
    {
        return Err(format!(
            "call `{id}` cannot run: the session it was asked under has ended since — the account of the person who asked was blocked, given another role or tenant, or signed out everywhere, or the connection or access key it was asked through was ended"
        ));
    }

    // What the pinned schema requires is still given: after a re-pin an old
    // request may lack an argument the server now needs.
    if let Some(missing) =
        crate::mcp::gateway::missing_required(metadata, &claimed.tool, &claimed.arguments)
    {
        return Err(format!(
            "call `{id}` cannot run: it lacks the argument `{missing}`, which `{}` now requires",
            claimed.tool
        ));
    }
    // The connection the outcome is recorded on, before anything is sent: a
    // pool that cannot give one now refuses the approval with nothing sent.
    let mut recorder = who
        .store
        .pool(engine)
        .map_err(unrecorded)?
        .get()
        .await
        .map_err(|error| unrecorded(error.to_string()))?;

    // 1. Decided, and marked sent, before anything is sent.
    let marked = tx
        .execute(MARK_DISPATCHED, &[&id, &who.role, &who.subject])
        .await
        .map_err(|error| unrecorded(database_error(error)))?;
    if marked != 1 {
        return Err(unrecorded(format!(
            "marking approval request {id} dispatched changed {marked} rows"
        )));
    }
    tx.commit()
        .await
        .map_err(|error| unrecorded(database_error(error)))?;

    // 2. Sent, once, and what it came to recorded — on a task of its own, so
    //    a request dropped while the call is in flight (a client that went
    //    away, a drain) still records what the call came to.
    //    Sent as the requester's call: at an upstream held per person, with
    //    their own account, found from the session the request was kept with
    //    — never the approver's, who needs no account there.
    let metadata = engine.metadata.clone();
    let tool = claimed.tool.clone();
    let arguments = Json::Object(claimed.arguments);
    let kept = claimed.session;
    let state = state.clone();
    let task = tokio::spawn(async move {
        let sent = crate::mcp::gateway::dispatch(&state, &metadata, &tool, arguments, &kept).await;
        let engine = state.engine_snapshot().await;
        let recorded = record_dispatch(&engine, &mut recorder, id, &tool, &sent).await;
        if let Err(error) = &recorded {
            tracing::error!(target: "donat::mcp", %id, %error, outcome = sent.word(), "an approved upstream call was sent and its outcome could not be recorded");
        }
        (sent, recorded)
    });
    let (sent, recorded) = task.await.map_err(|_| {
        format!("call `{id}` was sent, and what it came to is not known; it will not be sent again")
    })?;
    if let Err(error) = recorded {
        return Err(format!(
            "call `{id}` was sent, and what it came to could not be recorded ({error}); it will not be sent again"
        ));
    }
    match sent {
        crate::mcp::gateway::Dispatch::Answered(_) => Ok(Approved::Executed(id)),
        crate::mcp::gateway::Dispatch::Refused(_) => Ok(Approved::Failed(id)),
        crate::mcp::gateway::Dispatch::NotSent(why) => Err(format!(
            "call `{id}` was not sent: {why} It still waits; approve it again later."
        )),
        crate::mcp::gateway::Dispatch::Unknown(why) => Err(format!(
            "call `{id}` was sent and no answer came: {why} Whether it was made is unknown; it will not be sent again."
        )),
        crate::mcp::gateway::Dispatch::NotConnected {
            upstream, refused, ..
        } => Err(not_connected_for_approver(
            id,
            &claimed.requester_subject,
            &upstream,
            refused,
        )),
    }
}

/// What the approver is told when an approved call made nothing because the
/// requester's own account at `upstream` is not connected, or was refused
/// even after it was renewed. Their own account has nothing to do with it.
fn not_connected_for_approver(id: Uuid, requester: &str, upstream: &str, refused: bool) -> String {
    if refused {
        format!(
            "call `{id}` was not made: `{upstream}` refused `{requester}`'s account, even after it was renewed; it waits again."
        )
    } else {
        format!(
            "call `{id}` was not sent: `{requester}`'s account at `{upstream}` is not connected; it waits again."
        )
    }
}

/// Record what sending an approved upstream call of `tool` came to.
async fn record_dispatch(
    engine: &Engine,
    client: &mut deadpool_postgres::Object,
    id: Uuid,
    tool: &str,
    sent: &crate::mcp::gateway::Dispatch,
) -> Result<(), String> {
    use crate::mcp::gateway::Dispatch;
    // Why it waits again, for the person who asked: `list_my_calls` shows it
    // beside the request until it is approved again.
    let not_made = match sent {
        Dispatch::NotSent(why) => Some(json!({
            "code": "not-sent",
            "message": format!("`{tool}` was approved and not sent: {why} It waits for approval again."),
        })),
        Dispatch::NotConnected {
            upstream,
            refused,
            connect_url,
        } => Some(json!({
            "code": "upstream-not-connected",
            "message": crate::mcp::gateway::not_connected_for_requester(
                upstream,
                tool,
                *refused,
                connect_url.as_deref(),
            ),
        })),
        _ => None,
    };
    let outcome = match sent {
        Dispatch::Answered(result) => {
            let kept = result.as_ref().filter(|result| {
                serde_json::to_vec(result).is_ok_and(|encoded| encoded.len() <= MAX_RESULT_BYTES)
            });
            let omitted = kept.is_none();
            return decided(
                engine,
                client,
                id,
                tool,
                MARK_SENT_EXECUTED,
                &[&id, &kept, &omitted],
                crate::notifications::Decision::Approved,
            )
            .await;
        }
        Dispatch::Refused(error) => {
            return decided(
                engine,
                client,
                id,
                tool,
                MARK_SENT_FAILED,
                &[&id, error],
                crate::notifications::Decision::Failed,
            )
            .await;
        }
        Dispatch::NotSent(_) | Dispatch::NotConnected { .. } => {
            match client.execute(MARK_NOT_SENT, &[&id, &not_made]).await {
                // The same call was asked for again while this one was being
                // sent, and waits already: this one ends, the other waits.
                Err(error)
                    if error.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION) =>
                {
                    client.execute(MARK_NOT_SENT_EXPIRED, &[&id]).await
                }
                other => other,
            }
        }
        // Left as it is: dispatched, never sent again.
        Dispatch::Unknown(_) => return Ok(()),
    };
    outcome.map(|_| ()).map_err(database_error)
}

/// Record what an approved upstream call came to, and tell the person who
/// asked, in one transaction.
async fn decided(
    engine: &Engine,
    client: &mut deadpool_postgres::Object,
    id: Uuid,
    tool: &str,
    statement: &str,
    values: &[&(dyn tokio_postgres::types::ToSql + Sync)],
    decision: crate::notifications::Decision,
) -> Result<(), String> {
    let tx = client.transaction().await.map_err(database_error)?;
    tx.execute(statement, values)
        .await
        .map_err(database_error)?;
    crate::notifications::approval_decided(engine, &*tx, id, tool, decision)
        .await
        .map_err(database_error)?;
    tx.commit().await.map_err(database_error)
}

/// Why a call did not plan, in one line: the planner's first message, or why
/// it is not one write of the approval source.
fn why_unplanned(
    unplanned: Result<PlannedWrite, Unplanned>,
    source: &str,
) -> Result<PlannedWrite, String> {
    match unplanned {
        Ok(planned) if planned.source == source => Ok(planned),
        Ok(_) | Err(Unplanned::NotAWrite) => {
            Err(format!("it is not one write of source `{source}`"))
        }
        Err(Unplanned::Refused(body)) => Err(first_message(&body)),
    }
}

/// The first message of a GraphQL errors body, or of a tool's refusal.
fn first_message(body: &Json) -> String {
    body.pointer("/errors/0/message")
        .or_else(|| body.pointer("/content/0/text"))
        .and_then(Json::as_str)
        .unwrap_or("the call was refused")
        .to_string()
}

/// The session the request was kept with, as the call runs under it: every
/// variable the verified session held, with the role it acted in.
fn requester_session(role: &str, kept: &JsonMap<String, Json>) -> Session {
    let mut vars: HashMap<String, String> = kept
        .iter()
        .map(|(name, value)| {
            let value = match value {
                Json::String(text) => text.clone(),
                other => other.to_string(),
            };
            (name.to_ascii_lowercase(), value)
        })
        .collect();
    vars.insert("x-donat-role".to_string(), role.to_string());
    vars.insert("x-hasura-role".to_string(), role.to_string());
    Session {
        role: role.to_string(),
        vars,
        backend_request: false,
    }
}

/// §9.4 (3): prove the claimed request again against the current snapshot.
/// The call as the requester runs, and its plan, or the refusal.
async fn reprove(
    state: &SharedState,
    engine: &Engine,
    approver: &Session,
    who: &Decider<'_>,
    claimed: &Claimed,
) -> Result<(Call, PlannedWrite), String> {
    let Claimed {
        id,
        tool,
        arguments,
        requester_role,
        requester_subject: _,
        session,
        issued: _,
    } = claimed;
    let metadata = &engine.metadata;

    // a. Still a call this approver decides: its tool published to the role
    //    that asked, still supervised, and decided by the approver's role.
    //    These are eligibility, and are refused as eligibility is.
    let approval = engine
        .mcp_supervision
        .tool(tool)
        .and_then(|supervised| supervised.approval.as_ref())
        .filter(|approval| role_admitted(&approval.by, &metadata.inherited_roles, who.role))
        .filter(|_| published_to(metadata, tool, requester_role))
        .ok_or_else(|| not_waiting(*id))?;

    // b. Its arguments are still accepted from the role that asked.
    let problems = crate::mcp::context::prove_call(
        metadata,
        &engine.catalogs,
        tool,
        arguments,
        requester_role,
    );
    if !problems.is_empty() {
        return Err(format!(
            "call `{id}` cannot run as it was requested any more: {}",
            problems.join("; ")
        ));
    }

    // c. Its condition can still be judged. Its value does not matter: `when`
    //    reads only the arguments, so it can only turn false through a
    //    redeploy that lowered the supervision, and the call is then one the
    //    requester may make unsupervised.
    if let Some(condition) = &approval.condition {
        condition
            .judgeable(&engine.rule_catalog, arguments)
            .map_err(|error| {
                format!(
                    "call `{id}` cannot run: its approval condition no longer evaluates ({error})"
                )
            })?;
    }

    let source = who.store.source.as_str();
    let asked = Json::Object(arguments.clone());

    // d. The approver could make it: planned under their own live session.
    let mine = build_call(
        engine,
        &approver.role,
        approver.backend_request,
        tool,
        &asked,
    )
    .map_err(|refusal| first_message(&refusal));
    let mine = match mine {
        Ok(call) => why_unplanned(plan_write(state, approver, &call).await, source),
        Err(why) => Err(why),
    };
    mine.map_err(|why| {
        format!("you could not make call `{id}` yourself, so you may not approve it: {why}")
    })?;

    // e. It still runs as the person who asked: planned under the session the
    //    request was kept with.
    let requester = requester_session(requester_role, session);
    let theirs = build_call(engine, requester_role, false, tool, &asked)
        .map_err(|refusal| first_message(&refusal));
    let refused =
        |why: String| format!("call `{id}` cannot run as role `{requester_role}` any more: {why}");
    let call = theirs.map_err(refused)?;
    let planned =
        why_unplanned(plan_write(state, &requester, &call).await, source).map_err(refused)?;
    Ok((call, planned))
}

/// What a refused call's GraphQL errors body becomes for the person who
/// asked: `{code, message}`, at most [`MAX_ERROR_BYTES`] encoded.
fn failure_of(body: &Json) -> Json {
    let code = body
        .pointer("/errors/0/extensions/code")
        .and_then(Json::as_str)
        .unwrap_or("unexpected");
    let mut message: String = first_message(body);
    loop {
        let error = json!({ "code": code, "message": message });
        let fits = serde_json::to_vec(&error).is_ok_and(|encoded| encoded.len() <= MAX_ERROR_BYTES);
        if fits || message.is_empty() {
            return error;
        }
        let keep = message.chars().count() * 3 / 4;
        message = message.chars().take(keep).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_requester_session_is_the_one_kept_with_the_role_it_acted_in() {
        let kept = json!({ "x-donat-user-id": "alice", "X-Donat-Desk": "front" });
        let session = requester_session("clerk", kept.as_object().expect("an object"));
        assert_eq!(session.role, "clerk");
        assert!(!session.backend_request);
        let mut vars: Vec<(&str, &str)> = session
            .vars
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        vars.sort();
        assert_eq!(
            vars,
            [
                ("x-donat-desk", "front"),
                ("x-donat-role", "clerk"),
                ("x-donat-user-id", "alice"),
                ("x-hasura-role", "clerk"),
            ]
        );
    }

    /// The approver is told whose account it was — the requester's, never
    /// their own — and that the call waits again.
    #[test]
    fn the_approver_is_told_the_requesters_account_is_not_connected() {
        let id = Uuid::nil();
        assert_eq!(
            not_connected_for_approver(id, "ana", "jira", false),
            "call `00000000-0000-0000-0000-000000000000` was not sent: `ana`'s account at `jira` is not connected; it waits again."
        );
        assert_eq!(
            not_connected_for_approver(id, "ana", "jira", true),
            "call `00000000-0000-0000-0000-000000000000` was not made: `jira` refused `ana`'s account, even after it was renewed; it waits again."
        );
    }

    #[test]
    fn a_failure_is_kept_as_its_code_and_message_within_the_bound() {
        let body = json!({ "errors": [{
            "extensions": { "path": "$", "code": "constraint-violation" },
            "message": "Check constraint violation. new row violates check constraint",
        }] });
        assert_eq!(
            failure_of(&body),
            json!({ "code": "constraint-violation", "message": "Check constraint violation. new row violates check constraint" })
        );
        let long = json!({ "errors": [{ "extensions": { "code": "unexpected" }, "message": "é".repeat(10_000) }] });
        let kept = failure_of(&long);
        assert_eq!(kept["code"], json!("unexpected"));
        assert!(serde_json::to_vec(&kept).expect("encodes").len() <= MAX_ERROR_BYTES);
        assert!(!kept["message"].as_str().expect("a message").is_empty());
        assert_eq!(
            failure_of(&json!({})),
            json!({ "code": "unexpected", "message": "the call was refused" })
        );
    }
}
