//! What an agent stores: a question paired with the published tool call that
//! answered it.
//!
//! `context.store_query` in `mcp.yaml` names the roles whose agents may store,
//! and those roles are listed one more context tool, `store_query` — the only
//! one that writes. A pair is kept in `donat.stored_query`, a table the
//! engine's own migrations create and no role reads as a resource.
//!
//! A stored pair is untrusted: an agent wrote it, nobody reviewed it, and a
//! later call will hand it to a model. So nothing about it is taken on trust.
//!
//! - **Whose it is** comes from the verified session and from nowhere else:
//!   the role, the person (the session variable the declaration names) and
//!   the tenant (the variable `tenancy.yaml` declares). The tool has no
//!   argument that names any of them.
//! - **What it holds** is bounded and visible: one line of question, a
//!   ceiling on the encoded arguments and on the tags, and no control,
//!   bidirectional or invisible character — the rule a knowledge file is
//!   refused by, applied by the same functions.
//! - **What it calls** is proven before anything is written, by the proof a
//!   hand-written example passes at deploy time ([`super::examples`]): a tool
//!   published to the caller's role, with arguments that tool accepts from
//!   that role now.
//!
//! - **What it is for** is answering a question: only a call that reads can
//!   be stored. A tool that inserts, updates, deletes or runs an action is
//!   refused as a tool the role was not published, and writes nothing. Of the
//!   engine's own tools only `query_cube` can be stored — the one a worked
//!   example may name — by a role the `metrics:` section admits.
//!
//! The write is one statement. The same question from the same caller
//! addresses the same row, because the row's id is derived from the caller
//! and the question; the call a store replaces is kept once, superseded and
//! never served; an identical store keeps no copy; and whatever a store finds
//! beyond the caller's ceiling — the pairs stored longest ago — makes room,
//! taking the calls they had replaced with them.
//!
//! The read is one statement too, and it is the caller's own pairs and
//! nobody else's: `recall_queries` and `list_stored_queries`, for a role that
//! may store, are answered here, from the same three values of the session.
//! What was true when a pair was stored is not taken on trust when it is
//! read. A redeploy may have unpublished the tool or narrowed what the role
//! may read, so every pair is **proven again** for the reader before it is
//! served, and one that no longer proves is left out without a word — the
//! reader is not told of a call its role may no longer make. Nothing is
//! deleted for failing: a redeploy back serves the pair again.
//!
//! A pair expires `context.store_query.retention_days` (ninety unless it says)
//! days after it was last stored. No read waits for
//! that to be acted on — every statement leaves an expired pair out — and a
//! drainable sweep removes what expired, so that what a person asked does not
//! outlive its use. The sweep runs only where a role may store.
//!
//! This module also holds what only the engine can check about the
//! declaration: that the table is there, and that the role an unauthenticated
//! request runs as is not among the roles that store.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use donat_catalog::Catalog;
use donat_metadata::knowledge::{
    self, MAX_QUESTION_BYTES, STORE_QUERY_TOOL, STORE_TABLE_NAME, STORE_TABLE_SCHEMA,
    is_context_tool_name, stored_query_source,
};
use donat_metadata::{METRIC_TOOL_NAMES, Metadata, QUERY_CUBE};
use donat_schema::Session;
use serde_json::{Map as JsonMap, Value as Json, json};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;

use super::{RoleView, examples, tools};
use crate::mcp::tenant_gate::ServingGate;
use crate::mcp::{tool_arguments, tool_err};
use crate::state::{Engine, SharedState, SourceRuntime};

/// The table the engine's migrations create for stored pairs.
const STORE_SCHEMA: &str = STORE_TABLE_SCHEMA;
const STORE_TABLE: &str = STORE_TABLE_NAME;
/// The engine's table of the facts an agent remembers, beside the pairs.
const FACT_TABLE: &str = "agent_fact";

/// The most live pairs one caller holds. A store leaves the caller with no
/// more than this: what it finds beyond it, stored longest ago, is evicted.
const MAX_PAIRS_PER_CALLER: i64 = 200;
/// What a served pair's `path` starts with. There is no file behind it: it is
/// the pair's handle, stable for as long as the question is the caller's.
const PATH_PREFIX: &str = "stored_queries/";

