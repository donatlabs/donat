//! Access keys: a session for a program that acts without a browser.
//!
//! A script, a CI job or an agent running unattended cannot sign in at a page
//! and has nobody to approve it on a consent screen. It is handed a key — and
//! a key is not a second kind of credential. It is a session JWT signed with
//! the engine's session key, verified by the same code as every session
//! ([`super::resolve`]), for the one row it names and the role that row held
//! when it was issued. What makes it a key is one claim, `key_id`, naming its
//! row in `donat.auth_key`; the value itself is never stored.
//!
//! On every request a key is honoured only while its row exists, is not
//! revoked (or is a rotated key still inside its grace period) and has not
//! expired, its role is one the metadata declares — and the person's row
//! passes every check any of their sessions passes. Like a session handed to
//! an application, a key is not the person at their browser
//! ([`super::person`]): it cannot issue keys, approve an application, or end
//! the person's sessions.
//!
//! Who issues one, and nobody else: the person, for themselves, at their own
//! browser (`/auth/keys`); and an operator, at deploy time, for a service
//! account ([`super::cli::key`]). There is no route that issues a key for
//! somebody else.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

use super::{LOG, journal, session, users};
use crate::state::SharedState;

/// Days a key lives when nobody says otherwise.
pub const DEFAULT_DAYS: i64 = 90;
/// The longest a key may be issued for. A key that should live longer is
/// rotated.
pub const MAX_DAYS: i64 = 365;
/// The longest a rotated key may go on working beside its replacement.
pub const MAX_GRACE_SECONDS: i64 = 7 * 86_400;
/// The longest name a key may have, in characters.
pub const NAME_MAX: usize = 200;
/// Keys one person may issue or rotate inside one throttle window, on one
/// replica.
pub const ISSUE_LIMIT: usize = 20;

const DAY: u64 = 86_400;

/// How a time is answered: RFC 3339, UTC, to the second.
const RFC3339: &str = "'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'";

// ------------------------------------------------------------- what is asked

/// The lifetime asked for, in days: [`DEFAULT_DAYS`] when nothing is asked,
/// and between one day and [`MAX_DAYS`] when something is.
pub fn lifetime_days(requested: Option<i64>) -> Result<u64, String> {
    let days = requested.unwrap_or(DEFAULT_DAYS);
    if (1..=MAX_DAYS).contains(&days) {
        Ok(days.unsigned_abs())
    } else {
        Err(format!(
            "a key lives between 1 and {MAX_DAYS} days; {days} was asked for"
        ))
    }
}

/// The grace period asked for, in seconds: none when nothing is asked, and at
/// most [`MAX_GRACE_SECONDS`].
pub fn grace_seconds(requested: Option<i64>) -> Result<u64, String> {
    let seconds = requested.unwrap_or(0);
    if (0..=MAX_GRACE_SECONDS).contains(&seconds) {
        Ok(seconds.unsigned_abs())
    } else {
        Err(format!(
            "a rotated key may go on working for between 0 and {MAX_GRACE_SECONDS} seconds; \
             {seconds} was asked for"
        ))
    }
}

/// A key's name as it is kept: trimmed, and something — at most
/// [`NAME_MAX`] characters.
pub fn key_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    (!name.is_empty() && name.chars().count() <= NAME_MAX).then(|| name.to_string())
}

// ----------------------------------------------------------------- the table

/// A key just issued: its row, and when it expires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub key_id: String,
    pub name: String,
    /// RFC 3339, UTC.
    pub expires_at: String,
}

/// What issuing a key came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    Created(Created),
    /// The person already has a live key of that name.
    NameTaken,
    /// The session asking has ended — or the row no longer holds the role,
    /// or is blocked — as the row stands when the key would be written.
    SessionEnded,
}

/// The person's row, locked against a change for as long as the statement
/// that writes beside it runs — and only while the session asking still
/// stands against it: not blocked, the same role, and issued no earlier than
/// the row's sessions were last ended. `$1` is the user, `$2` the role, `$3`
/// the asking session's issue time (Unix seconds).
///
/// The lock is what makes the check hold. A change to the row committed
/// before the statement is seen by it, and refuses it; one under way makes it
/// wait and then see the change; and one that comes after waits for the write
/// to commit, so the trigger it fires ends what the write added.
const ASKING_SESSION_STANDS: &str = "select user_id from donat.auth_user \
     where user_id = $1 and not blocked and user_role = $2 \
       and floor(extract(epoch from sessions_valid_after))::bigint + 1 <= $3 \
     for share";

