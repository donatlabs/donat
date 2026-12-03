//! A person binds a chat: the verified webhook delivery of `/start <code>` to
//! a notification channel's bot (spec 023, "Who a message reaches").
//!
//! The code was shown to a signed-in person by `connect_notification_channel`
//! and kept as its hash with that session's person, role and tenant. Telegram
//! sends it back when the person opens `https://t.me/<bot>?start=<code>`; the
//! delivery was verified by the instance's secret before anything here reads
//! it. A code that is pending, unexpired and of one of this instance's
//! channels is used once, in one statement that binds the chat and owes the
//! person a confirmation. Nothing the chat says names a person or a role.
//!
//! Every `/start` delivery to a channel's instance is answered `200`, whether
//! it bound or not — Telegram would otherwise send it again — and says nothing
//! about why. Every other verified delivery keeps today's answer.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::Value as Json;

use crate::state::SharedState;

/// The longest code `/start` may carry: Telegram's deep-link parameter is "up
/// to 64 characters", of `A-Z`, `a-z`, `0-9`, `_` and `-`.
const MAX_CODE: usize = 64;

/// Use a pending code of one of `$2`'s channels, bind its session's person to
/// chat `$3`, and owe them `$4` as a confirmation — one statement. `$1` the
/// code.
pub(crate) const BIND_STATEMENT: &str = "\
with used as (
    update donat.notification_code c
       set used_at = now()
     where c.code_hash = sha256(convert_to($1::text, 'UTF8'))
       and c.channel = any($2::text[])
       and c.used_at is null and c.expires_at > now()
    returning c.code_hash, c.channel, c.subject, c.role, c.tenant
), bound as (
    insert into donat.notification_binding (channel, subject, role, tenant, address)
    select channel, subject, role, tenant, $3::text from used
    on conflict (channel, subject, role, tenant)
    do update set address = excluded.address, created_at = now()
    returning id, channel, subject, role, tenant
)
insert into donat.notification_delivery
       (event, item, channel, binding_id, recipient_subject, recipient_role, tenant, body, link)
select 'channel.connected', encode(u.code_hash, 'hex'), b.channel, b.id, b.subject, b.role,
       b.tenant, $4::text, null
  from bound b
  join used u on u.channel = b.channel
on conflict (event, item, binding_id) do nothing
returning binding_id";

/// What a delivery to a channel's bot is, as far as binding goes.
#[derive(Debug, PartialEq, Eq)]
enum Start<'a> {
    /// Not a `/start` message: the route answers as it always did.
    Other,
    /// A `/start` — bare, `/start@<bot>`, or with something that is not a
    /// code: acknowledged, and nothing is bound.
    NoCode,
    /// `/start <code>` (or `/start@<bot> <code>`) in chat `chat`.
    Code { code: &'a str, chat: i64 },
}

/// Read a Telegram update as a `/start`.
fn start_of(update: &Json) -> Start<'_> {
    let Some(text) = update
        .get("message")
        .and_then(|message| message.get("text"))
        .and_then(Json::as_str)
    else {
        return Start::Other;
    };
    let Some(rest) = text.strip_prefix("/start") else {
        return Start::Other;
    };
    // `/start@<bot>`: Telegram's spelling of a command meant for one bot.
    let rest = match rest.strip_prefix('@') {
        Some(addressed) => addressed
            .split_once(char::is_whitespace)
            .map_or("", |(_, after)| after),
        None if rest.is_empty() || rest.starts_with(char::is_whitespace) => rest,
        // `/startle` is not `/start`.
        None => return Start::Other,
    };
    let code = rest.trim();
    let chat = update
        .get("message")
        .and_then(|message| message.get("chat"))
        .and_then(|chat| chat.get("id"))
        .and_then(Json::as_i64);
    let valid = !code.is_empty()
        && code.len() <= MAX_CODE
        && code
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'));
    match chat {
        Some(chat) if valid => Start::Code { code, chat },
        _ => Start::NoCode,
    }
}

/// Answer a verified delivery to `instance` that is a `/start <code>` to a
/// notification channel's bot; nothing for any other delivery, which keeps
/// the route's own answer.
pub(crate) async fn receive(state: &SharedState, instance: &str, body: &[u8]) -> Option<Response> {
    let engine = state.engine_snapshot().await;
    let store = engine.notifications.clone()?;
    let channels = store
        .declared
        .channels
        .iter()
        .filter(|channel| channel.connector == instance)
        .map(|channel| channel.name.clone())
        .collect::<Vec<_>>();
    if channels.is_empty() {
        return None;
    }
    let update: Json = serde_json::from_slice(body).ok()?;
    let (code, chat) = match start_of(&update) {
        Start::Other => return None,
        // Acknowledged, so Telegram does not send it again; nothing to bind.
        Start::NoCode => return Some(StatusCode::OK.into_response()),
        Start::Code { code, chat } => (code, chat),
    };
    let confirmation = match super::link_base(state, &store) {
        Some(base) => format!("Connected to {base}. You will be told here what waits for you."),
        None => "Connected. You will be told here what waits for you.".to_string(),
    };
    let address = chat.to_string();
    let bound = match store.pool(&engine) {
        Ok(pool) => match pool.get().await {
            Ok(client) => client
                .query(BIND_STATEMENT, &[&code, &channels, &address, &confirmation])
                .await
                .map(|rows| rows.len())
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        },
        Err(error) => Err(error),
    };
    match bound {
        Ok(0) => {
            tracing::info!(target: "donat::notifications", instance, "a /start code bound nothing");
        }
        Ok(_) => {
            tracing::info!(target: "donat::notifications", instance, "a chat was bound");
        }
        // Not acknowledged: Telegram sends it again, and the code still
        // waits.
        Err(error) => {
            tracing::warn!(target: "donat::notifications", instance, %error, "a /start code could not be used");
            return Some(StatusCode::SERVICE_UNAVAILABLE.into_response());
        }
    }
    Some(StatusCode::OK.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_start_is_acknowledged_and_only_a_code_binds() {
        let update = |text: &str| json!({ "update_id": 1, "message": { "message_id": 1, "date": 1, "chat": { "id": -42 }, "text": text } });
        let code = |code| Start::Code { code, chat: -42 };
        assert_eq!(start_of(&update("/start abc_123-X")), code("abc_123-X"));
        assert_eq!(start_of(&update("/start@donat_bot abc")), code("abc"));
        assert_eq!(start_of(&update("/start")), Start::NoCode);
        assert_eq!(start_of(&update("/start ")), Start::NoCode);
        assert_eq!(start_of(&update("/start@donat_bot")), Start::NoCode);
        assert_eq!(start_of(&update("/start a b")), Start::NoCode);
        assert_eq!(
            start_of(&update(&format!("/start {}", "a".repeat(65)))),
            Start::NoCode
        );
        assert_eq!(start_of(&update("hello")), Start::Other);
        assert_eq!(start_of(&update("/startle")), Start::Other);
        assert_eq!(start_of(&json!({ "update_id": 1 })), Start::Other);
    }

    #[test]
    fn the_binding_statement() {
        insta::assert_snapshot!("notify_bind", BIND_STATEMENT);
    }
}