/// Why a deployment that lets a role store cannot keep what is stored, when
/// it cannot: its store source has no `donat.stored_query`.
///
/// Asked when the engine compiles its state and by `donat validate`. A source
/// with no catalog here is one `validate` did not read — it introspects one
/// database — and is held to nothing; a serving engine reads every source.
pub(crate) fn store_problem(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
) -> Option<String> {
    let source = stored_query_source(metadata)?;
    let catalog = catalogs.get(source)?;
    // The facts an agent remembers (ADR api-surfaces/030) are kept beside
    // the pairs, by a later migration: a database migrated before it holds
    // the one table and not the other.
    [STORE_TABLE, FACT_TABLE]
        .into_iter()
        .find(|table| catalog.table(STORE_SCHEMA, table).is_none())
        .map(|table| format!(
            "context.store_query needs {STORE_SCHEMA}.{table} in source `{source}`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        ))
}

/// Why a deployment may not start with `unauthorized_role` as the role its
/// unauthenticated requests run as, when `context.store_query` hands that role
/// the write tool.
///
/// A stored pair is kept for a person and served back to that person. A
/// request nothing authenticated is nobody in particular, so what it stored
/// would be everybody's who arrives the same way.
pub fn unauthorized_store_role(
    metadata: &Metadata,
    unauthorized_role: Option<&str>,
) -> Option<String> {
    let role = unauthorized_role?;
    let store = metadata.mcp.context.as_ref()?.store_query.as_ref()?;
    crate::mcp::mcp_role_allowed(&store.permissions, &metadata.inherited_roles, role).then(|| {
        format!(
            "context.store_query is published to `{role}`, the role an unauthenticated request runs as; a stored query belongs to a person"
        )
    })
}

/// What a `store_query` call needs that was decided when the engine compiled
/// its state: who may store, how the person is named, where the pairs are
/// kept, and the one statement that keeps them.
#[derive(Debug)]
pub(crate) struct StoreConfig {
    /// The roles with a view that `context.store_query.permissions` admits.
    roles: BTreeSet<String>,
    /// The session variable that names the person, as a session spells it.
    subject: String,
    /// The Postgres source whose database holds `donat.stored_query`.
    source: String,
    /// The registry statuses a tenant is served in, in a tenanted deployment.
    /// They are the statement's last parameter; without tenancy it has none.
    serving: Option<Vec<String>>,
    statement: String,
    /// The one statement that reads a caller's pairs back.
    read_statement: String,
    /// The statements `remember_fact` and `recall_facts` are (ADR 030).
    pub(super) remember_fact_statement: String,
    pub(super) recall_facts_statement: String,
    /// How many days a pair is kept after it was last stored, and a fact
    /// after it was remembered: `context.store_query.retention_days`.
    pub(super) retention_days: i32,
}

impl StoreConfig {
    /// What the declaration compiles to, or nothing when the deployment lets
    /// nobody store — or when the store source's database was not read, as in
    /// a `donat validate` of another source, where no call is ever answered.
    ///
    /// A tenanted deployment whose registry cannot be read is refused in the
    /// planner's words for the same registry: without its key's type the
    /// serving gate cannot be written, and a store without the gate would be
    /// a write a suspended tenant can still make.
    pub(super) fn compile<'a>(
        metadata: &Metadata,
        catalogs: &HashMap<String, Catalog>,
        roles_with_a_view: impl Iterator<Item = &'a String>,
    ) -> Result<Option<Self>, String> {
        let Some(store) = metadata
            .mcp
            .context
            .as_ref()
            .and_then(|context| context.store_query.as_ref())
        else {
            return Ok(None);
        };
        let Some(source) = stored_query_source(metadata) else {
            return Ok(None);
        };
        let Some(catalog) = catalogs.get(source) else {
            return Ok(None);
        };
        let gate = metadata
            .tenancy
            .as_ref()
            .map(|tenancy| ServingGate::resolve(tenancy, catalog))
            .transpose()?;
        Ok(Some(Self {
            roles: roles_with_a_view
                .filter(|role| {
                    crate::mcp::mcp_role_allowed(
                        &store.permissions,
                        &metadata.inherited_roles,
                        role,
                    )
                })
                .cloned()
                .collect(),
            subject: store.subject.to_ascii_lowercase(),
            source: source.to_string(),
            serving: metadata
                .tenancy
                .as_ref()
                .map(|tenancy| tenancy.registry.status.serving.clone()),
            statement: store_statement(gate.as_ref()),
            read_statement: read_statement(gate.as_ref()),
            remember_fact_statement: super::facts::remember_statement(gate.as_ref()),
            recall_facts_statement: super::facts::recall_statement(gate.as_ref()),
            // `validate_context` holds it to 1..=3650 at load.
            retention_days: i32::try_from(store.retention_days).map_err(|_| {
                "context.store_query.retention_days must be from 1 to 3650".to_string()
            })?,
        }))
    }

    pub(super) fn admits(&self, role: &str) -> bool {
        self.roles.contains(role)
    }

    /// The statuses a tenant is served in, in a tenanted deployment: the
    /// last parameter of every statement that takes a tenant.
    pub(super) fn serving(&self) -> Option<&Vec<String>> {
        self.serving.as_ref()
    }

    #[cfg(test)]
    pub(super) fn source(&self) -> &str {
        &self.source
    }

    #[cfg(test)]
    pub(super) fn subject(&self) -> &str {
        &self.subject
    }

    #[cfg(test)]
    pub(super) fn serving_statuses(&self) -> Option<&[String]> {
        self.serving.as_deref()
    }

    #[cfg(test)]
    pub(super) fn statement(&self) -> &str {
        &self.statement
    }

    #[cfg(test)]
    pub(super) fn read_statement(&self) -> &str {
        &self.read_statement
    }
}

/// The one statement a store is.
///
/// Parameters: `$1` role, `$2` subject, `$3` the tenant claim, `$4` question,
/// `$5` tool, `$6` arguments, `$7` tags, `$8` the caller's ceiling, `$9` the
/// days to expiry and, with a serving gate, `$10` the statuses a tenant is
/// served in. Every value is a parameter.
///
/// What it does, in the order the data flows:
///
/// - `caller` is the tenant the pair is kept for: the registry's own spelling
///   of the claimed key while that tenant is being served — the gate every
///   tenanted write passes — and no row at all otherwise, so that nothing
///   below writes. Without tenancy it is `''`;
/// - `pair` is the id of the caller's pair for this question: SHA-256 over a
///   label, the role, the subject, the tenant and the question, each framed
///   by its length so that adjacent values cannot slide into each other, with
///   the first sixteen bytes shaped as a version 8 UUID. It is derived here,
///   from the tenant as the registry spells it, so that the same question
///   from the same caller is the same row however a token spells the tenant;
/// - `old` is that row, locked, so that two stores of one question take
///   turns;
/// - `history` keeps the call this one replaces as a superseded copy, unless
///   the two are identical: storing the same pair again keeps nothing;
/// - `written` updates the pair in place or inserts it. It reads `history`
///   first, on purpose: the row must be locked and copied before it is
///   changed, and a statement's parts otherwise run in no promised order;
/// - `pruned` removes the question's earlier superseded copies — one version
///   back and no more — and cannot see the copy `history` just made;
/// - `ranked` is every live pair of the caller beyond the ceiling, counting
///   this one: the caller's other pairs from the `ceiling`th most recently
///   stored on, as the statement saw the table when it began;
/// - `held` locks those pairs, and takes only the ones it can: a pair another
///   statement holds — being renewed, or being evicted by a store that ran at
///   the same moment — is passed over, never waited for, and a pair that was
///   stored again since this statement began is no longer the row `ranked`
///   saw, and is left where it is;
/// - `evicted` removes what `held` took, and `orphaned` the calls those pairs
///   had replaced, which nothing could serve again.
///
/// Evicting everything beyond the ceiling, not one pair, is what makes the
/// ceiling a bound: stores that run at the same moment each see the table
/// without the others' pairs and can together leave the caller over it, and
/// the next store — of any question — brings the caller back.
///
/// No row is touched by two parts: `written` has the pair's own id, `history`
/// a fresh one, `pruned` only this question's rows superseded before the
/// statement began, `evicted` live rows of other questions, and `orphaned`
/// the superseded rows of those.
fn store_statement(gate: Option<&ServingGate>) -> String {
    let caller = match gate {
        Some(gate) => gate.served_key(3, 10, "    "),
        None => "select $3::text as tenant".to_string(),
    };
    format!(
        "\
with caller as (
    {caller}
),
pair as (
    select c.tenant,
           encode(set_byte(set_byte(d.bytes, 6, (get_byte(d.bytes, 6) & 15) | 128),
                           8, (get_byte(d.bytes, 8) & 63) | 128), 'hex')::uuid as id
    from caller c,
         lateral (
             select substring(sha256(string_agg(
                        int4send(octet_length(v.bytes)) || v.bytes, ''::bytea order by v.n))
                    from 1 for 16) as bytes
             from (values (1, convert_to('{STORE_TABLE}', 'UTF8')),
                          (2, convert_to($1::text, 'UTF8')),
                          (3, convert_to($2::text, 'UTF8')),
                          (4, convert_to(c.tenant, 'UTF8')),
                          (5, convert_to($4::text, 'UTF8'))) v(n, bytes)
         ) d
),
old as (
    select q.tool, q.arguments, q.tags, q.created_at, q.stored_at, q.expires_at
    from donat.stored_query q, pair p
    where q.id = p.id
    for update of q
),
history as (
    insert into donat.stored_query
        (id, role, subject, tenant, question, tool, arguments, tags,
         created_at, stored_at, expires_at, superseded_at)
    select gen_random_uuid(), $1::text, $2::text, p.tenant, $4::text,
           o.tool, o.arguments, o.tags,
           o.created_at, o.stored_at, o.expires_at, now()
    from old o, pair p
    where (o.tool, o.arguments, o.tags)
          is distinct from ($5::text, $6::jsonb, $7::text[])
    returning id
),
written as (
    insert into donat.stored_query
        (id, role, subject, tenant, question, tool, arguments, tags,
         stored_at, expires_at)
    select p.id, $1::text, $2::text, p.tenant, $4::text,
           $5::text, $6::jsonb, $7::text[],
           now(), now() + make_interval(days => $9::int)
    from pair p
    where (select count(*) from history) >= 0
    on conflict (id) do update
        set tool = excluded.tool,
            arguments = excluded.arguments,
            tags = excluded.tags,
            stored_at = excluded.stored_at,
            expires_at = excluded.expires_at
    returning id
),
pruned as (
    delete from donat.stored_query q
    using pair p
    where q.role = $1::text and q.subject = $2::text and q.tenant = p.tenant
      and q.question = $4::text
      and q.superseded_at is not null
      and exists (select 1 from history)
),
ranked as (
    select q.id, q.stored_at
    from donat.stored_query q, pair p
    where q.role = $1::text and q.subject = $2::text and q.tenant = p.tenant
      and q.superseded_at is null and q.expires_at > now()
      and q.id <> p.id
    order by q.stored_at desc, q.id
    offset greatest($8::bigint - 1, 0)
),
held as (
    select q.id, q.question
    from donat.stored_query q, ranked r
    where q.id = r.id and q.stored_at = r.stored_at
    for update of q skip locked
),
evicted as (
    delete from donat.stored_query q
    using held h
    where q.id = h.id
    returning q.question
),
orphaned as (
    delete from donat.stored_query q
    using pair p
    where q.role = $1::text and q.subject = $2::text and q.tenant = p.tenant
      and q.superseded_at is not null
      and q.question <> $4::text
      and q.question in (select question from evicted)
)
select (select id from written) as id,
       exists (select 1 from caller) as serving"
    )
}