fn is_unique_violation(error: &tokio_postgres::Error) -> bool {
    error.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION)
}

fn seconds(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Record a key for `user_id` under `role`, issued at `issued_at` and
/// expiring at `expires_at` (Unix seconds — the token's `iat` and `exp`), for
/// a session issued at `asking_issued_at`.
///
/// Written only while that session still stands against the row
/// ([`ASKING_SESSION_STANDS`]), in the same statement: a key carries a fresh
/// issue time, so one written just after the person's sessions were ended
/// would outlive the change that should have ended it.
///
/// The person's keys that ended more than thirty days ago are swept on the
/// way: the list shows what ended recently, not everything that ever did.
pub async fn issue(
    client: &tokio_postgres::Client,
    user_id: &str,
    name: &str,
    role: &str,
    issued_at: u64,
    expires_at: u64,
    asking_issued_at: i64,
) -> Result<Issue, tokio_postgres::Error> {
    client
        .execute(
            "delete from donat.auth_key where user_id = $1 \
               and least(coalesce(revoke_at, 'infinity'::timestamptz), expires_at) \
                   < now() - interval '30 days'",
            &[&user_id],
        )
        .await?;
    let inserted = client
        .query_opt(
            &format!(
                "with person as ({ASKING_SESSION_STANDS}) \
                 insert into donat.auth_key (user_id, name, user_role, created_at, expires_at) \
                 select user_id, $4, $2, to_timestamp($5::bigint), to_timestamp($6::bigint) \
                 from person \
                 returning key_id::text, to_char(expires_at at time zone 'UTC', {RFC3339})"
            ),
            &[
                &user_id,
                &role,
                &asking_issued_at,
                &name,
                &seconds(issued_at),
                &seconds(expires_at),
            ],
        )
        .await;
    match inserted {
        Ok(Some(row)) => Ok(Issue::Created(Created {
            key_id: row.get(0),
            name: name.to_string(),
            expires_at: row.get(1),
        })),
        Ok(None) => Ok(Issue::SessionEnded),
        Err(error) if is_unique_violation(&error) => Ok(Issue::NameTaken),
        Err(error) => Err(error),
    }
}

/// What a key's row says now, as a request presenting it is checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub user_id: String,
    pub user_role: String,
    /// Not revoked — or rotated and still inside its grace period — and not
    /// expired.
    pub live: bool,
}

/// The standing of one key, or `None` when there is no such row.
///
/// Notes on the way that the key was used — at most once a minute: the row is
/// written only when its `last_used_at` is older than that, so a key presented
/// on every request does not become a write on every request. (It is asked at
/// most once per [`session::Grants`] lifetime per replica in the first place.)
pub async fn standing(
    client: &tokio_postgres::Client,
    key_id: &str,
) -> Result<Option<Standing>, tokio_postgres::Error> {
    let Ok(key_id) = key_id.parse::<uuid::Uuid>() else {
        return Ok(None);
    };
    let row = client
        .query_opt(
            "with k as ( \
               select key_id, user_id, user_role, \
                      (revoke_at is null or revoke_at > now()) and expires_at > now() as live \
               from donat.auth_key where key_id = $1::text::uuid \
             ), touched as ( \
               update donat.auth_key a set last_used_at = now() from k \
               where a.key_id = k.key_id and k.live \
                 and (a.last_used_at is null or a.last_used_at < now() - interval '1 minute') \
               returning a.key_id \
             ) \
             select user_id, user_role, live from k",
            &[&key_id.to_string()],
        )
        .await?;
    Ok(row.map(|row| Standing {
        user_id: row.get(0),
        user_role: row.get(1),
        live: row.get(2),
    }))
}

/// Whether a key's session stands: its row is live, for the person and role
/// the session names, and the role is one the metadata declares.
pub fn stands(
    standing: Option<&Standing>,
    issued: &session::Issued,
    declared: &std::collections::BTreeSet<String>,
) -> bool {
    standing.is_some_and(|row| {
        row.live
            && row.user_id == issued.user_id
            && row.user_role == issued.role
            && declared.contains(&row.user_role)
    })
}

