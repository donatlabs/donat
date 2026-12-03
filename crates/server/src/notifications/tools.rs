//! The engine's notification tools (spec 023): what the panel calls, as the
//! person signed in.
//!
//! Engine tools exist only where metadata publishes them (ADR
//! api-surfaces/015). `notifications.yaml` publishes the three binding tools —
//! `notification_channels`, `connect_notification_channel`,
//! `disconnect_notification_channel` — to every role one of its rules could
//! reach, and `list_notification_deliveries` to the roles its `readers:`
//! names. A role it does not reach is told the tool does not exist, as for a
//! tool nobody published, and so is the role an unauthenticated request runs
//! as: a binding belongs to a person.
//!
//! Each tool is one fixed statement with every value a parameter. Whose a
//! binding is — person, role, tenant — is the verified session's, never an
//! argument; the tenant is read through the registry's serving gate in a
//! tenanted deployment. No tool ever returns an address.

use donat_metadata::notifications::{
    CONNECT_NOTIFICATION_CHANNEL, DISCONNECT_NOTIFICATION_CHANNEL, LIST_NOTIFICATION_DELIVERIES,
    NOTIFICATION_CHANNELS, NOTIFICATION_EVENTS,
};
use donat_schema::Session;
use serde_json::{Value as Json, json};
use tokio_postgres::types::ToSql;
use uuid::Uuid;

use super::NotificationStore;
use crate::mcp::{tool_arguments, tool_err, tool_ok};
use crate::state::{Engine, SharedState};

/// How many deliveries a page holds when it is not told.
const DEFAULT_LIMIT: i64 = 50;
/// The most deliveries one page holds.
const MAX_LIMIT: i64 = 100;
/// The statuses a delivery may be in, in the order a refusal names them.
const STATUSES: [&str; 4] = ["pending", "sent", "failed", "unknown"];
/// The events a delivery may be of: the four a rule names, and the
/// confirmation a chat is sent when it is connected.
const EVENTS: [&str; 5] = [
    NOTIFICATION_EVENTS[0],
    NOTIFICATION_EVENTS[1],
    NOTIFICATION_EVENTS[2],
    NOTIFICATION_EVENTS[3],
    "channel.connected",
];

fn annotations(title: &str, read_only: bool, destructive: bool) -> Json {
    json!({
        "title": title,
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": read_only,
        "openWorldHint": false
    })
}

fn channels_def() -> Json {
    json!({
        "name": NOTIFICATION_CHANNELS,
        "title": "List notification channels",
        "annotations": annotations("List notification channels", true, false),
        "description": "List the channels this deployment can tell you through - a call waiting for your decision, a decision on your call, a failed process, an unanswered question - and whether you connected each. Returns {\"channels\": [{\"name\", \"kind\", \"connected\", \"connected_at\"}]}. Connect one with connect_notification_channel.",
        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
    })
}

fn connect_def() -> Json {
    json!({
        "name": CONNECT_NOTIFICATION_CHANNEL,
        "title": "Connect a notification channel",
        "annotations": annotations("Connect a notification channel", false, false),
        "description": "Start connecting a channel for you: returns a one-time `code` and a `link` that opens the channel's bot with it. Open the link (or send `/start <code>` to the bot) within ten minutes, from the chat you want to be told in; the code works once. Messages carry a notice and a link to the panel, never the details. Returns {\"channel\", \"code\", \"link\", \"expires_at\"}.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "channel": { "type": "string", "description": "A channel's name, as notification_channels gives it." }
            },
            "required": ["channel"],
            "additionalProperties": false
        }
    })
}

fn disconnect_def() -> Json {
    json!({
        "name": DISCONNECT_NOTIFICATION_CHANNEL,
        "title": "Disconnect a notification channel",
        "annotations": annotations("Disconnect a notification channel", false, true),
        "description": "Stop being told through a channel: removes the chat you connected for your role, and what was still to be sent to it. Returns {\"channel\", \"disconnected\"}.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "channel": { "type": "string", "description": "A channel's name, as notification_channels gives it." }
            },
            "required": ["channel"],
            "additionalProperties": false
        }
    })
}

fn deliveries_def() -> Json {
    json!({
        "name": LIST_NOTIFICATION_DELIVERIES,
        "title": "List notification deliveries",
        "annotations": annotations("List notification deliveries", true, false),
        "description": "List the notifications this deployment owed people in your tenant, newest first: the event (`event`) and the item it is about (`item`), who it was for (`recipient_subject`, `recipient_role`), the channel, and how it went (`status`: pending, sent, failed - the provider refused, with its `provider_status` - or unknown - sent with no answer, never sent again). Never an address. Returns {\"deliveries\": [...], \"next\": ...}: while `next` is not null there may be more - call again with `after` set to it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "status": { "type": "string", "enum": STATUSES, "description": "Only deliveries in this status." },
                "event": { "type": "string", "enum": EVENTS, "description": "Only deliveries of this event." },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": "At most this many; 50 when left out." },
                "after": { "type": "string", "description": "The `next` a previous call returned." }
            },
            "additionalProperties": false
        }
    })
}