/// The one statement a read is: the pairs of one caller that are live, in
/// the order `list_stored_queries` gives them — the most recently stored
/// first.
///
/// Parameters: `$1` role, `$2` subject, `$3` the tenant claim, `$4` the most
/// pairs a caller holds and, with a serving gate, `$5` the statuses a tenant
/// is served in. Every value is a parameter.
///
/// A superseded copy and an expired pair are never read, whether or not the
/// sweep has reached them. With a serving gate the pairs are the ones kept
/// under the registry's spelling of the claimed key — what a store wrote —
/// and a tenant the registry is not serving has no such key and is read
/// nothing, as it is everywhere else.
fn read_statement(gate: Option<&ServingGate>) -> String {
    let tenant = match gate {
        Some(gate) => format!("(\n      {}\n  )", gate.served_key(3, 5, "      ")),
        None => "$3::text".to_string(),
    };
    format!(
        "\
select id, question, tool, arguments, tags
from donat.stored_query
where role = $1::text and subject = $2::text
  and tenant = {tenant}
  and superseded_at is null and expires_at > now()
order by stored_at desc, id
limit $4::bigint"
    )
}

/// The tags of a call: one string, split on commas, each part trimmed and the
/// empty ones dropped.
pub(super) fn split_tags(tags: &str) -> Vec<String> {
    tags.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect()
}