/// One of a person's keys, as their list shows it. Never its value — that is
/// shown once, when it is issued, and not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key_id: String,
    pub name: String,
    /// RFC 3339, UTC, like every time here.
    pub created_at: String,
    pub expires_at: String,
    pub last_used_at: Option<String>,
    pub revoke_at: Option<String>,
}

/// The keys `user_id` holds, newest first — live ones, and ones that ended in
/// the last thirty days.
pub async fn list(
    client: &tokio_postgres::Client,
    user_id: &str,
) -> Result<Vec<Listed>, tokio_postgres::Error> {
    let rows = client
        .query(
            &format!(
                "select key_id::text, name, \
                        to_char(created_at at time zone 'UTC', {RFC3339}), \
                        to_char(expires_at at time zone 'UTC', {RFC3339}), \
                        to_char(last_used_at at time zone 'UTC', {RFC3339}), \
                        to_char(revoke_at at time zone 'UTC', {RFC3339}) \
                 from donat.auth_key where user_id = $1 \
                 order by created_at desc, key_id"
            ),
            &[&user_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| Listed {
            key_id: row.get(0),
            name: row.get(1),
            created_at: row.get(2),
            expires_at: row.get(3),
            last_used_at: row.get(4),
            revoke_at: row.get(5),
        })
        .collect())
}

/// Revoke one of `user_id`'s keys now — a live one, or a rotated one still in
/// its grace period. `false` when there is no such key of theirs.
pub async fn revoke(
    client: &tokio_postgres::Client,
    key_id: &str,
    user_id: &str,
) -> Result<bool, tokio_postgres::Error> {
    let Ok(key_id) = key_id.parse::<uuid::Uuid>() else {
        return Ok(false);
    };
    let revoked = client
        .execute(
            "update donat.auth_key set revoke_at = now() \
             where key_id = $1::text::uuid and user_id = $2 \
               and (revoke_at is null or revoke_at > now())",
            &[&key_id.to_string(), &user_id],
        )
        .await?;
    Ok(revoked > 0)
}

/// Revoke `user_id`'s keys of this name now — the live one, and any rotated
/// one still in its grace period. Answers how many.
pub async fn revoke_by_name(
    client: &tokio_postgres::Client,
    user_id: &str,
    name: &str,
) -> Result<u64, tokio_postgres::Error> {
    client
        .execute(
            "update donat.auth_key set revoke_at = now() \
             where user_id = $1 and name = $2 and (revoke_at is null or revoke_at > now())",
            &[&user_id, &name],
        )
        .await
}

/// What rotating a key came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rotation {
    /// The new key, and when it expires (Unix seconds).
    Rotated(Created, u64),
    /// No such live key of theirs — a key already rotated is not rotated
    /// again.
    NotFound,
    /// The session asking has ended, as the row stands now.
    SessionEnded,
}

/// Rotate one of `user_id`'s live keys for a session issued at
/// `asking_issued_at`: a new one under the same name, issued at `issued_at`
/// for the lifetime the old one was issued for, under `role`; and the old one
/// revoked `grace` seconds from now.
///
/// Inside one transaction that holds the person's row while the session
/// asking still stands against it ([`ASKING_SESSION_STANDS`]), as [`issue`]
/// does, and for the same reason.
pub async fn rotate(
    client: &mut tokio_postgres::Client,
    key_id: &str,
    user_id: &str,
    role: &str,
    issued_at: u64,
    grace: u64,
    asking_issued_at: i64,
) -> Result<Rotation, tokio_postgres::Error> {
    let Ok(key_id) = key_id.parse::<uuid::Uuid>() else {
        return Ok(Rotation::NotFound);
    };
    let key_id = key_id.to_string();
    let transaction = client.transaction().await?;
    if transaction
        .query_opt(ASKING_SESSION_STANDS, &[&user_id, &role, &asking_issued_at])
        .await?
        .is_none()
    {
        return Ok(Rotation::SessionEnded);
    }
    let Some(old) = transaction
        .query_opt(
            "select name, floor(extract(epoch from expires_at - created_at))::bigint \
             from donat.auth_key \
             where key_id = $1::text::uuid and user_id = $2 \
               and revoke_at is null and expires_at > now() \
             for update",
            &[&key_id, &user_id],
        )
        .await?
    else {
        return Ok(Rotation::NotFound);
    };
    let name: String = old.get(0);
    let lifetime = u64::try_from(old.get::<_, i64>(1)).unwrap_or(DAY).max(1);
    transaction
        .execute(
            "update donat.auth_key set revoke_at = now() + $2::bigint * interval '1 second' \
             where key_id = $1::text::uuid",
            &[&key_id, &seconds(grace)],
        )
        .await?;
    let expires_at = issued_at + lifetime;
    let row = transaction
        .query_one(
            &format!(
                "insert into donat.auth_key (user_id, name, user_role, created_at, expires_at) \
                 values ($1, $2, $3, to_timestamp($4::bigint), to_timestamp($5::bigint)) \
                 returning key_id::text, to_char(expires_at at time zone 'UTC', {RFC3339})"
            ),
            &[
                &user_id,
                &name,
                &role,
                &seconds(issued_at),
                &seconds(expires_at),
            ],
        )
        .await?;
    transaction.commit().await?;
    Ok(Rotation::Rotated(
        Created {
            key_id: row.get(0),
            name,
            expires_at: row.get(1),
        },
        expires_at,
    ))
}

