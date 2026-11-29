//! A call that needs approval (spec 014 §6): what `tools/call` does with a
//! call of a supervised tool before it would run it.
//!
//! In order, after the tool's own role and argument checks: the condition is
//! judged over the call's arguments — an error refuses the call, it is never
//! read as "no approval needed"; a call the condition does not hold for runs
//! as it always did. Otherwise the request must name a person and, in a
//! tenanted deployment, a tenant; the call is **planned** as the caller, so an
//! approver is never asked about a call that could not run; and then it is
//! kept, with the session that asked, and nothing of it is made.
//!
//! Whose a request is — role, person, tenant, session — is the verified
//! session's word and nothing the call said. The session is kept whole except
//! for the variables that select a role: the role is kept on its own, as the
//! one the session's token granted and `X-Donat-Role` picked.
//!
//! The same call by the same person at the same desk, while it waits, is one
//! request: three statements in one transaction keep it so under `READ
//! COMMITTED`, including when two first requests arrive at once.

use donat_schema::Session;
use serde_json::{Map as JsonMap, Value as Json, json};
use uuid::Uuid;

use super::store::ApprovalStore;
use super::{Approval, Unplanned, build_call, no_tenant, plan_write, tenant_of};
use crate::mcp::tool_err;
use crate::state::{Engine, SharedState};

/// How long a request waits for a decision, in days.
pub(super) const EXPIRY_DAYS: i32 = 7;

/// The most a kept session may take, encoded.
const MAX_SESSION_BYTES: usize = 65_536;

/// The session variables that select a role. The role a request acts in is
/// kept on its own; these are never kept.
const ROLE_SELECTORS: [&str; 6] = [
    "x-donat-role",
    "x-hasura-role",
    "x-donat-allowed-roles",
    "x-hasura-allowed-roles",
    "x-donat-default-role",
    "x-hasura-default-role",
];

/// The roles of `by`, as a sentence names them.
pub(super) fn approvers(by: &[String]) -> String {
    by.join(" or ")
}

/// What `tools/list` adds to a supervised tool's description, after the
/// deployment's own text (§6.5).
pub(crate) fn approval_sentence(approval: &Approval) -> String {
    let by = approvers(&approval.by);
    match approval
        .condition
        .as_ref()
        .and_then(|condition| condition.description.as_deref())
    {
        Some(description) => format!(
            " A call waits for approval by {by} when {description}; it then returns a request id instead of a result."
        ),
        None => format!(
            " Every call waits for approval by {by}; it returns a request id instead of a result."
        ),
    }
}

/// The session a request is kept with: every variable of the verified
/// session but the ones that select a role, or the refusal when it is too
/// large to keep.
pub(super) fn captured_session(session: &Session) -> Result<JsonMap<String, Json>, String> {
    let captured: JsonMap<String, Json> = session
        .vars
        .iter()
        .filter(|(name, _)| !ROLE_SELECTORS.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), Json::String(value.clone())))
        .collect();
    let bytes = serde_json::to_vec(&captured).map_or(usize::MAX, |encoded| encoded.len());
    if bytes > MAX_SESSION_BYTES {
        return Err(format!(
            "this call needs approval, and the session it would run under is too large to keep ({bytes} bytes; at most {MAX_SESSION_BYTES}). Nothing was done."
        ));
    }
    Ok(captured)
}