/// The definition of `store_query` as `tools/list` gives it to a role that may
/// store: after the five context tools that read, before the metric tools and
/// the published ones.
pub(crate) fn store_query_def(retention_days: u32) -> Json {
    json!({
        "name": STORE_QUERY_TOOL,
        "description": format!("Store a question you answered and the tool call that answered it, so that recall_queries and list_stored_queries return it to you next time. Store by default once a call answered a clear question and the user confirmed the answer, went on to a follow-up, or said nothing against it. Do not store when the call failed, the user said the answer is wrong, the call was exploratory with no question behind it, or the user asked you not to. `nl_query` is the user's original question, not a paraphrase. The call is checked as if you made it now and is refused if your role could not make it. Only a call that reads can be stored: a tool that inserts, updates, deletes or runs an action is refused. What you store is yours alone: no other person, role or tenant is shown it, and it expires {retention_days} days after you last stored it. Storing the same question again replaces the call paired with it. Returns {{\"path\": \"...\"}}."),
        "annotations": {
            "title": "Store Query",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "nl_query": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_QUESTION_BYTES,
                    "description": "The user's original question, in their own words. One line."
                },
                "tool": {
                    "type": "string",
                    "minLength": 1,
                    "description": "The tool you called to answer it: one of the tools listed for you here that only reads."
                },
                "arguments": {
                    "type": "object",
                    "description": "The arguments you called it with."
                },
                "tags": {
                    "type": "string",
                    "description": "Optional labels, separated by commas."
                }
            },
            "required": ["nl_query", "tool", "arguments"],
            "additionalProperties": false
        },
        "outputSchema": {
            "type": "object",
            "properties": { "path": { "type": "string" } },
            "required": ["path"],
            "additionalProperties": false
        }
    })
}

/// Whether `role` is listed, and may call, `store_query` in this engine.
///
/// The role an unauthenticated request runs as never is. The server refuses
/// to boot on a declaration that hands it the tool; this is the same rule
/// where a request is answered, for a host that builds its engine another
/// way.
pub(crate) fn stores(state: &SharedState, engine: &Engine, role: &str) -> bool {
    engine.mcp_context.may_store(role) && state.unauthorized_role.as_deref() != Some(role)
}

/// Answer a call to `store_query` — and, for a role whose agent may store, to
/// the two tools that read what was stored — or nothing when the call is
/// somebody else's to answer.
///
/// That is every other tool; every tool when the deployment lets nobody
/// store, in which case `store_query` is nobody's name and the call is an
/// unknown tool like any other; and the two read tools for a role that may
/// not store, which are answered as they were before anything could be
/// stored: from the deployment's own examples, without a statement.
///
/// A role the declaration does not admit is told by `store_query` what a
/// business tool hidden from it says: the role is looked at before the
/// arguments are.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    let reads = name == tools::RECALL_QUERIES || name == tools::LIST_STORED_QUERIES;
    if name != STORE_QUERY_TOOL && !reads {
        return None;
    }
    // A snapshot, not the lock: nothing below holds the engine while the
    // database is waited on, and a redeploy does not wait for a store.
    let engine = state.engine_snapshot().await;
    let store = engine.mcp_context.store()?;
    let answer = if reads {
        let role = session.role.as_str();
        let view = engine
            .mcp_context
            .view(role)
            .filter(|_| stores(state, &engine, role))?;
        read_answer(&engine, store, view, session, name, params).await
    } else {
        store_pair(state, &engine, store, session, params).await
    };
    Some(match answer {
        Ok(result) => tools::tool_result(result),
        Err(message) => tool_err(message, None),
    })
}

