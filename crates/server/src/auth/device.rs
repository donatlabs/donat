//! The device authorization grant (RFC 8628): connecting a client that has no
//! browser to show a consent screen in and no address to be answered at.
//!
//! A command-line tool, or an agent on a machine nobody sits at, asks
//! `POST /oauth/device_authorization` for two codes: a long one it keeps and
//! polls the token endpoint with, and a short one it shows the person. The
//! person opens the panel's `/device` page on any device they are signed in
//! on, types the short code, sees which application is asking, and answers.
//! The device's next poll is then handed exactly what an application approved
//! through the consent screen is handed ([`super::oauth`]): a grant, a refresh
//! token, and a session of the person's that says it is an application's.
//!
//! What keeps that honest is what keeps the consent screen honest:
//!
//! - **The person approves, at their own browser.** `POST /oauth/device`
//!   takes [`super::person`] and nothing else — no bearer, no session an
//!   application holds however it is presented, nothing from another origin.
//! - **The short code is short, so guessing it is bounded.** Eight characters
//!   of a 32-letter alphabet — forty bits — live ten minutes, are compared
//!   normalized, and every look at one and every answer to one is counted per
//!   client address. An unknown, expired and already-answered code are
//!   refused alike, so the answer says nothing about which codes exist.
//! - **The long code works once and is stored hashed**, like every code here.
//!   The poll that finds it answered deletes it, whatever the answer was.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Form, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::json;

use super::oauth::{not_configured, oauth_error, resource_accepted, too_many_requests};
use super::{LOG, clients, flow, journal, throttle};
use crate::state::SharedState;

/// The grant type a device polls the token endpoint with (RFC 8628 §3.4).
pub const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// The panel page a person types the short code into. A path on this origin;
/// the engine's half of it is `/oauth/device`.
const VERIFICATION_PATH: &str = "/device";

/// How long a device flow may wait for the person, in seconds.
const EXPIRES_IN_SECONDS: i32 = 600;
/// How long a device waits between two polls to begin with, and how much
/// longer it must wait each time it is told to slow down (RFC 8628 §3.5).
const INTERVAL_SECONDS: i32 = 5;

/// Device flows one client address may start inside [`START_WINDOW_SECONDS`].
///
/// Starting one costs a row and is open to anybody who registered a client,
/// which anybody can. The bound is per minute, as the behaviour reference
/// states it, and not per the throttle's usual quarter of an hour: a person
/// retrying a command a few times in a row is nowhere near it either way, and
/// a minute lets them carry on sooner after a burst.
pub const START_LIMIT: usize = 30;
pub const START_WINDOW_SECONDS: u64 = 60;

/// The characters a short code is made of: capital letters and digits that a
/// person will not confuse for one another — no `I`, `O`, `0` or `1`.
const USER_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// A short code's characters, shown as two groups of four.
const USER_CODE_LENGTH: usize = 8;

// Each character is chosen by the low five bits of one random byte. That is
// exactly uniform only because the alphabet has 32 characters — 32 divides
// 256, so no character is favoured by a remainder. Change the alphabet's size
// and this stops compiling, rather than quietly becoming biased.
const _: () = assert!(USER_CODE_ALPHABET.len() == 32);

/// The longest typed code even looked at. A code is nine characters; this
/// bounds the work done on whatever somebody sends instead.
const MAX_TYPED_LENGTH: usize = 64;

// ------------------------------------------------------------------- codes

/// The stored form of a device code: its SHA-256, in hex — the same form
/// every code and refresh token here is stored in.
pub fn hash_secret(secret: &str) -> String {
    clients::stored_form(secret)
}

