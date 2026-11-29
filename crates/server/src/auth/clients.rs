//! `donat.auth_client`, `donat.auth_code`, `donat.auth_grant`,
//! `donat.auth_refresh_token`: what the authorization server remembers
//! between two requests of one exchange. The device grant's own table is
//! [`super::device`]'s.
//!
//! A code and a refresh token are stored as a SHA-256 of themselves, and each
//! is redeemed by the statement that deletes it — so reading the table
//! redeems nothing, and two requests presenting the same value cannot both
//! succeed.

use ring::digest::{SHA256, digest};

/// A client as it registered itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub client_id: String,
    pub client_name: Option<String>,
    pub redirect_uris: Vec<String>,
    /// The grants it registered for (RFC 7591 `grant_types`).
    pub grant_types: Vec<String>,
}

impl Client {
    /// Whether it registered for `grant_type`.
    pub fn may_use(&self, grant_type: &str) -> bool {
        self.grant_types.iter().any(|granted| granted == grant_type)
    }
}

/// The stored form of a code or a refresh token: its SHA-256, in hex.
///
/// Unsalted on purpose. These are 256 bits of randomness, not passwords —
/// there is nothing to guess that a salt would slow down, and the hash has to
/// be computable from the value alone to find the row.
pub fn stored_form(secret: &str) -> String {
    digest(&SHA256, secret.as_bytes())
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Record a client that registered itself.
pub async fn register(
    client: &deadpool_postgres::Client,
    name: Option<&str>,
    redirect_uris: &[String],
    grant_types: &[String],
) -> Result<Client, tokio_postgres::Error> {
    let row = client
        .query_one(
            "insert into donat.auth_client (client_name, redirect_uris, grant_types) \
             values ($1, $2, $3) \
             returning client_id::text, client_name, redirect_uris, grant_types",
            &[&name, &redirect_uris, &grant_types],
        )
        .await?;
    Ok(Client {
        client_id: row.get(0),
        client_name: row.get(1),
        redirect_uris: row.get(2),
        grant_types: row.get(3),
    })
}

/// The client with this id, if one registered under it.
pub async fn find(
    client: &deadpool_postgres::Client,
    client_id: &uuid::Uuid,
) -> Result<Option<Client>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "select client_id::text, client_name, redirect_uris, grant_types \
             from donat.auth_client where client_id = $1::text::uuid",
            &[&client_id.to_string()],
        )
        .await?;
    Ok(row.map(|row| Client {
        client_id: row.get(0),
        client_name: row.get(1),
        redirect_uris: row.get(2),
        grant_types: row.get(3),
    }))
}

/// One approval, as the person's answer on the consent screen gives it.
pub struct Approval<'a> {
    pub client_id: &'a str,
    pub user_id: &'a str,
    /// The role the person held when they approved.
    pub user_role: &'a str,
    pub redirect_uri: &'a str,
    pub code_challenge: &'a str,
    /// When the session that approved was issued, in Unix seconds: the
    /// approval is as alive as that session.
    pub session_issued_at: i64,
}

/// Record one approval as a code that can be redeemed once, for a minute.
pub async fn issue_code(
    client: &deadpool_postgres::Client,
    code: &str,
    approval: &Approval<'_>,
) -> Result<(), tokio_postgres::Error> {
    client
        .execute(
            "insert into donat.auth_code \
               (code_hash, client_id, user_id, user_role, redirect_uri, code_challenge, \
                session_issued_at) \
             values ($1, $2::text::uuid, $3, $4, $5, $6, $7)",
            &[
                &stored_form(code),
                &approval.client_id,
                &approval.user_id,
                &approval.user_role,
                &approval.redirect_uri,
                &approval.code_challenge,
                &approval.session_issued_at,
            ],
        )
        .await?;
    Ok(())
}

/// What an approval recorded, read back by the exchange that redeems it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub client_id: String,
    pub user_id: String,
    pub user_role: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    /// When the session that approved was issued, in Unix seconds. A grant is
    /// as alive as that session: it is carried from the code to every refresh
    /// token that descends from it, and a grant whose session has been ended
    /// redeems nothing — however recently the row holding it was written.
    pub session_issued_at: i64,
}

/// Redeem a code: delete it, and answer with what it stood for.
///
/// `None` for a code that does not exist, was already redeemed, or expired.
/// The deletion is the redemption, so whatever the caller goes on to decide —
/// the wrong client, the wrong verifier — the code is spent: a code somebody
/// tried and failed to use is not left lying around for a second try.
pub async fn redeem_code(
    client: &deadpool_postgres::Client,
    code: &str,
) -> Result<Option<Grant>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "delete from donat.auth_code where code_hash = $1 and expires_at > now() \
             returning client_id::text, user_id, user_role, redirect_uri, code_challenge, \
                       session_issued_at",
            &[&stored_form(code)],
        )
        .await?;
    // Expired codes nobody redeemed are swept by whoever comes next.
    client
        .execute("delete from donat.auth_code where expires_at <= now()", &[])
        .await?;
    Ok(row.map(|row| Grant {
        client_id: row.get(0),
        user_id: row.get(1),
        user_role: row.get(2),
        redirect_uri: row.get(3),
        code_challenge: row.get(4),
        session_issued_at: row.get(5),
    }))
}

