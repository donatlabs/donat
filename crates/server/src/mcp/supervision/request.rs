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
//! COMMITTED`, including when two first requests arrive at once. Asked again
//! under a session that differs, the one request takes the newer session.
//!
//! What waits is bounded: a decimal the condition reads must be one the call
//! keeps as the condition reads it; the arguments are kept only within a byte
//! ceiling and only with nothing in them the approver could not see; one
//! person has at most [`MAX_WAITING_PER_PERSON`] calls waiting in a tenant.
//! A session this engine issued is remembered by its row, issue time and
//! tenant, and by the connection or access key it is, so that the approval
//! can ask whether it still stands.
//!
//! A client that can ask its user a question (form elicitation, spec 017) is
//! answered `input_required` before anything is kept: the person — not their
//! agent — confirms that the call is to be sent for a decision and may say
//! why. Declined, nothing is kept. Every refusal above comes first, so nobody
//! is asked to confirm a call that could not have waited. The engine issues
//! no `requestState`: the retried call carries the call and the answer.

use donat_schema::Session;
use serde_json::{Map as JsonMap, Value as Json, json};
use uuid::Uuid;

use super::store::ApprovalStore;
use super::{Approval, Unplanned, build_call, no_tenant, plan_write, tenant_of};
use crate::mcp::protocol::{self, Answer};
use crate::mcp::tool_err;
use crate::state::{Engine, SharedState};

/// The key the engine asks its question under, in `inputRequests`, and reads
/// the person's answer from, in `inputResponses`.
pub(crate) const APPROVAL_INPUT: &str = "approval";

/// The most characters a reason may take: what the form advertises as
/// `maxLength`, and what the column holds.
const MAX_REASON_CHARS: usize = 500;

/// The most of a call's arguments the question shows, encoded.
const MAX_SHOWN_ARGUMENTS: usize = 600;

/// How long a request waits for a decision, in days.
pub(super) const EXPIRY_DAYS: i32 = 7;

/// The most a kept session may take, encoded.
const MAX_SESSION_BYTES: usize = 65_536;

/// The most a kept call's arguments may take, encoded. They are shown to the
/// approver's agent, and kept for up to 37 days.
pub(super) const MAX_ARGUMENTS_BYTES: usize = 16_384;

/// The most calls one person may have waiting for a decision in one tenant,
/// as `store_query` holds one person to a number of stored pairs. Past it a
/// new call is refused, not queued: an approver is not to be buried.
pub(super) const MAX_WAITING_PER_PERSON: i64 = 100;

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

/// The arguments of a call as they may be kept: within
/// [`MAX_ARGUMENTS_BYTES`] encoded, and nothing in a key or a string the
/// approver could not see — the rule a stored pair and a knowledge file are
/// held to, applied by the same functions. The refusal otherwise.
pub(super) fn keepable_arguments(arguments: &JsonMap<String, Json>) -> Result<(), String> {
    let bytes = serde_json::to_vec(arguments).map_or(usize::MAX, |encoded| encoded.len());
    if bytes > MAX_ARGUMENTS_BYTES {
        return Err(format!(
            "this call needs approval, and its arguments are too large to keep ({bytes} bytes; at most {MAX_ARGUMENTS_BYTES}). Nothing was done."
        ));
    }
    donat_metadata::knowledge::check_visible_arguments(arguments).map_err(|hidden| {
        format!(
            "this call needs approval, and the person who decides could not read it: {hidden}. Nothing was done."
        )
    })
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
    headers: &axum::http::HeaderMap,
    tool: &str,
    params: &Json,
) -> Option<Json> {
    // A snapshot, not the lock: nothing below holds the engine while the
    // database is waited on.
    let engine = state.engine_snapshot().await;
    let supervised = engine.mcp_supervision.tool(tool)?;
    let approval = supervised.approval.clone()?;
    let arguments = arguments_of(params);
    let issued = crate::auth::issued_session(state, headers, &session.role);
    // A company MCP server's tool: no GraphQL to build or plan, and no
    // condition — every call waits (spec 021 §6).
    if supervised.effect == super::Effect::Upstream {
        return Some(
            match keep(
                state,
                &engine,
                session,
                issued.as_ref(),
                tool,
                &approval,
                &arguments,
                None,
            )
            .await
            {
                Ok(result) => result,
                Err(refusal) => refusal,
            },
        );
    }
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
        // The value the condition judges is the value the call writes: an
        // argument with more decimal places than its column keeps would be
        // judged as written and stored rounded.
        if let Err(refusal) = condition.kept_exactly(&call.variables) {
            return Some(tool_err(refusal, None));
        }
        match condition.holds(&engine.rule_catalog, &call.variables) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(refusal) => return Some(tool_err(refusal, None)),
        }
    }
    // The session this engine issued, when it did: its row is read again
    // when the call is approved.
    Some(
        match keep(
            state,
            &engine,
            session,
            issued.as_ref(),
            tool,
            &approval,
            &arguments,
            Some(&call),
        )
        .await
        {
            Ok(result) => result,
            Err(refusal) => refusal,
        },
    )
}