/// What a claim that is present and says nothing becomes in a session: a
/// token's `"sub": null` is carried as this text.
const NULL_CLAIM: &str = "null";

/// The person a request speaks for, when it says: the value of the session
/// variable the declaration names.
///
/// Nobody, when the variable is missing, empty, or the text a JSON `null`
/// claim is carried as. A session keeps every claim as text, so a token whose
/// subject is `null` would otherwise be the person called `null` — the same
/// person as every other such token, and one memory between them.
pub(super) fn subject_of<'a>(store: &StoreConfig, session: &'a Session) -> Option<&'a str> {
    session
        .var(&store.subject)
        .filter(|subject| !subject.is_empty() && *subject != NULL_CLAIM)
}

/// The tenant a request speaks for: the claim `tenancy.yaml` declares, read
/// by the one helper every other use reads it through, and `''` in a
/// deployment without tenancy — which no tenant can be, because an empty
/// claim is no claim. Nothing when the deployment is tenanted and the request
/// carries none.
pub(super) fn tenant_of(engine: &Engine, session: &Session) -> Option<String> {
    match &engine.metadata.tenancy {
        Some(_) => crate::gql::session_tenant(engine, session),
        None => Some(String::new()),
    }
}

/// Answer `recall_queries` or `list_stored_queries` for a role that may
/// store: the arguments first, in the words the tools always refused them
/// with, then the caller's pairs, then the one answer over both sources.
async fn read_answer(
    engine: &Engine,
    store: &StoreConfig,
    view: &RoleView,
    session: &Session,
    name: &str,
    params: &Json,
) -> Result<Json, String> {
    let examples = &engine.mcp_context.examples;
    if name == tools::RECALL_QUERIES {
        let asked = tools::Recall::parse(params)?;
        let stored = stored_pairs(engine, store, view, session).await?;
        return Ok(tools::recall_result(examples, view, &stored, &asked));
    }
    let asked = tools::Listing::parse(params)?;
    // A list narrowed to a source only a file has needs no statement.
    let stored = if asked.wants_stored() {
        stored_pairs(engine, store, view, session).await?
    } else {
        Vec::new()
    };
    Ok(asked.result(examples, view, &stored))
}

/// The caller's own pairs that may be served now, the most recently stored
/// first.
///
/// Whose they are is the session's word, as it was when they were stored:
/// the same role, the same person, the same tenant. A request that names no
/// person, or no tenant where the deployment has tenants, could have stored
/// nothing and is read nothing — it is answered from the deployment's own
/// examples, as a role that does not store is.
///
/// A failure to read is said, and is not an empty memory: an agent told that
/// nothing is stored would conclude there is nothing to recall.
async fn stored_pairs(
    engine: &Engine,
    store: &StoreConfig,
    view: &RoleView,
    session: &Session,
) -> Result<Vec<tools::StoredPair>, String> {
    let (Some(subject), Some(tenant)) = (subject_of(store, session), tenant_of(engine, session))
    else {
        return Ok(Vec::new());
    };
    let rows = read(engine, store, &view.role, subject, &tenant)
        .await
        .map_err(|error| {
            tracing::warn!(target: "donat::mcp", %error, "stored queries could not be read");
            "stored queries could not be read".to_string()
        })?;
    Ok(rows
        .into_iter()
        .filter(|row| serves(engine, view, row))
        .map(|row| {
            tools::StoredPair::new(
                format!("{PATH_PREFIX}{}", row.id),
                row.question,
                &row.tool,
                &row.arguments,
                &row.tags,
            )
        })
        .collect())
}

/// Whether a stored pair is a call the reader's role could make now: its
/// tool is published to the role and still only reads, and the proof it
/// passed when it was stored passes again. Asked on every read, of every row.
fn serves(engine: &Engine, view: &RoleView, row: &StoredRow) -> bool {
    serves_call(engine, view, &row.tool, &row.arguments)
}

/// [`serves`], asked of a call rather than of a row read back.
pub(super) fn serves_call(
    engine: &Engine,
    view: &RoleView,
    tool: &str,
    arguments: &JsonMap<String, Json>,
) -> bool {
    storable(engine, view, tool)
        && examples::prove_call(
            &engine.metadata,
            &engine.catalogs,
            tool,
            arguments,
            &view.role,
        )
        .is_empty()
}

/// Whether a call of `tool` is one the caller's role may keep: a tool it is
/// published that only reads. That is a business tool in its view whose
/// `readOnlyHint` is true, or `query_cube` — which only reads, and which a
/// worked example may name too — when the `metrics:` section admits the role.
/// Which cube the call may ask for is the proof's to say.
fn storable(engine: &Engine, view: &RoleView, tool: &str) -> bool {
    if tool == QUERY_CUBE {
        return crate::mcp::metrics::admits(&engine.metadata, &view.role);
    }
    view.tools.iter().any(|published| published == tool)
        && crate::mcp::published_tool_reads_only(&engine.metadata, tool)
}