/// Whether `role` is not the one an unauthenticated request runs as.
fn somebody(state: &SharedState, role: &str) -> bool {
    state.unauthorized_role.as_deref() != Some(role)
}

/// The notification tools `role` is listed, in order.
pub(crate) fn tool_defs(state: &SharedState, engine: &Engine, role: &str) -> Vec<Json> {
    let Some(store) = &engine.notifications else {
        return Vec::new();
    };
    if !somebody(state, role) {
        return Vec::new();
    }
    let mut tools = Vec::new();
    if store.reaches(role) {
        tools.extend([channels_def(), connect_def(), disconnect_def()]);
    }
    if store.declared.reads(role) {
        tools.push(deliveries_def());
    }
    tools
}

/// Answer a call of one of the four tools, or nothing when `name` is not one
/// or not the caller's.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if !donat_metadata::notifications::is_notification_tool_name(name) {
        return None;
    }
    let engine = state.engine_snapshot().await;
    let store = engine.notifications.clone()?;
    let role = session.role.as_str();
    if !somebody(state, role) {
        return None;
    }
    let answer = match name {
        NOTIFICATION_CHANNELS if store.reaches(role) => {
            channels(&engine, &store, session, params).await
        }
        CONNECT_NOTIFICATION_CHANNEL if store.reaches(role) => {
            connect(&engine, &store, session, params).await
        }
        DISCONNECT_NOTIFICATION_CHANNEL if store.reaches(role) => {
            disconnect(&engine, &store, session, params).await
        }
        LIST_NOTIFICATION_DELIVERIES if store.declared.reads(role) => {
            deliveries(&engine, &store, session, params).await
        }
        _ => return None,
    };
    Some(match answer {
        Ok(result) => tool_ok(result),
        Err(message) => tool_err(message, None),
    })
}

/// Who asks: the person and the tenant claim of the verified session.
fn caller<'a>(
    engine: &Engine,
    store: &NotificationStore,
    session: &'a Session,
) -> Result<(&'a str, String), String> {
    let subject = store
        .subject_of(session)
        .ok_or("your session names no person, so there is nobody to connect")?;
    let tenant = match &engine.metadata.tenancy {
        Some(_) => crate::gql::session_tenant(engine, session)
            .ok_or("your session names no tenant, so there is nowhere to connect")?,
        None => String::new(),
    };
    Ok((subject, tenant))
}

fn channel_argument(store: &NotificationStore, args: &Json) -> Result<String, String> {
    let channel = args
        .get("channel")
        .and_then(Json::as_str)
        .ok_or("channel is required")?;
    store
        .declared
        .channel(channel)
        .map(|channel| channel.name.clone())
        .ok_or_else(|| format!("channel `{channel}` is not one of this deployment's"))
}

async fn client(
    engine: &Engine,
    store: &NotificationStore,
) -> Result<deadpool_postgres::Object, String> {
    store
        .pool(engine)?
        .get()
        .await
        .map_err(|error| {
            tracing::warn!(target: "donat::notifications", %error, "no connection for a notification tool");
            "the notifications could not be read just now; try again".to_string()
        })
}

fn database(error: tokio_postgres::Error) -> String {
    tracing::warn!(target: "donat::notifications", %error, "a notification statement failed");
    "the notifications could not be read or written just now; nothing was changed".to_string()
}