/// The arguments of a call as it is kept: the object the call was made with,
/// `{}` when it sent none.
pub(super) fn arguments_of(params: &Json) -> JsonMap<String, Json> {
    params
        .get("arguments")
        .and_then(Json::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Decide whether the call of the published tool `tool` waits for a person,
/// and keep it if it does: the result `tools/call` answers with, or nothing
/// when the call is to run as it always did.
///
/// Asked after the tool's own role and argument checks have passed.
pub(crate) async fn hold(
    state: &SharedState,
    session: &Session,
    tool: &str,
    params: &Json,
) -> Option<Json> {
    // A snapshot, not the lock: nothing below holds the engine while the
    // database is waited on.
    let engine = state.engine_snapshot().await;
    let approval = engine.mcp_supervision.tool(tool)?.approval.clone()?;
    let arguments = arguments_of(params);
    let call = match build_call(
        &engine,
        &session.role,
        session.backend_request,
        tool,
        &Json::Object(arguments.clone()),
    ) {
        Ok(call) => call,
        Err(refusal) => return Some(refusal),
    };
    if let Some(condition) = &approval.condition {
        match condition.holds(&engine.rule_catalog, &call.variables) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(refusal) => return Some(tool_err(refusal, None)),
        }
    }
    Some(
        match keep(state, &engine, session, tool, &approval, &arguments, &call).await {
            Ok(result) => result,
            Err(refusal) => refusal,
        },
    )
}

/// Everything after the condition held: who asks, the plan, the request.
async fn keep(
    state: &SharedState,
    engine: &Engine,
    session: &Session,
    tool: &str,
    approval: &Approval,
    arguments: &JsonMap<String, Json>,
    call: &super::Call,
) -> Result<Json, Json> {
    let refuse = |message: String| tool_err(message, None);
    let Some(store) = engine.mcp_supervision.store() else {
        return Err(refuse(
            "this call needs approval, and this deployment has nowhere to keep it. Nothing was done."
                .to_string(),
        ));
    };
    let subject = store.subject_of(session).ok_or_else(|| {
        refuse(format!(
            "this call needs approval, and a request for approval belongs to a person: the request carries no {}. Nothing was done.",
            store.subject
        ))
    })?;
    let tenant = tenant_of(engine, session).ok_or_else(|| refuse(no_tenant(engine)))?;

    // Planned, never run: the approver is not asked about a call that could
    // not run, and a call the planner refuses is refused as it always was.
    match plan_write(state, session, call).await {
        Ok(planned) if planned.source == store.source => {}
        Ok(_) | Err(Unplanned::NotAWrite) => {
            return Err(refuse(format!(
                "tool `{tool}` cannot wait for approval: a call of it is not one write of source `{}`. Nothing was done.",
                store.source
            )));
        }
        Err(Unplanned::Refused(body)) => return Err(call.refused(body)),
    }

    let captured = captured_session(session).map_err(refuse)?;
    let kept = keep_request(
        engine,
        store,
        &session.role,
        subject,
        &tenant,
        tool,
        arguments,
        &captured,
    )
    .await
    .map_err(|error| {
        // What the database said is the operator's to read, not the
        // caller's: it may name a table, a type or a value.
        tracing::warn!(target: "donat::mcp", %error, "a request for approval could not be kept");
        refuse(
            "this call needs approval, and the request could not be kept. Nothing was done."
                .to_string(),
        )
    })?;
    match kept {
        Kept::Waiting { id, expires_at } => Ok(waiting(id, approval, &expires_at)),
        Kept::NotServed => Err(refuse(
            "nothing was requested: your tenant is not being served".to_string(),
        )),
        Kept::Lapsed => Err(refuse(
            "the request could not be kept; call the tool again".to_string(),
        )),
    }
}

/// What keeping a request came to.
enum Kept {
    /// The request waits: kept now, or the same call kept earlier.
    Waiting { id: Uuid, expires_at: String },
    /// The registry does not serve the caller's tenant.
    NotServed,
    /// The same call's request lapsed between the statements.
    Lapsed,
}

/// The three statements of §6.3, in one transaction.
#[allow(clippy::too_many_arguments)]
async fn keep_request(
    engine: &Engine,
    store: &ApprovalStore,
    role: &str,
    subject: &str,
    tenant: &str,
    tool: &str,
    arguments: &JsonMap<String, Json>,
    session: &JsonMap<String, Json>,
) -> Result<Kept, String> {
    let mut client = store
        .pool(engine)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    let tx = client
        .transaction()
        .await
        .map_err(crate::mcp::supervision::database_error)?;
    let arguments = Json::Object(arguments.clone());
    let session = Json::Object(session.clone());
    let mut call: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&role, &subject, &tenant, &tool, &arguments];
    if let Some(serving) = &store.serving {
        call.push(serving);
    }
    tx.execute(store.expire_lapsed.as_str(), &call)
        .await
        .map_err(crate::mcp::supervision::database_error)?;

    let mut kept: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![
        &role,
        &subject,
        &tenant,
        &tool,
        &arguments,
        &session,
        &EXPIRY_DAYS,
    ];
    if let Some(serving) = &store.serving {
        kept.push(serving);
    }
    let outcome = match tx
        .query_opt(store.keep.as_str(), &kept)
        .await
        .map_err(crate::mcp::supervision::database_error)?
    {
        Some(row) => Kept::Waiting {
            id: row.get("id"),
            expires_at: row.get("expires_at"),
        },
        None => {
            let row = tx
                .query_one(store.waiting.as_str(), &call)
                .await
                .map_err(crate::mcp::supervision::database_error)?;
            match (
                row.get::<_, bool>("serving"),
                row.get::<_, Option<Uuid>>("id"),
            ) {
                (_, Some(id)) => Kept::Waiting {
                    id,
                    expires_at: row.get("expires_at"),
                },
                (false, None) => Kept::NotServed,
                (true, None) => Kept::Lapsed,
            }
        }
    };
    tx.commit()
        .await
        .map_err(crate::mcp::supervision::database_error)?;
    Ok(outcome)
}