/// One live row of `donat.stored_query`, as the read statement returns it.
struct StoredRow {
    id: Uuid,
    question: String,
    tool: String,
    arguments: JsonMap<String, Json>,
    tags: Vec<String>,
}

/// The pool of the store source.
pub(super) fn store_pool<'a>(
    engine: &'a Engine,
    store: &StoreConfig,
) -> Result<&'a deadpool_postgres::Pool, String> {
    match engine.runtimes.get(&store.source) {
        Some(SourceRuntime::Postgres { pool, .. }) => Ok(pool),
        _ => Err(format!("source `{}` has no Postgres pool", store.source)),
    }
}

/// What the database said, for the log: its code and message when it is the
/// database's own error.
pub(super) fn database_error(error: tokio_postgres::Error) -> String {
    // The engine could not finish what the call needed: a journalled call
    // that ends here is an error, not a refusal.
    crate::journal::note_failure();
    match error.as_db_error() {
        Some(database) => format!("{}: {}", database.code().code(), database.message()),
        None => error.to_string(),
    }
}

/// Run the read statement on the store source.
async fn read(
    engine: &Engine,
    store: &StoreConfig,
    role: &str,
    subject: &str,
    tenant: &str,
) -> Result<Vec<StoredRow>, String> {
    let client = store_pool(engine, store)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    let mut values: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&role, &subject, &tenant, &MAX_PAIRS_PER_CALLER];
    if let Some(serving) = &store.serving {
        values.push(serving);
    }
    let rows = client
        .query(store.read_statement.as_str(), &values)
        .await
        .map_err(database_error)?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            // The table holds objects only; a row that somehow is not one is
            // not a call anybody could make.
            let Json::Object(arguments) = row.get::<_, Json>("arguments") else {
                return None;
            };
            Some(StoredRow {
                id: row.get("id"),
                question: row.get("question"),
                tool: row.get("tool"),
                arguments,
                tags: row.get("tags"),
            })
        })
        .collect())
}

/// A pair as it will be kept, once everything about it has been checked.
struct Pair<'a> {
    question: &'a str,
    tool: &'a str,
    arguments: &'a JsonMap<String, Json>,
    tags: Vec<String>,
}

impl<'a> Pair<'a> {
    /// The pair `args` describe, when the caller's role could make that call
    /// now. Every refusal is a sentence for the caller; the checks run in a
    /// fixed order, and nothing has been written when one fails.
    fn check(engine: &Engine, view: &RoleView, args: &'a Json) -> Result<Self, String> {
        let question = knowledge::check_stored_question(
            args.get("nl_query").and_then(Json::as_str).unwrap_or(""),
        )?;

        let tool = args
            .get("tool")
            .and_then(Json::as_str)
            .filter(|tool| !tool.is_empty())
            .ok_or("tool must be a non-empty string")?;
        // Before the name is repeated to the caller in any refusal.
        knowledge::check_stored_tool(tool)?;
        if is_context_tool_name(tool) {
            return Err(format!(
                "tool `{tool}` is one of the engine's context tools; name a published business tool"
            ));
        }
        // Of the metric tools, only the one that computes answers a question
        // the way a business tool does: the two that describe cubes say what
        // the deployment declared, as the context tools do.
        if METRIC_TOOL_NAMES.contains(&tool) && tool != QUERY_CUBE {
            return Err(format!(
                "tool `{tool}` is one of the engine's metric tools; name a published business tool"
            ));
        }
        // One answer for a tool published to another role and for a tool
        // nobody published: this is not a way to ask which tools exist.
        //
        // And the same answer again for a tool the role does hold that does
        // more than read. A stored pair is the answer to a question: what is
        // recalled for "show my orders" must not be the call that deletes
        // them, and an agent can be talked into storing exactly that. A
        // person who writes an example may name such a tool; an agent that
        // stores one may not.
        if !storable(engine, view, tool) {
            return Err(format!(
                "tool `{tool}` is not published to role `{}`",
                view.role
            ));
        }

        let arguments = args
            .get("arguments")
            .and_then(Json::as_object)
            .ok_or("arguments must be an object")?;
        knowledge::check_stored_arguments(arguments)?;

        let tags = match args.get("tags").filter(|tags| !tags.is_null()) {
            None => Vec::new(),
            Some(tags) => split_tags(tags.as_str().ok_or("tags must be a string")?),
        };
        knowledge::check_stored_tags(&tags)?;

        // The proof a hand-written example passes when it is deployed, for
        // the one role that is calling.
        let refused = examples::prove_call(
            &engine.metadata,
            &engine.catalogs,
            tool,
            arguments,
            &view.role,
        );
        if !refused.is_empty() {
            return Err(refused.join("; "));
        }
        Ok(Self {
            question,
            tool,
            arguments,
            tags,
        })
    }
}