/// A short code as it is compared: upper case, letters and digits only. So a
/// person may type it in lower case, without the dash, or with spaces.
pub fn normalize_user_code(user_code: &str) -> String {
    user_code
        .to_uppercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// A new short code, as it is shown: eight characters of the alphabet, drawn
/// uniformly, as `XXXX-XXXX`.
pub fn generate_user_code() -> String {
    let mut bytes = [0u8; USER_CODE_LENGTH];
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system random source produces a code");
    let code: String = bytes
        .iter()
        .map(|byte| char::from(USER_CODE_ALPHABET[usize::from(byte & 0x1f)]))
        .collect();
    displayed(&code)
}

/// Whether `user_code` is a short code in the form it is shown: four
/// characters of the alphabet, a dash, four more.
pub fn is_valid_user_code(user_code: &str) -> bool {
    let bytes = user_code.as_bytes();
    bytes.len() == USER_CODE_LENGTH + 1
        && bytes.iter().enumerate().all(|(index, byte)| {
            if index == USER_CODE_LENGTH / 2 {
                *byte == b'-'
            } else {
                USER_CODE_ALPHABET.contains(byte)
            }
        })
}

/// A normalized code, as it is shown.
fn displayed(normalized: &str) -> String {
    let (first, second) = normalized.split_at(normalized.len().min(USER_CODE_LENGTH / 2));
    format!("{first}-{second}")
}

/// The normalized form of a code somebody typed, if it could be a code at
/// all. Anything else is refused without a look at the table.
fn typed_user_code(typed: &str) -> Option<String> {
    if typed.len() > MAX_TYPED_LENGTH {
        return None;
    }
    let normalized = normalize_user_code(typed);
    // ASCII first: a letter from another script is alphanumeric too, and is
    // never a code — and splitting a string of them in two by length could
    // split a character.
    (normalized.is_ascii()
        && normalized.len() == USER_CODE_LENGTH
        && is_valid_user_code(&displayed(&normalized)))
    .then_some(normalized)
}

// ----------------------------------------------------------------- storage

/// A device flow just started: the code the device polls with, and the one
/// it shows the person, as shown.
struct Started {
    device_code: String,
    user_code: String,
}

/// Record a new device flow for `client_id`.
///
/// `None` only if five fresh short codes in a row each collided with one
/// still waiting — which forty bits of them make practically impossible.
async fn start(
    database: &deadpool_postgres::Client,
    client_id: &str,
) -> Result<Option<Started>, tokio_postgres::Error> {
    // Flows nobody polled again since they expired are swept by whoever
    // starts the next one. An hour late, so a device still polling a code
    // that just expired is told it expired rather than that it never existed.
    database
        .execute(
            "delete from donat.auth_device_code where expires_at <= now() - interval '1 hour'",
            &[],
        )
        .await?;
    for _ in 0..5 {
        let device_code = flow::random_urlsafe(32);
        let user_code = generate_user_code();
        let inserted = database
            .execute(
                "insert into donat.auth_device_code \
                   (device_code_hash, user_code, client_id, interval_seconds, expires_at) \
                 values ($1, $2, $3::text::uuid, $4, now() + $5::int * interval '1 second') \
                 on conflict do nothing",
                &[
                    &hash_secret(&device_code),
                    &normalize_user_code(&user_code),
                    &client_id,
                    &INTERVAL_SECONDS,
                    &EXPIRES_IN_SECONDS,
                ],
            )
            .await?;
        if inserted == 1 {
            return Ok(Some(Started {
                device_code,
                user_code,
            }));
        }
    }
    Ok(None)
}

/// The name of the application waiting on this short code, if one is.
/// `Some(None)` for one that gave no name.
async fn waiting(
    database: &deadpool_postgres::Client,
    user_code: &str,
) -> Result<Option<Option<String>>, tokio_postgres::Error> {
    let row = database
        .query_opt(
            "select c.client_name from donat.auth_device_code d \
             join donat.auth_client c using (client_id) \
             where d.user_code = $1 and d.status = 'pending' and d.expires_at > now()",
            &[&user_code],
        )
        .await?;
    Ok(row.map(|row| row.get(0)))
}

/// Who approved a device, as the poll that collects the approval reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub client_id: String,
    pub user_id: String,
    /// The role the person held when they approved.
    pub user_role: String,
    /// When the session that approved was issued, in Unix seconds: the
    /// connection is as alive as that session.
    pub session_issued_at: i64,
}

/// The person's answer: approved by them, or refused. Answers the client the
/// code was for; `None` when the code is not waiting for one — unknown,
/// expired, or already answered.
async fn answer(
    database: &deadpool_postgres::Client,
    user_code: &str,
    approved_by: Option<&super::OwnSession>,
) -> Result<Option<String>, tokio_postgres::Error> {
    let answered = database
        .query_opt(
            "update donat.auth_device_code \
             set status = $2, user_id = $3, user_role = $4, session_issued_at = $5 \
             where user_code = $1 and status = 'pending' and expires_at > now() \
             returning client_id::text",
            &[
                &user_code,
                &if approved_by.is_some() {
                    "approved"
                } else {
                    "denied"
                },
                &approved_by.map(|own| own.user_id.as_str()),
                &approved_by.map(|own| own.role.as_str()),
                &approved_by.map(|own| own.issued_at),
            ],
        )
        .await?;
    Ok(answered.map(|row| row.get(0)))
}