/// Record a connection: one approval, redeemed. Answers its id, which every
/// refresh token in its line and every session issued under it carries.
///
/// `None` when the approval no longer stands against the person's row as it
/// is when the connection would be written: blocked, another role, or the
/// session that approved issued before the row's sessions were last ended.
/// The caller read the row a moment before and found it agreeing; this is
/// the same rule held in the statement that writes, with the row locked, so a
/// password change committed in between refuses the connection instead of
/// being outlived by it — the trigger that change fired ran before this row
/// existed, and could not end it. (See `keys::ASKING_SESSION_STANDS`.)
///
/// The person's connections that can no longer be renewed are swept on the
/// way ([`sweep_stale_grants`]).
pub async fn create_grant(
    client: &tokio_postgres::Client,
    approval: &Approval<'_>,
) -> Result<Option<String>, tokio_postgres::Error> {
    sweep_stale_grants(client, approval.user_id).await?;
    let row = client
        .query_opt(
            "with person as ( \
               select user_id from donat.auth_user \
               where user_id = $2 and not blocked and user_role = $3 \
                 and floor(extract(epoch from sessions_valid_after))::bigint + 1 <= $5 \
               for share \
             ) \
             insert into donat.auth_grant \
               (client_id, user_id, user_role, redirect_uri, session_issued_at) \
             select $1::text::uuid, user_id, $3, $4, $5 from person \
             returning grant_id::text",
            &[
                &approval.client_id,
                &approval.user_id,
                &approval.user_role,
                &approval.redirect_uri,
                &approval.session_issued_at,
            ],
        )
        .await?;
    Ok(row.map(|row| row.get(0)))
}

/// How long a connection nothing can renew is kept after it was last used.
/// A refresh token lives thirty days from when it was handed over, so a
/// connection last renewed longer ago than this holds none that still works.
const STALE_AFTER: &str = "30 days";

/// Delete `user_id`'s connections that can no longer be renewed: no refresh
/// token of theirs is still good, and they were last used more than
/// [`STALE_AFTER`] ago. Such a connection issued its last session long ago and
/// can issue no other; listing it would show the person something that is
/// already over.
pub async fn sweep_stale_grants(
    client: &tokio_postgres::Client,
    user_id: &str,
) -> Result<u64, tokio_postgres::Error> {
    client
        .execute(
            &format!(
                "delete from donat.auth_grant g \
                 where g.user_id = $1 and g.last_used_at < now() - interval '{STALE_AFTER}' \
                   and not exists ( \
                     select 1 from donat.auth_refresh_token t \
                     where t.grant_id = g.grant_id and t.expires_at > now())"
            ),
            &[&user_id],
        )
        .await
}

/// Record a refresh token in a connection's line.
pub async fn issue_refresh_token(
    client: &deadpool_postgres::Client,
    token: &str,
    grant_id: &str,
) -> Result<(), tokio_postgres::Error> {
    client
        .execute(
            "insert into donat.auth_refresh_token (token_hash, grant_id) \
             values ($1, $2::text::uuid)",
            &[&stored_form(token), &grant_id],
        )
        .await?;
    Ok(())
}

/// What a refresh token stood for: its connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refresh {
    pub grant_id: String,
    pub client_id: String,
    pub user_id: String,
    pub user_role: String,
    /// When the session that approved the connection was issued; see
    /// [`Grant::session_issued_at`].
    pub session_issued_at: i64,
    /// Where the approval was answered, or nothing for a device: what a
    /// deployment's list of admitted clients is held against at renewal.
    pub redirect_uri: String,
}

/// Redeem a refresh token: delete it, note that its connection was used, and
/// answer with what the connection stands for. Single-use, like a code — its
/// successor is issued by the caller.
///
/// A token already redeemed is simply not found, and refuses only itself: two
/// windows of one client share a stored token, and the one that renews second
/// presents what the first already rotated before it recovers from the shared
/// copy. Ending the connection over that would sign the person out of every
/// window. A connection ends when it is revoked, not when it is replayed.
pub async fn redeem_refresh_token(
    client: &deadpool_postgres::Client,
    token: &str,
) -> Result<Option<Refresh>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "with spent as ( \
               delete from donat.auth_refresh_token \
               where token_hash = $1 and expires_at > now() returning grant_id \
             ) \
             update donat.auth_grant g set last_used_at = now() from spent \
             where g.grant_id = spent.grant_id \
             returning g.grant_id::text, g.client_id::text, g.user_id, g.user_role, \
                       g.session_issued_at, g.redirect_uri",
            &[&stored_form(token)],
        )
        .await?;
    client
        .execute(
            "delete from donat.auth_refresh_token where expires_at <= now()",
            &[],
        )
        .await?;
    Ok(row.map(|row| Refresh {
        grant_id: row.get(0),
        client_id: row.get(1),
        user_id: row.get(2),
        user_role: row.get(3),
        session_issued_at: row.get(4),
        redirect_uri: row.get(5),
    }))
}

