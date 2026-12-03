//! Facts an agent remembers for the person it works for (ADR
//! api-surfaces/030).
//!
//! A fact is about something (`about`: "customer 42") and on a topic
//! (`topic`: "payment"), in one sentence (`fact`: "pays by bank transfer").
//! `remember_fact` keeps it for the caller alone — the role, person and
//! tenant of the verified session, never an argument — and closes the fact
//! it replaces: the older fact on the same topic about the same thing gets an
//! end (`invalid_at`), so `recall_facts` answers what is true now. The model
//! of facts with a period of validity, where a newer fact on the same edge
//! closes the older, follows a documented behaviour reference (register entry
//! `GRAPHITI-DOCS`; no code taken); no model runs inside the engine: the
//! client's agent states the fact.
//!
//! A fact is a second kind of the same memory as a stored query: kept for the
//! roles `context.store_query` admits, in its source, for the same
//! `retention_days`, swept by the same loop.

use donat_schema::Session;
use serde_json::{Value as Json, json};

use super::memory::{self, StoreConfig};
use super::tools;
use crate::mcp::tenant_gate::ServingGate;
use crate::mcp::{tool_arguments, tool_err};
use crate::state::{Engine, SharedState};

pub(crate) const REMEMBER_FACT: &str = "remember_fact";
pub(crate) const RECALL_FACTS: &str = "recall_facts";

const MAX_ABOUT_BYTES: usize = 128;
const MAX_TOPIC_BYTES: usize = 64;
const MAX_FACT_BYTES: usize = 1024;
const DEFAULT_RECALL: i64 = 20;
const MAX_RECALL: i64 = 100;

/// The two tool definitions, for a role whose agent may store.
pub(crate) fn tool_defs(retention_days: u32) -> Vec<Json> {
    let annotations = |title: &str, read_only: bool| {
        json!({ "title": title, "readOnlyHint": read_only, "destructiveHint": false,
                "idempotentHint": read_only, "openWorldHint": false })
    };
    vec![
        json!({
            "name": REMEMBER_FACT,
            "title": "Remember a fact",
            "annotations": annotations("Remember a fact", false),
            "description": format!("Remember one fact the user told you or confirmed, so that recall_facts returns it to you next time: what it is about (\"customer 42\"), its topic (\"payment\") and the fact in one sentence (\"pays by bank transfer\"). A newer fact on the same topic about the same thing replaces the older one, which is kept as history. Remember only what the user said or confirmed, never a guess. Spell `about` as recall_facts showed it, so the newer fact replaces the older. What you remember is yours alone: no other person, role or tenant is shown it, and it expires {retention_days} days after you remembered it."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "about": { "type": "string", "maxLength": MAX_ABOUT_BYTES, "description": "What the fact is about: \"customer 42\", \"the Berlin warehouse\"." },
                    "topic": { "type": "string", "maxLength": MAX_TOPIC_BYTES, "description": "One word or two for what the fact concerns: \"payment\", \"contact\"." },
                    "fact": { "type": "string", "maxLength": MAX_FACT_BYTES, "description": "The fact, in one sentence." }
                },
                "required": ["about", "topic", "fact"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": RECALL_FACTS,
            "title": "Recall facts",
            "annotations": annotations("Recall facts", true),
            "description": "Recall the facts you remembered that are still true, newest first: all of them, or those about one thing. Use before answering about a customer, a supplier or a place you have worked on before. Returns {\"facts\": [{\"about\", \"topic\", \"fact\", \"since\"}]}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "about": { "type": "string", "maxLength": MAX_ABOUT_BYTES, "description": "Only facts about this, as it was remembered." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_RECALL }
                },
                "additionalProperties": false
            }
        }),
    ]
}

/// The tenant the statement keeps a fact for: the registry's spelling of the
/// claimed key while that tenant is served, and no row at all otherwise.
fn caller(gate: Option<&ServingGate>, tenant: u8, statuses: u8) -> String {
    match gate {
        Some(gate) => gate.served_key(tenant, statuses, "    "),
        None => format!("select ${tenant}::text as tenant"),
    }
}

/// `$1` role, `$2` subject, `$3` the tenant claim, `$4` about, `$5` topic,
/// `$6` fact, `$7` days to expiry and, with a serving gate, `$8` the statuses
/// a tenant is served in. The fact it replaces is closed in the same
/// statement, before the new one takes the one live place.
pub(super) fn remember_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with caller as (
    {caller}
),
closed as (
    update donat.agent_fact f
       set invalid_at = now()
      from caller c
     where f.role = $1 and f.subject = $2 and f.tenant = c.tenant
       and f.about = $4 and f.topic = $5 and f.invalid_at is null
    returning f.id
)
insert into donat.agent_fact (id, role, subject, tenant, about, topic, fact, valid_at, expires_at)
select gen_random_uuid(), $1, $2, c.tenant, $4, $5, $6, now(),
       now() + make_interval(days => $7::int)