// -------------------------------------------------------------------- routes

fn not_signed_in(message: &str) -> Response {
    super::refusal(StatusCode::UNAUTHORIZED, "not_signed_in", message)
}

fn not_found() -> Response {
    super::refusal(
        StatusCode::NOT_FOUND,
        "key_not_found",
        "no such key is live on this account",
    )
}

/// The refusal for a session that ended while this replica still remembered
/// it as standing — and the memory dropped, so its next request is refused
/// too.
fn session_ended(auth: &super::Auth, user_id: &str, message: &str) -> Response {
    auth.standings.forget(user_id);
    not_signed_in(message)
}

fn throttle_key(user_id: &str) -> String {
    format!("key-issue:{user_id}")
}

/// The answer to a key being issued: its value, this once, and never again.
fn issued(created: &Created, key: &str) -> Response {
    (
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(json!({
            "id": created.key_id,
            "name": created.name,
            "key": key,
            "expires_at": created.expires_at,
        })),
    )
        .into_response()
}

/// The row a key is issued for: the person's, read again now, so the key
/// carries what the row says at this moment.
async fn row_of(
    client: &deadpool_postgres::Client,
    user_id: &str,
) -> Result<Option<users::User>, users::Error> {
    Ok(users::find_by_id(client, user_id)
        .await?
        .map(|(user, _)| user))
}

#[derive(Deserialize)]
pub struct KeyRequest {
    name: String,
    #[serde(default)]
    expires_in_days: Option<i64>,
}

/// `POST /auth/keys` — issue a key for the person asking.
///
/// The person at their own browser only ([`super::person`]): a key does not
/// issue keys, and neither does an application. The key is a session of
/// theirs, for the role their row holds now; its value is in this answer and
/// nowhere else.
pub async fn create(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(request): axum::Json<KeyRequest>,
) -> Response {
    let Some(auth) = &state.auth else {
        return super::not_configured();
    };
    let Some(own) = super::person(&state, auth, &headers).await else {
        return not_signed_in("sign in to issue a key");
    };
    let Some(name) = key_name(&request.name) else {
        return super::refusal(
            StatusCode::BAD_REQUEST,
            "invalid_name",
            &format!("a key needs a name of 1 to {NAME_MAX} characters"),
        );
    };
    let days = match lifetime_days(request.expires_in_days) {
        Ok(days) => days,
        Err(message) => {
            return super::refusal(StatusCode::BAD_REQUEST, "invalid_expiry", &message);
        }
    };
    if let Err(retry_after) = auth.throttle.attempt(
        &[(&throttle_key(&own.user_id), ISSUE_LIMIT)],
        super::now_seconds(),
    ) {
        return super::too_many(retry_after, "too many keys issued; try again later");
    }
    let Some(client) = super::database(&state).await else {
        return super::unavailable();
    };
    let user = match row_of(&client, &own.user_id).await {
        Ok(Some(user)) if super::asking_session_stands(&own, &user) => user,
        Ok(Some(user)) => return session_ended(auth, &user.user_id, "sign in to issue a key"),
        Ok(None) => return not_signed_in("sign in to issue a key"),
        Err(error) => {
            tracing::error!(target: LOG, "a key could not read its person: {error}");
            return super::unavailable();
        }
    };
    let issued_at = super::issue_time(&user);
    let expires_at = issued_at + days * DAY;
    match issue(
        &client,
        &user.user_id,
        &name,
        &own.role,
        issued_at,
        expires_at,
        own.issued_at,
    )
    .await
    {
        Ok(Issue::Created(created)) => {
            journal::record(
                &state,
                journal::Event::new(journal::Kind::KeyIssued)
                    .user(&user.user_id)
                    .key(&created.key_id)
                    .address(super::client_address(&auth.config, &headers, peer)),
            );
            let key = super::key_token(
                &state,
                auth,
                &user,
                &own.role,
                issued_at,
                &session::Key {
                    id: &created.key_id,
                    expires_at,
                },
            )
            .await;
            issued(&created, &key)
        }
        Ok(Issue::NameTaken) => super::refusal(
            StatusCode::CONFLICT,
            "key_name_taken",
            "this account already has a live key of that name",
        ),
        Ok(Issue::SessionEnded) => session_ended(auth, &user.user_id, "sign in to issue a key"),
        Err(error) => {
            tracing::error!(target: LOG, "a key could not be recorded: {error}");
            super::unavailable()
        }
    }
}