/// Everything after the condition held: who asks, the plan, the request.
#[allow(clippy::too_many_arguments)]
async fn keep(
    state: &SharedState,
    engine: &Engine,
    session: &Session,
    issued: Option<&crate::auth::session::Issued>,
    tool: &str,
    approval: &Approval,
    arguments: &JsonMap<String, Json>,
    call: Option<&super::Call>,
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
    if let Some(call) = call {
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
    }

    keepable_arguments(arguments).map_err(refuse)?;
    let captured = captured_session(session).map_err(refuse)?;
    let reason = match confirmation(tool, approval, arguments) {
        Confirmation::NotAsked => None,
        // Asked only when the call would wait as a new request: not when the
        // same call waits already, and not when keeping it would be refused
        // — a tenant not served, a person at the ceiling. Either way the
        // keep below answers as it always did.
        Confirmation::Ask(question) => {
            if would_wait_anew(
                engine,
                store,
                &session.role,
                subject,
                &tenant,
                tool,
                arguments,
            )
            .await
            {
                return Ok(question);
            }
            None
        }
        Confirmation::Declined => return Ok(not_sent(approval)),
        Confirmation::Confirmed(reason) => reason,
    };
    let kept = keep_request(
        engine,
        store,
        Requester {
            role: &session.role,
            subject,
            tenant: &tenant,
            issued,
        },
        tool,
        arguments,
        &captured,
        reason.as_deref(),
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
        Kept::Full => Err(refuse(format!(
            "this call needs approval, and you already have {MAX_WAITING_PER_PERSON} calls waiting for a decision; wait until one is decided. Nothing was done."
        ))),
    }
}

/// What the person said, when their client could be asked.
#[derive(Debug, PartialEq)]
enum Confirmation {
    /// The client cannot ask: the request is kept as it always was.
    NotAsked,
    /// The `input_required` result that asks.
    Ask(Json),
    /// The person declined or dismissed the question.
    Declined,
    /// The person confirmed, with the reason they gave or none.
    Confirmed(Option<String>),
}

fn confirmation(
    tool: &str,
    approval: &Approval,
    arguments: &JsonMap<String, Json>,
) -> Confirmation {
    let Some(elicitation) = protocol::form_elicitation() else {
        return Confirmation::NotAsked;
    };
    match protocol::answer(&elicitation.responses, APPROVAL_INPUT) {
        Answer::Declined => Confirmation::Declined,
        Answer::Accepted(content) => match reason_of(&content) {
            Ok(reason) => Confirmation::Confirmed(reason),
            // An answer the engine cannot keep is asked again, saying why:
            // the revision's "respond with a new InputRequiredResult".
            Err(problem) => Confirmation::Ask(question(tool, approval, arguments, Some(&problem))),
        },
        Answer::Unanswered => Confirmation::Ask(question(tool, approval, arguments, None)),
    }
}