/// What one poll of the token endpoint found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Polled {
    /// No such device code, or not this client's.
    Unknown,
    /// Nobody has answered yet.
    Pending,
    /// Nobody has answered yet, and the device asked sooner than it was told
    /// to; it must now wait five seconds longer.
    SlowDown,
    /// The person refused. The code is gone.
    Denied,
    /// Nobody answered in time. The code is gone.
    Expired,
    /// The person approved. The code is gone: this is the only poll that
    /// gets the approval.
    Approved(Approval),
}

/// Poll a device code on behalf of `client_id`.
///
/// One transaction holding the row, so two polls at once cannot both collect
/// one approval, nor both be judged on time. A code presented by another
/// client is answered as unknown and left as it was — it is not that
/// client's to spend.
pub async fn poll(
    database: &mut deadpool_postgres::Client,
    device_code: &str,
    client_id: &str,
) -> Result<Polled, tokio_postgres::Error> {
    let hash = hash_secret(device_code);
    let transaction = database.transaction().await?;
    let Some(row) = transaction
        .query_opt(
            "select client_id::text, status, user_id, user_role, session_issued_at, \
                    expires_at <= now(), \
                    coalesce(last_polled_at > now() - interval_seconds * interval '1 second', \
                             false) \
             from donat.auth_device_code where device_code_hash = $1 for update",
            &[&hash],
        )
        .await?
    else {
        return Ok(Polled::Unknown);
    };
    if row.get::<_, String>(0) != client_id {
        return Ok(Polled::Unknown);
    }
    let spend = "delete from donat.auth_device_code where device_code_hash = $1";
    let status: String = row.get(1);
    let polled = if row.get::<_, bool>(5) {
        transaction.execute(spend, &[&hash]).await?;
        Polled::Expired
    } else if status == "denied" {
        transaction.execute(spend, &[&hash]).await?;
        Polled::Denied
    } else if status == "approved" {
        transaction.execute(spend, &[&hash]).await?;
        Polled::Approved(Approval {
            client_id: row.get(0),
            user_id: row.get(2),
            user_role: row.get(3),
            session_issued_at: row.get(4),
        })
    } else if row.get::<_, bool>(6) {
        transaction
            .execute(
                "update donat.auth_device_code \
                 set interval_seconds = interval_seconds + $2, last_polled_at = now() \
                 where device_code_hash = $1",
                &[&hash, &INTERVAL_SECONDS],
            )
            .await?;
        Polled::SlowDown
    } else {
        transaction
            .execute(
                "update donat.auth_device_code set last_polled_at = now() \
                 where device_code_hash = $1",
                &[&hash],
            )
            .await?;
        Polled::Pending
    };
    transaction.commit().await?;
    Ok(polled)
}

// ------------------------------------------------------------------ routes

fn no_store() -> (header::HeaderName, &'static str) {
    (header::CACHE_CONTROL, "no-store")
}

fn unknown_client() -> Response {
    oauth_error(StatusCode::UNAUTHORIZED, "invalid_client", "unknown client")
}

/// Refused where a deployment names the clients it admits and not `device`:
/// a device is answered at no address, so nothing else can name one.
fn devices_not_admitted(auth: &super::Auth) -> Option<Response> {
    auth.config
        .allowed_clients
        .as_ref()
        .is_some_and(|allowed| !allowed.admits_connection(""))
        .then(|| {
            oauth_error(
                StatusCode::BAD_REQUEST,
                "unauthorized_client",
                "this deployment admits only named applications, and does not connect devices \
                 with a code",
            )
        })
}

fn server_error() -> Response {
    oauth_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "server_error",
        "the device code could not be handled",
    )
}

/// One answer for every short code that is not waiting for one — never
/// existed, expired, already answered — so the page says nothing about which
/// codes exist.
fn no_such_code() -> Response {
    oauth_error(
        StatusCode::NOT_FOUND,
        "invalid_user_code",
        "this code does not exist, was already used, or has expired",
    )
}

/// The throttle key a client address's guesses at short codes count under.
fn guessing_key(auth: &super::Auth, headers: &HeaderMap, peer: SocketAddr) -> String {
    format!(
        "oauth-device-code:{}",
        super::client_address(&auth.config, headers, peer)
    )
}