/// `GET /auth/keys` — the person's keys, without their values.
pub async fn list_keys(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let Some(auth) = &state.auth else {
        return super::not_configured();
    };
    let Some(own) = super::person(&state, auth, &headers).await else {
        return not_signed_in("sign in to see this account's keys");
    };
    let Some(client) = super::database(&state).await else {
        return super::unavailable();
    };
    match list(&client, &own.user_id).await {
        Ok(keys) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, "no-store")],
            axum::Json(json!({
                "keys": keys
                    .iter()
                    .map(|key| json!({
                        "id": key.key_id,
                        "name": key.name,
                        "created_at": key.created_at,
                        "expires_at": key.expires_at,
                        "last_used_at": key.last_used_at,
                        "revoke_at": key.revoke_at,
                    }))
                    .collect::<Vec<_>>(),
            })),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(target: LOG, "keys could not be read: {error}");
            super::unavailable()
        }
    }
}

/// `DELETE /auth/keys/{id}` — revoke one of the person's keys now.
///
/// Refused from the next request on, on this replica; within the few seconds
/// any other remembers a key for. Another person's key is answered as one
/// that does not exist.
pub async fn revoke_key(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let Some(auth) = &state.auth else {
        return super::not_configured();
    };
    let Some(own) = super::person(&state, auth, &headers).await else {
        return not_signed_in("sign in to revoke a key");
    };
    let Some(client) = super::database(&state).await else {
        return super::unavailable();
    };
    // Forgotten and journaled under the id the key's own claim carries,
    // however the path spelled it.
    let id = super::canonical_id(&id);
    match revoke(&client, &id, &own.user_id).await {
        Ok(true) => {
            auth.keys.forget(&id);
            journal::record(
                &state,
                journal::Event::new(journal::Kind::KeyRevoked)
                    .user(&own.user_id)
                    .key(&id)
                    .address(super::client_address(&auth.config, &headers, peer)),
            );
            (
                StatusCode::NO_CONTENT,
                [(header::CACHE_CONTROL, "no-store")],
            )
                .into_response()
        }
        Ok(false) => not_found(),
        Err(error) => {
            tracing::error!(target: LOG, "a key could not be revoked: {error}");
            super::unavailable()
        }
    }
}

#[derive(Deserialize)]
pub struct RotationRequest {
    #[serde(default)]
    grace_seconds: Option<i64>,
}