/// Whether a call of `tool` with `arguments` would be kept as a new request
/// for this person now: their tenant is served, the same call does not wait
/// already, and they are under the ceiling. A database that cannot say is
/// not asked about; the keep that follows says what is wrong.
#[allow(clippy::too_many_arguments)]
async fn would_wait_anew(
    engine: &Engine,
    store: &ApprovalStore,
    role: &str,
    subject: &str,
    tenant: &str,
    tool: &str,
    arguments: &JsonMap<String, Json>,
) -> bool {
    let Ok(pool) = store.pool(engine) else {
        return false;
    };
    let Ok(client) = pool.get().await else {
        return false;
    };
    let arguments = Json::Object(arguments.clone());
    let mut call: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&role, &subject, &tenant, &tool, &arguments];
    if let Some(serving) = &store.serving {
        call.push(serving);
    }
    match client.query_one(store.waiting.as_str(), &call).await {
        Ok(row) => {
            row.get::<_, bool>("serving")
                && row.get::<_, Option<Uuid>>("id").is_none()
                && row.get::<_, i64>("waiting") < MAX_WAITING_PER_PERSON
        }
        Err(_) => false,
    }
}

/// The reason in an accepted answer: none when blank, else text within
/// [`MAX_REASON_CHARS`] characters with no control or hidden character but a
/// line break or a tab. A Windows line break is a line break.
fn reason_of(content: &JsonMap<String, Json>) -> Result<Option<String>, String> {
    let reason = match content.get("reason") {
        None | Some(Json::Null) => return Ok(None),
        Some(Json::String(reason)) => reason.replace("\r\n", "\n"),
        Some(_) => return Err("The reason must be text.".to_string()),
    };
    let reason = reason.trim();
    if reason.is_empty() {
        return Ok(None);
    }
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err(format!(
            "The reason must be at most {MAX_REASON_CHARS} characters."
        ));
    }
    if reason.chars().any(|ch| {
        (ch.is_control() && ch != '\n' && ch != '\t')
            || donat_metadata::knowledge::is_hidden_format_character(ch)
    }) {
        return Err("The reason must be plain text.".to_string());
    }
    Ok(Some(reason.to_string()))
}

/// The question: what would be done, who decides, and room for a reason.
fn question(
    tool: &str,
    approval: &Approval,
    arguments: &JsonMap<String, Json>,
    problem: Option<&str>,
) -> Json {
    let mut shown = Json::Object(arguments.clone()).to_string();
    if shown.len() > MAX_SHOWN_ARGUMENTS {
        let mut end = MAX_SHOWN_ARGUMENTS;
        while !shown.is_char_boundary(end) {
            end -= 1;
        }
        shown.truncate(end);
        // Cut, and said so: the person is told which arguments there are, so
        // one the cut hid is at least named.
        let names: Vec<&str> = arguments.keys().map(String::as_str).collect();
        shown.push_str(&format!("… (cut; its arguments are {})", names.join(", ")));
    }
    let why = approval
        .condition
        .as_ref()
        .and_then(|condition| condition.description.as_deref())
        .map(|description| format!(", because {description}"))
        .unwrap_or_default();
    let message = format!(
        "{}Your agent asks to call {tool} with {shown}. It needs approval by {}{why}. Send it to them for a decision?",
        problem
            .map(|problem| format!("{problem} "))
            .unwrap_or_default(),
        approvers(&approval.by),
    );
    protocol::ask_form(
        APPROVAL_INPUT,
        &message,
        json!({
            "type": "object",
            "properties": {
                "reason": {
                    "type": "string",
                    "title": "Reason",
                    "description": "Why you ask, shown to whoever decides. Optional.",
                    "maxLength": MAX_REASON_CHARS
                }
            }
        }),
    )
}

/// The answer when the person declined: nothing was made and nothing waits.
/// Not an error — an agent told "error" retries.
fn not_sent(approval: &Approval) -> Json {
    json!({
        "content": [{
            "type": "text",
            "text": "This call was not made, and nothing was sent for approval: the user declined. Do not ask again unless the user asks you to."
        }],
        "structuredContent": {
            "approval": { "status": "not_sent", "by": approval.by }
        },
        "isError": false,
    })
}

/// Who a request is kept for, as the verified session says.
struct Requester<'a> {
    role: &'a str,
    subject: &'a str,
    tenant: &'a str,
    /// The session's row, connection and access key, when this engine
    /// issued the session.
    issued: Option<&'a crate::auth::session::Issued>,
}