/// The answer to a call that waits (§6.4). `isError` is false — nothing
/// failed, and an agent told "error" retries — and `content` is a sentence of
/// its own: nothing in it is untrusted, and a client that ignores
/// `structuredContent` must still learn that nothing was done.
fn waiting(id: Uuid, approval: &Approval, expires_at: &str) -> Json {
    let text = format!(
        "This call was not made. It needs approval by {} and waits as request {id} until {expires_at}. Tell the user; call list_my_calls to see whether it was approved and what it returned.",
        approvers(&approval.by)
    );
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": {
            "approval": {
                "id": id.to_string(),
                "status": "pending",
                "by": approval.by,
                "condition": approval
                    .condition
                    .as_ref()
                    .and_then(|condition| condition.description.clone()),
                "expires_at": expires_at,
            }
        },
        "isError": false,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn session(vars: &[(&str, &str)]) -> Session {
        Session {
            role: "clerk".to_string(),
            vars: vars
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect::<HashMap<_, _>>(),
            backend_request: false,
        }
    }

    #[test]
    fn a_kept_session_drops_exactly_the_six_role_selectors() {
        let mut vars = vec![
            ("x-donat-user-id", "alice"),
            ("x-donat-tenant-id", "t1"),
            ("x-hasura-org", "acme"),
            ("x-donat-roles", "kept: not a selector"),
        ];
        vars.extend(ROLE_SELECTORS.iter().map(|name| (*name, "manager")));
        let captured = captured_session(&session(&vars)).expect("small enough");
        assert_eq!(
            Json::Object(captured),
            json!({
                "x-donat-user-id": "alice",
                "x-donat-tenant-id": "t1",
                "x-hasura-org": "acme",
                "x-donat-roles": "kept: not a selector",
            })
        );
    }

    #[test]
    fn a_session_too_large_to_keep_refuses_the_call() {
        let big = "x".repeat(MAX_SESSION_BYTES);
        let refusal = captured_session(&session(&[("x-donat-blob", &big)]))
            .expect_err("larger than the bound");
        assert_eq!(
            refusal,
            "this call needs approval, and the session it would run under is too large to keep (65555 bytes; at most 65536). Nothing was done."
        );
        let fits = "x".repeat(MAX_SESSION_BYTES - r#"{"x-donat-blob":""}"#.len());
        assert!(captured_session(&session(&[("x-donat-blob", &fits)])).is_ok());
    }

    #[test]
    fn the_tools_list_sentence_says_which_calls_wait() {
        let mut approval = Approval {
            by: vec!["manager".to_string()],
            condition: Some(super::super::Condition {
                rule: "sale_needs_a_manager".to_string(),
                bindings: vec![],
                description: Some("the pet is sold at 400 dollars or more".to_string()),
            }),
        };
        assert_eq!(
            approval_sentence(&approval),
            " A call waits for approval by manager when the pet is sold at 400 dollars or more; it then returns a request id instead of a result."
        );
        approval
            .condition
            .as_mut()
            .expect("a condition")
            .description = None;
        assert_eq!(
            approval_sentence(&approval),
            " Every call waits for approval by manager; it returns a request id instead of a result."
        );
        approval.condition = None;
        approval.by.push("owner".to_string());
        assert_eq!(
            approval_sentence(&approval),
            " Every call waits for approval by manager or owner; it returns a request id instead of a result."
        );
    }

    #[test]
    fn a_waiting_call_says_nothing_was_done() {
        let approval = Approval {
            by: vec!["manager".to_string()],
            condition: None,
        };
        let id = Uuid::parse_str("0b5e6a0e-3d0c-4b8e-9a51-2f0f6c1d7e42").expect("a uuid");
        assert_eq!(
            waiting(id, &approval, "2026-12-06T10:00:00Z"),
            json!({
                "content": [{ "type": "text", "text": "This call was not made. It needs approval by manager and waits as request 0b5e6a0e-3d0c-4b8e-9a51-2f0f6c1d7e42 until 2026-12-06T10:00:00Z. Tell the user; call list_my_calls to see whether it was approved and what it returned." }],
                "structuredContent": { "approval": {
                    "id": "0b5e6a0e-3d0c-4b8e-9a51-2f0f6c1d7e42",
                    "status": "pending",
                    "by": ["manager"],
                    "condition": null,
                    "expires_at": "2026-12-06T10:00:00Z",
                } },
                "isError": false,
            })
        );
    }
}