/// Check a call and keep its pair: the result object, or the caller's refusal.
async fn store_pair(
    state: &SharedState,
    engine: &Engine,
    store: &StoreConfig,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let role = session.role.as_str();
    let view = engine
        .mcp_context
        .view(role)
        .filter(|_| stores(state, engine, role))
        .ok_or("tool is not available for this role")?;
    let args = tool_arguments(params, &["nl_query", "tool", "arguments", "tags"])?;
    let pair = Pair::check(engine, view, &args)?;

    // Whose it is: the session's word, and nothing the call said.
    let subject = subject_of(store, session).ok_or_else(|| {
        format!(
            "store_query needs to know who is storing: the request carries no {}",
            store.subject
        )
    })?;
    // The planner's sentence for the same request: one refusal for a
    // tenanted deployment asked by nobody's tenant.
    let tenant = tenant_of(engine, session).ok_or_else(|| {
        format!(
            "this deployment is tenanted and the request carries no {}. A tenant is read from a verified token and from nothing else.",
            engine
                .metadata
                .tenancy
                .as_ref()
                .map(|tenancy| tenancy.variable_key())
                .unwrap_or_default()
        )
    })?;

    let outcome = write(engine, store, role, subject, &tenant, &pair)
        .await
        .map_err(|error| {
            // What the database said is the operator's to read, not the
            // caller's: it may name a table, a type or a value.
            tracing::warn!(target: "donat::mcp", %error, "a stored query could not be written");
            "the query could not be stored".to_string()
        })?;
    match outcome {
        Outcome::Stored(id) => Ok(json!({ "path": format!("{PATH_PREFIX}{id}") })),
        Outcome::NotServed => {
            Err("nothing was stored: your tenant is not being served".to_string())
        }
    }
}

enum Outcome {
    /// The id of the pair: the same for the same caller and question.
    Stored(Uuid),
    /// The registry does not hold the caller's tenant in a serving status.
    NotServed,
}

/// Run the store statement on the store source.
async fn write(
    engine: &Engine,
    store: &StoreConfig,
    role: &str,
    subject: &str,
    tenant: &str,
    pair: &Pair<'_>,
) -> Result<Outcome, String> {
    let client = store_pool(engine, store)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    let arguments = Json::Object(pair.arguments.clone());
    let mut values: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![
        &role,
        &subject,
        &tenant,
        &pair.question,
        &pair.tool,
        &arguments,
        &pair.tags,
        &MAX_PAIRS_PER_CALLER,
        &store.retention_days,
    ];
    if let Some(serving) = &store.serving {
        values.push(serving);
    }
    let row = client
        .query_one(store.statement.as_str(), &values)
        .await
        .map_err(database_error)?;
    let stored: Option<Uuid> = row.get("id");
    let serving: bool = row.get("serving");
    match (stored, serving) {
        (Some(id), _) => Ok(Outcome::Stored(id)),
        (None, false) => Ok(Outcome::NotServed),
        (None, true) => Err("the store statement wrote no row".to_string()),
    }
}

// ------------------------------------------------------------------ expiry

/// How often the sweep runs unless the deployment says otherwise.
const SWEEP_INTERVAL: Duration = Duration::from_secs(3_600);
/// The environment variable that says otherwise, in seconds: a test needs to
/// watch a pass finish.
const SWEEP_INTERVAL_VARIABLE: &str = "DONAT_STORED_QUERY_SWEEP_SECONDS";
/// How many rows one statement of a pass removes. A batch shorter than this
/// is the end of the pass.
const SWEEP_BATCH: i64 = 1_000;

/// One batch of a pass: `$1` is the most rows it removes.
///
/// What goes is what no read serves and nothing will serve again:
///
/// - a row that expired, live or superseded;
/// - a superseded call whose pair is gone — evicted at the ceiling, or
///   forgotten — and so has nothing left to be the earlier version of;
/// - a superseded call that is not the latest of its question: one version
///   back is kept and no more, and two stores of one question that ran at
///   the same moment can each have kept one.
///
/// Rows another transaction holds are skipped, not waited for, so several
/// replicas sweep one table without queueing behind each other.
const SWEEP_STATEMENT: &str = "\
delete from donat.stored_query
where id in (
    select s.id
    from donat.stored_query s
    where s.expires_at <= now()
       or (s.superseded_at is not null
           and (not exists (
                    select 1 from donat.stored_query live
                    where live.role = s.role and live.subject = s.subject
                      and live.tenant = s.tenant and live.question = s.question
                      and live.superseded_at is null)
                or exists (
                    select 1 from donat.stored_query later
                    where later.role = s.role and later.subject = s.subject
                      and later.tenant = s.tenant and later.question = s.question
                      and later.superseded_at is not null
                      and (later.superseded_at, later.id) > (s.superseded_at, s.id))))
    order by s.expires_at
    limit $1::bigint
    for update of s skip locked)";

/// How long the sweep waits between passes: an hour, or what the environment
/// names in seconds — at least one.
pub(super) fn sweep_interval(raw: Option<&str>) -> Duration {
    raw.and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|seconds| Duration::from_secs(seconds.max(1)))
        .unwrap_or(SWEEP_INTERVAL)
}