/// Whether a connection still stands.
pub async fn grant_stands(
    client: &deadpool_postgres::Client,
    grant_id: &str,
) -> Result<bool, tokio_postgres::Error> {
    let Ok(grant_id) = grant_id.parse::<uuid::Uuid>() else {
        return Ok(false);
    };
    let row = client
        .query_one(
            "select exists (select 1 from donat.auth_grant where grant_id = $1::text::uuid)",
            &[&grant_id.to_string()],
        )
        .await?;
    Ok(row.get(0))
}

/// A connection that was just ended: which, and whose it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub grant_id: String,
    pub user_id: String,
}

/// End the connection a refresh token belongs to, if it belongs to
/// `client_id`. Answers the connection it ended, for the caller to forget and
/// journal — never for the client to be told.
pub async fn revoke_by_refresh_token(
    client: &deadpool_postgres::Client,
    token: &str,
    client_id: &str,
) -> Result<Option<Ended>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "delete from donat.auth_grant g using donat.auth_refresh_token t \
             where t.token_hash = $1 and g.grant_id = t.grant_id \
               and g.client_id = $2::text::uuid \
             returning g.grant_id::text, g.user_id",
            &[&stored_form(token), &client_id],
        )
        .await?;
    Ok(row.map(|row| Ended {
        grant_id: row.get(0),
        user_id: row.get(1),
    }))
}

/// End a connection by its id, if it belongs to `client_id`.
pub async fn revoke_grant(
    client: &deadpool_postgres::Client,
    grant_id: &str,
    client_id: &str,
) -> Result<Option<Ended>, tokio_postgres::Error> {
    let Ok(grant_id) = grant_id.parse::<uuid::Uuid>() else {
        return Ok(None);
    };
    let row = client
        .query_opt(
            "delete from donat.auth_grant \
             where grant_id = $1::text::uuid and client_id = $2::text::uuid \
             returning grant_id::text, user_id",
            &[&grant_id.to_string(), &client_id],
        )
        .await?;
    Ok(row.map(|row| Ended {
        grant_id: row.get(0),
        user_id: row.get(1),
    }))
}

/// One of a person's connections, as their account shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub grant_id: String,
    pub client_name: Option<String>,
    pub redirect_uri: String,
    /// RFC 3339, UTC.
    pub connected_at: String,
    pub last_used_at: String,
}

/// The connections `user_id` holds, newest first — once those that can no
/// longer be renewed are swept ([`sweep_stale_grants`]).
pub async fn connections(
    client: &deadpool_postgres::Client,
    user_id: &str,
) -> Result<Vec<Connection>, tokio_postgres::Error> {
    sweep_stale_grants(client, user_id).await?;
    let rows = client
        .query(
            "select g.grant_id::text, c.client_name, g.redirect_uri, \
                    to_char(g.created_at at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'), \
                    to_char(g.last_used_at at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
             from donat.auth_grant g join donat.auth_client c using (client_id) \
             where g.user_id = $1 order by g.created_at desc",
            &[&user_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| Connection {
            grant_id: row.get(0),
            client_name: row.get(1),
            redirect_uri: row.get(2),
            connected_at: row.get(3),
            last_used_at: row.get(4),
        })
        .collect())
}

/// End one of `user_id`'s connections, answering the application it was
/// with. `None` when there is no such connection of theirs.
pub async fn end_connection(
    client: &deadpool_postgres::Client,
    grant_id: &str,
    user_id: &str,
) -> Result<Option<String>, tokio_postgres::Error> {
    let Ok(grant_id) = grant_id.parse::<uuid::Uuid>() else {
        return Ok(None);
    };
    let row = client
        .query_opt(
            "delete from donat.auth_grant where grant_id = $1::text::uuid and user_id = $2 \
             returning client_id::text",
            &[&grant_id.to_string(), &user_id],
        )
        .await?;
    Ok(row.map(|row| row.get(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_stored_as_its_sha256_and_never_as_itself() {
        // SHA-256("abc"), the standard test vector.
        assert_eq!(
            stored_form("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_ne!(stored_form("a-code"), stored_form("another-code"));
        assert!(!stored_form("a-code").contains("a-code"));
    }
}
