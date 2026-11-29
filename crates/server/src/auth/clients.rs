//! `donat.auth_client`, `donat.auth_code`, `donat.auth_refresh_token`: what
//! the authorization server remembers between two requests of one exchange.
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
) -> Result<Client, tokio_postgres::Error> {
    let row = client
        .query_one(
            "insert into donat.auth_client (client_name, redirect_uris) values ($1, $2) \
             returning client_id::text, client_name, redirect_uris",
            &[&name, &redirect_uris],
        )
        .await?;
    Ok(Client {
        client_id: row.get(0),
        client_name: row.get(1),
        redirect_uris: row.get(2),
    })
}

/// The client with this id, if one registered under it.
pub async fn find(
    client: &deadpool_postgres::Client,
    client_id: &uuid::Uuid,
) -> Result<Option<Client>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "select client_id::text, client_name, redirect_uris from donat.auth_client \
             where client_id = $1::text::uuid",
            &[&client_id.to_string()],
        )
        .await?;
    Ok(row.map(|row| Client {
        client_id: row.get(0),
        client_name: row.get(1),
        redirect_uris: row.get(2),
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

/// Record a refresh token for one client acting for one person.
pub async fn issue_refresh_token(
    client: &deadpool_postgres::Client,
    token: &str,
    client_id: &str,
    user_id: &str,
    user_role: &str,
    session_issued_at: i64,
) -> Result<(), tokio_postgres::Error> {
    client
        .execute(
            "insert into donat.auth_refresh_token \
               (token_hash, client_id, user_id, user_role, session_issued_at) \
             values ($1, $2::text::uuid, $3, $4, $5)",
            &[
                &stored_form(token),
                &client_id,
                &user_id,
                &user_role,
                &session_issued_at,
            ],
        )
        .await?;
    Ok(())
}

/// What a refresh token stood for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refresh {
    pub client_id: String,
    pub user_id: String,
    pub user_role: String,
    /// When the session that approved the first of its line was issued; see
    /// [`Grant::session_issued_at`].
    pub session_issued_at: i64,
}

/// Redeem a refresh token: delete it, and answer with what it stood for.
/// Single-use, like a code — its successor is issued by the caller.
pub async fn redeem_refresh_token(
    client: &deadpool_postgres::Client,
    token: &str,
) -> Result<Option<Refresh>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            "delete from donat.auth_refresh_token where token_hash = $1 and expires_at > now() \
             returning client_id::text, user_id, user_role, session_issued_at",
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
        client_id: row.get(0),
        user_id: row.get(1),
        user_role: row.get(2),
        session_issued_at: row.get(3),
    }))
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