/// Start the sweep, or nothing when the deployment lets nobody store: there
/// is no table to sweep that it promised to keep. What an earlier deployment
/// stored in that database is the operator's to remove, with `donat memory
/// forget --expired`.
pub async fn spawn(state: SharedState, shutdown: CancellationToken, tasks: &TaskTracker) {
    if state.engine_snapshot().await.mcp_context.store().is_none() {
        return;
    }
    tasks.spawn(async move { run(state, shutdown).await });
}

async fn run(state: SharedState, shutdown: CancellationToken) {
    let interval = sweep_interval(std::env::var(SWEEP_INTERVAL_VARIABLE).ok().as_deref());
    tracing::info!(
        target: "donat::mcp",
        interval_seconds = interval.as_secs(),
        "stored query sweep started"
    );
    loop {
        match sweep(&state, &shutdown).await {
            Ok(0) => {}
            Ok(removed) => {
                tracing::info!(target: "donat::mcp", removed, "stored queries swept");
            }
            Err(error) => {
                tracing::warn!(target: "donat::mcp", %error, "the stored query sweep failed");
            }
        }
        // A row a pass did not reach is still left out of every read, and
        // the next start sweeps it. Nothing is lost by stopping here.
        if !crate::shutdown::idle(interval, &shutdown).await {
            tracing::info!(target: "donat::mcp", "stored query sweep stopped");
            return;
        }
    }
}

/// Remove, on `client`, everything the sweep removes — what expired, and
/// the superseded calls nothing can serve — in batches until one is short or
/// `stop` says to. Returns how many rows went.
///
/// The engine's sweep is this on a timer. `donat memory forget --expired` is
/// this once, for a database no engine sweeps: a deployment that no longer
/// lets any role store runs no sweep, and what was stored there would
/// otherwise outlive its expiry for good.
pub(crate) async fn remove_expired(
    client: &impl tokio_postgres::GenericClient,
    stop: impl Fn() -> bool,
) -> Result<u64, tokio_postgres::Error> {
    let mut removed = 0;
    while !stop() {
        let batch = client.execute(SWEEP_STATEMENT, &[&SWEEP_BATCH]).await?;
        removed += batch;
        if batch < SWEEP_BATCH.unsigned_abs() {
            break;
        }
    }
    Ok(removed)
}

/// Remove, on `client`, the facts that expired, history included (ADR
/// api-surfaces/030), as [`remove_expired`] does pairs. A database the facts'
/// migration has not reached has none: `donat memory forget --expired` may be
/// run on one, where no boot check ever asked for the table.
pub(crate) async fn remove_expired_facts(
    client: &impl tokio_postgres::GenericClient,
    stop: impl Fn() -> bool,
) -> Result<u64, tokio_postgres::Error> {
    let present: bool = client
        .query_one("select to_regclass('donat.agent_fact') is not null", &[])
        .await?
        .get(0);
    let mut removed = 0;
    while present && !stop() {
        let batch = client
            .execute(SWEEP_FACTS_STATEMENT, &[&SWEEP_BATCH])
            .await?;
        removed += batch;
        if batch < SWEEP_BATCH.unsigned_abs() {
            break;
        }
    }
    Ok(removed)
}

const SWEEP_FACTS_STATEMENT: &str = "\
delete from donat.agent_fact
where id in (
    select f.id from donat.agent_fact f
    where f.expires_at <= now()
    limit $1
)";

/// Bring forward every expiry later than `days` after the row was written:
/// a stored pair from when it was last stored, a fact from when it was
/// remembered. Rows that then expired are what the sweep removes next.
pub(crate) async fn shorten_to(
    client: &impl tokio_postgres::GenericClient,
    days: i32,
) -> Result<u64, tokio_postgres::Error> {
    let pairs = client
        .execute(
            "update donat.stored_query \
             set expires_at = stored_at + make_interval(days => $1::int) \
             where expires_at > stored_at + make_interval(days => $1::int)",
            &[&days],
        )
        .await?;
    let present: bool = client
        .query_one("select to_regclass('donat.agent_fact') is not null", &[])
        .await?
        .get(0);
    let facts = if present {
        client
            .execute(
                "update donat.agent_fact \
                 set expires_at = valid_at + make_interval(days => $1::int) \
                 where expires_at > valid_at + make_interval(days => $1::int)",
                &[&days],
            )
            .await?
    } else {
        0
    };
    Ok(pairs + facts)
}

/// One pass: batches until one is short, or until the deployment is
/// stopping. Returns how many rows it removed.
async fn sweep(state: &SharedState, shutdown: &CancellationToken) -> Result<u64, String> {
    // The engine as it is now: a redeploy may have moved the store, or
    // taken it away.
    let engine = state.engine_snapshot().await;
    let Some(store) = engine.mcp_context.store() else {
        return Ok(0);
    };
    let client = store_pool(&engine, store)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    // A deployment that shortened `retention_days` keeps no memory longer
    // than it now says: what was written under the longer period expires as
    // if written under this one. A longer period lengthens only what is
    // written from now on.
    shorten_to(&**client, store.retention_days)
        .await
        .map_err(database_error)?;
    let pairs = remove_expired(&**client, || shutdown.is_cancelled())
        .await
        .map_err(database_error)?;
    let facts = remove_expired_facts(&**client, || shutdown.is_cancelled())
        .await
        .map_err(database_error)?;
    Ok(pairs + facts)
}