/// What keeping a request came to.
enum Kept {
    /// The request waits: kept now, or the same call kept earlier.
    Waiting { id: Uuid, expires_at: String },
    /// The registry does not serve the caller's tenant.
    NotServed,
    /// The same call's request lapsed between the statements.
    Lapsed,
    /// The person already has [`MAX_WAITING_PER_PERSON`] calls waiting.
    Full,
}

/// The three statements of §6.3, in one transaction.
async fn keep_request(
    engine: &Engine,
    store: &ApprovalStore,
    requester: Requester<'_>,
    tool: &str,
    arguments: &JsonMap<String, Json>,
    session: &JsonMap<String, Json>,
    reason: Option<&str>,
) -> Result<Kept, String> {
    let Requester {
        role,
        subject,
        tenant,
        issued,
    } = requester;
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
    let engine_user_id = issued.map(|issued| issued.user_id.as_str());
    let engine_issued_at = issued.map(|issued| issued.issued_at);
    let engine_tenant = issued.and_then(|issued| issued.tenant.as_deref());
    // The connection or the access key the session is, when it is one: read
    // again at approval, as every live request reads it.
    let engine_grant_id = issued.and_then(|issued| issued.grant.as_deref());
    let engine_key_id = issued.and_then(|issued| issued.key.as_deref());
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
        &engine_user_id,
        &engine_issued_at,
        &engine_tenant,
        &engine_grant_id,
        &engine_key_id,
        &MAX_WAITING_PER_PERSON,
    ];
    if let Some(serving) = &store.serving {
        kept.push(serving);
    }
    kept.push(&reason);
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
                (true, None) if row.get::<_, i64>("waiting") >= MAX_WAITING_PER_PERSON => {
                    Kept::Full
                }
                (true, None) => Kept::Lapsed,
            }
        }
    };
    // The people who may decide it are told, in the transaction that keeps
    // it: a request that is not kept tells nobody, and one that waits already
    // was told when it was first kept.
    if let Kept::Waiting { id, .. } = &outcome {
        crate::notifications::approval_requested(engine, &*tx, *id, tool, role)
            .await
            .map_err(crate::mcp::supervision::database_error)?;
    }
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

    #[test]
    fn a_reason_is_plain_text_counted_in_characters() {
        let reason = |value: Json| reason_of(json!({ "reason": value }).as_object().unwrap());
        assert_eq!(reason(json!("  ")), Ok(None));
        assert_eq!(reason(Json::Null), Ok(None));
        assert_eq!(
            reason(json!("one\r\ntwo\tthree")),
            Ok(Some("one\ntwo\tthree".to_string()))
        );
        // Five hundred Cyrillic letters are a thousand bytes, and fit.
        assert!(reason(json!("ж".repeat(500))).unwrap().is_some());
        assert_eq!(
            reason(json!("ж".repeat(501))),
            Err("The reason must be at most 500 characters.".to_string())
        );
        assert_eq!(
            reason(json!("a\u{0007}b")),
            Err("The reason must be plain text.".to_string())
        );
        assert_eq!(
            reason(json!("a\u{202e}b")),
            Err("The reason must be plain text.".to_string())
        );
        assert_eq!(
            reason(json!(42)),
            Err("The reason must be text.".to_string())
        );
    }

    #[test]
    fn a_long_call_is_cut_and_its_arguments_named() {
        let approval = Approval {
            by: vec!["manager".to_string()],
            condition: None,
        };
        let arguments = json!({ "note": "x".repeat(700), "price": 420 });
        let asked = question("sell", &approval, arguments.as_object().unwrap(), None);
        let message = asked["inputRequests"]["approval"]["params"]["message"]
            .as_str()
            .unwrap();
        assert!(
            message.contains("… (cut; its arguments are note, price)"),
            "{message}"
        );
        assert_eq!(
            asked["inputRequests"]["approval"]["params"]["requestedSchema"]["properties"]["reason"]
                ["maxLength"],
            json!(500)
        );
    }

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