from caller c
where (select count(*) from closed) >= 0
returning id::text, (select count(*) from closed)::int as replaced",
        caller = caller(gate, 3, 8)
    )
}

/// `$1` role, `$2` subject, `$3` the tenant claim, `$4` about or null, `$5`
/// the limit and, with a serving gate, `$6` the statuses.
pub(super) fn recall_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with caller as (
    {caller}
)
select f.about, f.topic, f.fact,
       to_char(f.valid_at at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') as since
from donat.agent_fact f, caller c
where f.role = $1 and f.subject = $2 and f.tenant = c.tenant
  and f.invalid_at is null and f.expires_at > now()
  and ($4::text is null or f.about = $4::text)
order by f.valid_at desc, f.id
limit $5",
        caller = caller(gate, 3, 6)
    )
}

/// The index that keeps one live fact per topic.
const LIVE_INDEX: &str = "agent_fact_live_idx";

fn is_live_conflict(error: &tokio_postgres::Error) -> bool {
    error.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION)
        && error
            .as_db_error()
            .and_then(|database| database.constraint())
            == Some(LIVE_INDEX)
}

/// What the caller is told when the database fails: a sentence. What the
/// database said is the operator's to read — it may name a table, a type or
/// a value — and goes to the log.
fn failed(error: tokio_postgres::Error, sentence: &str) -> String {
    let detail = memory::database_error(error);
    tracing::warn!(target: "donat::mcp", error = %detail, "{sentence}");
    sentence.to_string()
}

/// One text argument: present, one line, visible, within `max` bytes.
fn text_arg<'a>(args: &'a Json, name: &str, max: usize) -> Result<&'a str, String> {
    let Some(value) = args.get(name).and_then(Json::as_str).map(str::trim) else {
        return Err(format!("missing required argument '{name}'"));
    };
    if value.is_empty() {
        return Err(format!("'{name}' must not be empty"));
    }
    if value.len() > max {
        return Err(format!("'{name}' must be at most {max} bytes"));
    }
    if value
        .chars()
        .any(|ch| ch.is_control() || donat_metadata::knowledge::is_hidden_format_character(ch))
    {
        return Err(format!("'{name}' must be one line of visible text"));
    }
    Ok(value)
}

/// Answer `remember_fact` or `recall_facts`, when `name` is one of them.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if name != REMEMBER_FACT && name != RECALL_FACTS {
        return None;
    }
    let engine = state.engine_snapshot().await;
    let store = engine.mcp_context.store()?;
    if !memory::stores(state, &engine, &session.role) {
        return Some(tool_err("tool is not available for this role", None));
    }
    let answer = if name == REMEMBER_FACT {
        remember(&engine, store, session, params).await
    } else {
        recall(&engine, store, session, params).await
    };
    Some(match answer {
        Ok(result) => tools::tool_result(result),
        Err(message) => tool_err(message, None),
    })
}

/// Who and where the statement runs for: the person, the tenant claim.
fn caller_of(
    engine: &Engine,
    store: &StoreConfig,
    session: &Session,
) -> Result<(String, String), String> {
    let subject = memory::subject_of(store, session)
        .ok_or("your session names no person, so there is nobody to remember this for")?;
    let tenant = memory::tenant_of(engine, session)
        .ok_or("your session names no tenant, so there is nowhere to keep this")?;
    Ok((subject.to_string(), tenant))
}