async fn channels(
    engine: &Engine,
    store: &NotificationStore,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    tool_arguments(params, &[])?;
    let (subject, tenant) = caller(engine, store, session)?;
    let client = client(engine, store).await?;
    let mut values: Vec<&(dyn ToSql + Sync)> = vec![&subject, &session.role, &tenant];
    if let Some(serving) = &store.serving {
        values.push(serving);
    }
    let rows = client
        .query(&store.statements.bound, &values)
        .await
        .map_err(database)?;
    let channels = store
        .declared
        .channels
        .iter()
        .map(|channel| {
            let bound = rows
                .iter()
                .find(|row| row.get::<_, String>("channel") == channel.name);
            let kind = engine
                .metadata
                .connectors
                .iter()
                .find(|instance| instance.name == channel.connector)
                .map(|instance| instance.module.clone())
                .unwrap_or_default();
            json!({
                "name": channel.name,
                "kind": kind,
                "connected": bound.is_some(),
                "connected_at": bound.map(|row| row.get::<_, String>("connected_at")),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({ "channels": channels }))
}

async fn connect(
    engine: &Engine,
    store: &NotificationStore,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let args = tool_arguments(params, &["channel"])?;
    let channel = channel_argument(store, &args)?;
    let (subject, tenant) = caller(engine, store, session)?;
    let Some(username) = store
        .declared
        .channel(&channel)
        .and_then(|channel| channel.bot_username.clone())
    else {
        return Err(format!("channel `{channel}` is not connected with a code"));
    };
    // 122 random bits, in the characters a Telegram deep link carries.
    let code = Uuid::new_v4().simple().to_string();
    let client = client(engine, store).await?;
    let mut values: Vec<&(dyn ToSql + Sync)> =
        vec![&code, &channel, &subject, &session.role, &tenant];
    if let Some(serving) = &store.serving {
        values.push(serving);
    }
    let row = client
        .query_opt(&store.statements.connect, &values)
        .await
        .map_err(database)?
        .ok_or("your tenant is not being served, so nothing was started")?;
    Ok(json!({
        "channel": channel,
        "code": code,
        "link": format!("https://t.me/{username}?start={code}"),
        "expires_at": row.get::<_, String>("expires_at"),
    }))
}

async fn disconnect(
    engine: &Engine,
    store: &NotificationStore,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let args = tool_arguments(params, &["channel"])?;
    let channel = channel_argument(store, &args)?;
    let (subject, tenant) = caller(engine, store, session)?;
    let client = client(engine, store).await?;
    let mut values: Vec<&(dyn ToSql + Sync)> = vec![&channel, &subject, &session.role, &tenant];
    if let Some(serving) = &store.serving {
        values.push(serving);
    }
    let removed = client
        .query(&store.statements.disconnect, &values)
        .await
        .map_err(database)?;
    Ok(json!({ "channel": channel, "disconnected": !removed.is_empty() }))
}

/// `next`: the time in microseconds and the id of the last row read.
fn cursor(created_us: i64, id: Uuid) -> String {
    format!("{created_us}.{id}")
}

fn parse_cursor(text: &str) -> Option<(i64, Uuid)> {
    let (micros, id) = text.split_once('.')?;
    Some((micros.parse().ok()?, Uuid::parse_str(id).ok()?))
}

fn one_of(args: &Json, key: &str, allowed: &[&str]) -> Result<Option<String>, String> {
    match args.get(key).filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(Json::String(value)) if allowed.contains(&value.as_str()) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be one of {}", allowed.join(", "))),
    }
}

async fn deliveries(
    engine: &Engine,
    store: &NotificationStore,
    session: &Session,
    params: &Json,
) -> Result<Json, String> {
    let args = tool_arguments(params, &["status", "event", "limit", "after"])?;
    let status = one_of(&args, "status", &STATUSES)?;
    let event = one_of(&args, "event", &EVENTS)?;
    let limit = match args.get("limit").filter(|value| !value.is_null()) {
        None => DEFAULT_LIMIT,
        Some(value) => value
            .as_i64()
            .filter(|limit| (1..=MAX_LIMIT).contains(limit))
            .ok_or(format!("limit must be from 1 to {MAX_LIMIT}"))?,
    };
    let (after_us, after_id) = match args.get("after").filter(|value| !value.is_null()) {
        None => (None, None),
        Some(value) => {
            let (micros, id) = value
                .as_str()
                .and_then(parse_cursor)
                .ok_or("after must be the `next` a previous call returned")?;
            (Some(micros), Some(id))
        }
    };
    let tenant = match &engine.metadata.tenancy {
        Some(_) => crate::gql::session_tenant(engine, session)
            .ok_or("your session names no tenant, so there is nothing to read")?,
        None => String::new(),
    };
    let client = client(engine, store).await?;
    let mut values: Vec<&(dyn ToSql + Sync)> =
        vec![&tenant, &status, &event, &limit, &after_us, &after_id];
    if let Some(serving) = &store.serving {
        values.push(serving);
    }
    let rows = client
        .query(&store.statements.deliveries, &values)
        .await
        .map_err(database)?;
    let next = (rows.len() as i64 == limit)
        .then(|| rows.last())
        .flatten()
        .map(|row| cursor(row.get("created_us"), row.get("id")));
    let deliveries = rows
        .iter()
        .map(|row| {
            json!({
                "id": row.get::<_, Uuid>("id").to_string(),
                "event": row.get::<_, String>("event"),
                "item": row.get::<_, String>("item"),
                "channel": row.get::<_, String>("channel"),
                "recipient_subject": row.get::<_, String>("recipient_subject"),
                "recipient_role": row.get::<_, String>("recipient_role"),
                "status": row.get::<_, String>("status"),
                "attempts": row.get::<_, i32>("attempts"),
                "provider_status": row.get::<_, Option<i32>>("provider_status"),
                "created_at": row.get::<_, String>("created_at"),
                "updated_at": row.get::<_, String>("updated_at"),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({ "deliveries": deliveries, "next": next }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_is_read_back_as_it_was_written() {
        let id = Uuid::parse_str("0b5e6a0e-3d0c-4b8e-9a51-2f0f6c1d7e42").expect("a uuid");
        assert_eq!(parse_cursor(&cursor(17, id)), Some((17, id)));
        assert_eq!(parse_cursor("x.y"), None);
    }
}
