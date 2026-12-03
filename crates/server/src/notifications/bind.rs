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

/// The code of a `/start <code>` message, when the delivery is one.
fn start_code(update: &Json) -> Option<(&str, i64)> {
    let message = update.get("message")?;
    let text = message.get("text")?.as_str()?;
    let chat = message.get("chat")?.get("id")?.as_i64()?;
    let code = text.strip_prefix("/start ")?.trim();
    let valid = !code.is_empty()
        && code.len() <= MAX_CODE
        && code
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'));
    valid.then_some((code, chat))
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
    let (code, chat) = start_code(&update)?;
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
    fn only_a_start_message_with_a_code_binds() {
        let update = |text: &str| json!({ "update_id": 1, "message": { "message_id": 1, "date": 1, "chat": { "id": -42 }, "text": text } });
        assert_eq!(
            start_code(&update("/start abc_123-X")),
            Some(("abc_123-X", -42))
        );
        assert_eq!(start_code(&update("/start")), None);
        assert_eq!(start_code(&update("/start ")), None);
        assert_eq!(start_code(&update("hello")), None);
        assert_eq!(start_code(&update("/start a b")), None);
        assert_eq!(
            start_code(&update(&format!("/start {}", "a".repeat(65)))),
            None
        );
        assert_eq!(start_code(&json!({ "update_id": 1 })), None);
    }

    #[test]
    fn the_binding_statement() {
        insta::assert_snapshot!("notify_bind", BIND_STATEMENT);
    }
}