/// `POST /oauth/device_authorization` (RFC 8628 §3.1) — a device asks to be
/// connected, and is given a code to poll with and one to show the person.
pub async fn authorize(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let start_key = format!(
        "oauth-device-start:{}",
        super::client_address(&auth.config, &headers, peer)
    );
    if let Err(retry_after) = auth.throttle.attempt_within(
        &[(&start_key, START_LIMIT)],
        START_WINDOW_SECONDS,
        super::now_seconds(),
    ) {
        return too_many_requests(retry_after, "too many device codes from this address");
    }
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or("");
    let Some(database) = super::database(&state).await else {
        return server_error();
    };
    let Ok(client_id) = field("client_id").parse::<uuid::Uuid>() else {
        return unknown_client();
    };
    let client = match clients::find(&database, &client_id).await {
        Ok(Some(client)) => client,
        Ok(None) => return unknown_client(),
        Err(error) => {
            tracing::error!(target: LOG, "a client could not be read: {error}");
            return server_error();
        }
    };
    if !client.may_use(GRANT_TYPE) {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "unauthorized_client",
            "this application did not register for the device grant",
        );
    }
    // A device is answered at no address, so a deployment that names the
    // applications it admits can name a device only as `device`. Checked at
    // every start — and on the device page and at the token endpoint — so a
    // client registered before the list is held to it.
    if let Some(refused) = devices_not_admitted(auth) {
        return refused;
    }
    if !resource_accepted(
        &auth.config.public_url,
        form.get("resource").map(String::as_str),
    ) {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_target",
            "the application asked for access to something that is not this deployment",
        );
    }
    let started = match start(&database, &client.client_id).await {
        Ok(Some(started)) => started,
        Ok(None) => {
            tracing::error!(target: LOG, "no free user code was found for a device flow");
            return server_error();
        }
        Err(error) => {
            tracing::error!(target: LOG, "a device flow could not be recorded: {error}");
            return server_error();
        }
    };
    let verification_uri = format!("{}{VERIFICATION_PATH}", auth.config.public_url);
    (
        StatusCode::OK,
        [no_store()],
        axum::Json(json!({
            "device_code": started.device_code,
            "user_code": started.user_code,
            "verification_uri_complete": format!(
                "{verification_uri}?user_code={}",
                started.user_code
            ),
            "verification_uri": verification_uri,
            "expires_in": EXPIRES_IN_SECONDS,
            "interval": INTERVAL_SECONDS,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct Typed {
    #[serde(default)]
    user_code: String,
}

/// `GET /oauth/device?user_code=…` — which application is waiting on a code,
/// for the device page to show before the person answers.
pub async fn describe(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(typed): Query<Typed>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let key = guessing_key(auth, &headers, peer);
    let now = super::now_seconds();
    if let Err(retry_after) = auth
        .throttle
        .attempt(&[(&key, throttle::CLIENT_LIMIT)], now)
    {
        return too_many_requests(retry_after, "too many codes tried from this address");
    }
    if let Some(refused) = devices_not_admitted(auth) {
        return refused;
    }
    let Some(user_code) = typed_user_code(&typed.user_code) else {
        return no_such_code();
    };
    let Some(database) = super::database(&state).await else {
        return server_error();
    };
    match waiting(&database, &user_code).await {
        Ok(Some(client_name)) => {
            // Somebody holding a real code was not guessing.
            auth.throttle.forgive(&key, now);
            (
                StatusCode::OK,
                [no_store()],
                axum::Json(json!({
                    "client_name": client_name,
                    "user_code": displayed(&user_code),
                })),
            )
                .into_response()
        }
        Ok(None) => no_such_code(),
        Err(error) => {
            tracing::error!(target: LOG, "a device code could not be read: {error}");
            server_error()
        }
    }
}

#[derive(Deserialize)]
pub struct DeviceDecision {
    #[serde(default)]
    user_code: String,
    approve: bool,
}

/// `POST /oauth/device` — the person's answer to a device.
///
/// The person at their own browser and nothing else ([`super::person`]),
/// exactly as on the consent screen: an application that could approve a
/// device — with the session it was handed, as a bearer or dressed as a
/// cookie — would connect the next application with no person involved.
/// Approved, the device's next poll is a session of theirs, as alive as the
/// session they approved with; refused, it is told so.
pub async fn decide(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(decision): axum::Json<DeviceDecision>,
) -> Response {
    let Some(auth) = &state.auth else {
        return not_configured();
    };
    let key = guessing_key(auth, &headers, peer);
    let now = super::now_seconds();
    if let Err(retry_after) = auth
        .throttle
        .attempt(&[(&key, throttle::CLIENT_LIMIT)], now)
    {
        return too_many_requests(retry_after, "too many codes tried from this address");
    }
    let Some(own) = super::person(&state, auth, &headers).await else {
        return oauth_error(
            StatusCode::UNAUTHORIZED,
            "login_required",
            "sign in to approve this device",
        );
    };
    if let Some(refused) = devices_not_admitted(auth) {
        return refused;
    }
    let Some(user_code) = typed_user_code(&decision.user_code) else {
        return no_such_code();
    };
    let Some(database) = super::database(&state).await else {
        return server_error();
    };
    match answer(&database, &user_code, decision.approve.then_some(&own)).await {
        Ok(Some(client_id)) => {
            auth.throttle.forgive(&key, now);
            journal::record(
                &state,
                journal::Event::new(if decision.approve {
                    journal::Kind::DeviceApproved
                } else {
                    journal::Kind::DeviceDenied
                })
                .user(&own.user_id)
                .client(&client_id)
                .address(super::client_address(&auth.config, &headers, peer)),
            );
            (
                StatusCode::OK,
                [no_store()],
                axum::Json(json!({
                    "status": if decision.approve { "approved" } else { "denied" },
                })),
            )
                .into_response()
        }
        Ok(None) => no_such_code(),
        Err(error) => {
            tracing::error!(target: LOG, "a device code could not be answered: {error}");
            server_error()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_code_is_two_groups_of_four_from_the_alphabet() {
        for _ in 0..1_000 {
            let code = generate_user_code();
            assert!(is_valid_user_code(&code), "{code}");
            assert_eq!(code.len(), 9, "{code}");
            assert_eq!(&code[4..5], "-", "{code}");
            assert!(
                code.bytes()
                    .filter(|byte| *byte != b'-')
                    .all(|byte| USER_CODE_ALPHABET.contains(&byte)),
                "{code}"
            );
        }
    }

    #[test]
    fn the_alphabet_has_no_characters_a_person_would_confuse() {
        for confusable in *b"IO01" {
            assert!(!USER_CODE_ALPHABET.contains(&confusable));
        }
        let mut sorted = USER_CODE_ALPHABET.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 32, "every character once");
    }

    #[test]
    fn every_character_of_the_alphabet_is_drawn() {
        // 8 000 draws of 32 equally likely characters: missing one would take
        // a chance of about 32 · (31/32)^8000, which is no chance at all.
        let mut seen = std::collections::HashSet::new();
        for _ in 0..1_000 {
            seen.extend(generate_user_code().bytes().filter(|byte| *byte != b'-'));
        }
        assert_eq!(seen.len(), 32);
    }

    #[test]
    fn a_code_is_valid_only_in_the_form_it_is_shown() {
        assert!(is_valid_user_code("WDJB-MJHT"));
        for invalid in [
            "WDJBMJHT",
            "wdjb-mjht",
            "WDJB-MJH",
            "WDJB-MJHTX",
            "WDJ-BMJHT",
            "WDJB_MJHT",
            // Characters left out of the alphabet.
            "WDJB-MJH0",
            "IDJB-MJHT",
            "",
        ] {
            assert!(!is_valid_user_code(invalid), "{invalid}");
        }
    }

    #[test]
    fn a_code_is_compared_as_upper_case_letters_and_digits() {
        assert_eq!(normalize_user_code("WDJB-MJHT"), "WDJBMJHT");
        assert_eq!(normalize_user_code("wdjb-mjht"), "WDJBMJHT");
        assert_eq!(normalize_user_code("wdjbmjht"), "WDJBMJHT");
        assert_eq!(normalize_user_code(" wdjb mjht "), "WDJBMJHT");
        assert_eq!(typed_user_code("wdjbmjht").as_deref(), Some("WDJBMJHT"));
        assert_eq!(typed_user_code("Wdjb-Mjht").as_deref(), Some("WDJBMJHT"));
        // Normalized, but not a code: refused before the table is asked.
        assert_eq!(typed_user_code("wdjb-mjh0"), None);
        assert_eq!(typed_user_code("wdjb-mjh"), None);
        assert_eq!(typed_user_code(&"A".repeat(MAX_TYPED_LENGTH + 1)), None);
        // Letters of another script are alphanumeric, and still not a code.
        assert_eq!(typed_user_code("AÉÉÉB"), None);
        assert_eq!(typed_user_code("ЖЖЖЖ"), None);
        assert_eq!(displayed("WDJBMJHT"), "WDJB-MJHT");
    }

    #[test]
    fn a_device_code_is_stored_as_its_sha256_in_hex() {
        // SHA-256("abc"), the standard test vector.
        assert_eq!(
            hash_secret("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let stored = hash_secret("a-device-code");
        assert_eq!(stored.len(), 64);
        assert!(
            stored
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
    }
}