async fn remember(
    engine: &Engine,
    store: &StoreConfig,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let args = tool_arguments(params, &["about", "topic", "fact"])?;
    let about = text_arg(&args, "about", MAX_ABOUT_BYTES)?;
    let topic = text_arg(&args, "topic", MAX_TOPIC_BYTES)?.to_lowercase();
    let fact = text_arg(&args, "fact", MAX_FACT_BYTES)?;
    let (subject, tenant) = caller_of(engine, store, session)?;
    let mut client = memory::store_pool(engine, store)?
        .get()
        .await
        .map_err(|error| format!("the memory's database could not be reached: {error}"))?;
    let days = store.retention_days;
    // The one topic about the one thing, for the one person: what the lock
    // below serializes.
    let key = [session.role.as_str(), &subject, &tenant, about, &topic].join("\u{1f}");
    let mut values: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = vec![
        &session.role,
        &subject,
        &tenant,
        &about,
        &topic,
        &fact,
        &days,
    ];
    let statuses;
    if let Some(serving) = store.serving() {
        statuses = serving.clone();
        values.push(&statuses);
    }
    // Calls on the same topic at once take turns: each waits on the lock,
    // and its statement then starts after the one before committed, so it
    // sees that one's fact and closes it — the later fact wins. Without the
    // lock the later statement's snapshot predates the earlier's new row and
    // meets it in the index of live ones. A tenant claimed in two spellings
    // takes two locks; that rare meeting is asked again.
    let mut attempts = 0;
    let rows = loop {
        match remember_once(&mut client, &key, &store.remember_fact_statement, &values).await {
            Ok(rows) => break rows,
            Err(error) if attempts < 2 && is_live_conflict(&error) => attempts += 1,
            Err(error) => {
                return Err(failed(
                    error,
                    "the fact could not be remembered. Nothing was changed.",
                ));
            }
        }
    };
    let Some(row) = rows.first() else {
        return Err("your tenant is not being served, so nothing was remembered".to_string());
    };
    let replaced: i32 = row.get(1);
    Ok(json!({ "remembered": true, "replaced": replaced > 0 }))
}

/// One attempt: the topic's lock, then the statement, in one transaction.
async fn remember_once(
    client: &mut deadpool_postgres::Object,
    key: &str,
    statement: &str,
    values: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> Result<Vec<tokio_postgres::Row>, tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute(
        "select pg_advisory_xact_lock(hashtextextended($1::text, 0))",
        &[&key],
    )
    .await?;
    let rows = tx.query(statement, values).await?;
    tx.commit().await?;
    Ok(rows)
}

async fn recall(
    engine: &Engine,
    store: &StoreConfig,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let args = tool_arguments(params, &["about", "limit"])?;
    let about = match args.get("about") {
        None | Some(Json::Null) => None,
        Some(_) => Some(text_arg(&args, "about", MAX_ABOUT_BYTES)?.to_string()),
    };
    let limit = match args.get("limit") {
        None | Some(Json::Null) => DEFAULT_RECALL,
        Some(value) => value
            .as_i64()
            .filter(|limit| (1..=MAX_RECALL).contains(limit))
            .ok_or_else(|| format!("'limit' must be an integer from 1 to {MAX_RECALL}"))?,
    };
    let (subject, tenant) = caller_of(engine, store, session)?;
    let client = memory::store_pool(engine, store)?
        .get()
        .await
        .map_err(|error| format!("the memory's database could not be reached: {error}"))?;
    let mut values: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&session.role, &subject, &tenant, &about, &limit];
    let statuses;
    if let Some(serving) = store.serving() {
        statuses = serving.clone();
        values.push(&statuses);
    }
    let rows = client
        .query(&store.recall_facts_statement, &values)
        .await
        .map_err(|error| failed(error, "your facts could not be read."))?;
    let facts: Vec<Json> = rows
        .iter()
        .map(|row| {
            json!({
                "about": row.get::<_, String>(0),
                "topic": row.get::<_, String>(1),
                "fact": row.get::<_, String>(2),
                "since": row.get::<_, String>(3),
            })
        })
        .collect();
    Ok(json!({ "facts": facts }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_argument_is_one_visible_line_within_its_bound() {
        let args =
            json!({ "about": "customer 42", "bad": "a\nb", "hidden": "a\u{202e}b", "empty": "  " });
        assert_eq!(text_arg(&args, "about", 128).unwrap(), "customer 42");
        assert!(
            text_arg(&args, "bad", 128)
                .unwrap_err()
                .contains("one line")
        );
        assert!(
            text_arg(&args, "hidden", 128)
                .unwrap_err()
                .contains("one line")
        );
        assert!(
            text_arg(&args, "empty", 128)
                .unwrap_err()
                .contains("must not be empty")
        );
        assert!(
            text_arg(&args, "missing", 128)
                .unwrap_err()
                .contains("missing required")
        );
        assert!(
            text_arg(&json!({ "about": "x".repeat(200) }), "about", 128)
                .unwrap_err()
                .contains("at most 128")
        );
    }

    #[test]
    fn the_statements_close_the_older_fact_and_read_only_live_ones() {
        let remember = remember_statement(None);
        assert!(remember.contains("set invalid_at = now()"));
        assert!(remember.contains("f.about = $4 and f.topic = $5 and f.invalid_at is null"));
        let recall = recall_statement(None);
        assert!(recall.contains("f.invalid_at is null and f.expires_at > now()"));
        assert!(recall.contains("limit $5"));
    }
}