/// `POST /auth/keys/{id}/rotate` — replace one of the person's live keys.
///
/// The new key has the old one's name and lifetime, counted from now. The old
/// one goes on working for the grace period asked for — none unless asked —
/// so whatever holds it can be given the new one first.
pub async fn rotate_key(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<String>,
    axum::Json(request): axum::Json<RotationRequest>,
) -> Response {
    let Some(auth) = &state.auth else {
        return super::not_configured();
    };
    let Some(own) = super::person(&state, auth, &headers).await else {
        return not_signed_in("sign in to rotate a key");
    };
    let id = super::canonical_id(&id);
    let grace = match grace_seconds(request.grace_seconds) {
        Ok(grace) => grace,
        Err(message) => {
            return super::refusal(StatusCode::BAD_REQUEST, "invalid_grace", &message);
        }
    };
    if let Err(retry_after) = auth.throttle.attempt(
        &[(&throttle_key(&own.user_id), ISSUE_LIMIT)],
        super::now_seconds(),
    ) {
        return super::too_many(retry_after, "too many keys issued; try again later");
    }
    let Some(mut client) = super::database(&state).await else {
        return super::unavailable();
    };
    let user = match row_of(&client, &own.user_id).await {
        Ok(Some(user)) if super::asking_session_stands(&own, &user) => user,
        Ok(Some(user)) => return session_ended(auth, &user.user_id, "sign in to rotate a key"),
        Ok(None) => return not_signed_in("sign in to rotate a key"),
        Err(error) => {
            tracing::error!(target: LOG, "a key could not read its person: {error}");
            return super::unavailable();
        }
    };
    let issued_at = super::issue_time(&user);
    match rotate(
        &mut client,
        &id,
        &user.user_id,
        &own.role,
        issued_at,
        grace,
        own.issued_at,
    )
    .await
    {
        Ok(Rotation::Rotated(created, expires_at)) => {
            auth.keys.forget(&id);
            journal::record(
                &state,
                journal::Event::new(journal::Kind::KeyRotated)
                    .user(&user.user_id)
                    .key(&created.key_id)
                    .address(super::client_address(&auth.config, &headers, peer))
                    .detail(json!({ "replaces": id })),
            );
            let key = super::key_token(
                &state,
                auth,
                &user,
                &own.role,
                issued_at,
                &session::Key {
                    id: &created.key_id,
                    expires_at,
                },
            )
            .await;
            issued(&created, &key)
        }
        Ok(Rotation::NotFound) => not_found(),
        Ok(Rotation::SessionEnded) => session_ended(auth, &user.user_id, "sign in to rotate a key"),
        Err(error) => {
            tracing::error!(target: LOG, "a key could not be rotated: {error}");
            super::unavailable()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lifetime_is_ninety_days_unless_asked_and_between_a_day_and_a_year() {
        assert_eq!(lifetime_days(None), Ok(90));
        assert_eq!(lifetime_days(Some(1)), Ok(1));
        assert_eq!(lifetime_days(Some(365)), Ok(365));
        for refused in [0, -1, 366, i64::MIN, i64::MAX] {
            assert!(lifetime_days(Some(refused)).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_grace_period_is_none_unless_asked_and_at_most_a_week() {
        assert_eq!(grace_seconds(None), Ok(0));
        assert_eq!(grace_seconds(Some(0)), Ok(0));
        assert_eq!(grace_seconds(Some(604_800)), Ok(604_800));
        for refused in [-1, 604_801, i64::MIN, i64::MAX] {
            assert!(grace_seconds(Some(refused)).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_name_is_trimmed_and_must_be_something_not_too_long() {
        assert_eq!(key_name("  nightly export "), Some("nightly export".into()));
        assert_eq!(key_name(""), None);
        assert_eq!(key_name("   "), None);
        assert_eq!(key_name(&"й".repeat(200)), Some("й".repeat(200)));
        assert_eq!(key_name(&"x".repeat(201)), None);
    }

    fn issued(user: &str, role: &str) -> session::Issued {
        session::Issued {
            user_id: user.to_string(),
            role: role.to_string(),
            tenant: None,
            issued_at: 1_000,
            client: None,
            grant: None,
            key: Some("4b3f0c7e-1f7a-4f0e-9a51-0c6d1f3d7a22".to_string()),
            password_change: false,
        }
    }

    #[test]
    fn a_key_stands_while_its_row_is_live_for_its_person_and_a_declared_role() {
        let declared: std::collections::BTreeSet<String> =
            ["operator".to_string()].into_iter().collect();
        let row = |user: &str, role: &str, live: bool| Standing {
            user_id: user.to_string(),
            user_role: role.to_string(),
            live,
        };
        let session = issued("user-1", "operator");
        assert!(stands(
            Some(&row("user-1", "operator", true)),
            &session,
            &declared
        ));
        assert!(!stands(None, &session, &declared), "no such row");
        assert!(
            !stands(Some(&row("user-1", "operator", false)), &session, &declared),
            "revoked or expired"
        );
        assert!(
            !stands(Some(&row("user-2", "operator", true)), &session, &declared),
            "somebody else's row"
        );
        assert!(
            !stands(Some(&row("user-1", "auditor", true)), &session, &declared),
            "issued for another role"
        );
        let ghost = issued("user-1", "ghost");
        assert!(
            !stands(Some(&row("user-1", "ghost", true)), &ghost, &declared),
            "a role the metadata does not declare"
        );
    }
}
