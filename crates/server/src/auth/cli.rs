//! `donat auth …` — the deploy-time side of the login.
//!
//! Somebody has to be first. A deployment with a password login and nobody in
//! `donat.auth_user` has no operator to invite the others, and an HTTP route
//! that creates one would be a management API — the thing this engine does
//! not have. So the first person is created here, by whoever already has the
//! database access every other deploy-time step requires (`migrate`,
//! `connector authorize`), and the engine that serves requests never grows a
//! way to do it.
//!
//! Neither command takes a password as an argument: an argument is in a shell
//! history and a process list.

use anyhow::{Context, Result, bail};

use super::password;

async fn connect(database_url: &str) -> Result<tokio_postgres::Client> {
    let (client, connection) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to the database")?;
    tokio::spawn(async move {
        if let Err(error) = connection.await {
            tracing::error!("database connection ended: {error}");
        }
    });
    Ok(client)
}

fn normalized(email: &str) -> Result<String> {
    match super::claims::email_address(email) {
        Some(email) => Ok(email),
        None => bail!("`{}` is not an email address", email.trim()),
    }
}

/// What `donat auth invite` did, for printing.
#[derive(Debug, PartialEq, Eq)]
pub struct Invited {
    pub user_id: String,
    /// The invitation's id — the secret half of the link.
    pub invitation: String,
    /// The link to send, when the deployment's public URL is known.
    pub link: Option<String>,
}

/// The link an invitation is accepted at.
pub fn invitation_link(public_url: &str, invitation: &str) -> String {
    format!(
        "{}/invitation/{invitation}",
        public_url.trim_end_matches('/')
    )
}

const SCHEMA_HINT: &str = "is the engine's own schema applied? \
                           `donat migrate --migrations-dir <the engine's migrations>`";

/// Create the row for `email`, or find the one that is there. Idempotent:
/// what a stand's start-up runs on every start.
pub async fn user(
    database_url: &str,
    email: &str,
    role: Option<&str>,
    user_id: Option<&str>,
    tenant: Option<&str>,
) -> Result<String> {
    let email = normalized(email)?;
    let mut client = connect(database_url).await?;
    super::users::ensure_user(&mut client, &email, role, user_id, tenant)
        .await
        .with_context(|| format!("creating the user ({SCHEMA_HINT})"))
}

/// Create (or find) the row for `email` and an invitation to set its
/// password.
pub async fn invite(
    database_url: &str,
    email: &str,
    role: Option<&str>,
    user_id: Option<&str>,
    tenant: Option<&str>,
    public_url: Option<&str>,
) -> Result<Invited> {
    let email = normalized(email)?;
    let mut client = connect(database_url).await?;
    let (user_id, invitation) = super::users::invite(&mut client, &email, role, user_id, tenant)
        .await
        .with_context(|| format!("creating the invitation ({SCHEMA_HINT})"))?;
    let invitation = invitation.to_string();
    Ok(Invited {
        link: public_url.map(|url| invitation_link(url, &invitation)),
        user_id,
        invitation,
    })
}

/// Give the row for `email` a password, ending every session it holds.
///
/// For the first operator of a stand, and for somebody locked out. The row
/// must already exist — `invite` creates one.
///
/// Whoever runs this knows the password, so by default it is one the person
/// must change: their next sign-in is let in only as far as choosing their
/// own. `change_required: false` is for a password that already is the
/// person's own — a stand setting its operator's password from its own
/// environment on every start.
pub async fn set_password(
    database_url: &str,
    email: &str,
    new_password: &str,
    change_required: bool,
) -> Result<String> {
    let email = normalized(email)?;
    if new_password.chars().count() < 8 {
        bail!("the password must be at least 8 characters long");
    }
    if new_password.len() > super::config::PASSWORD_MAX_LENGTH {
        bail!("the password is too long");
    }
    let client = connect(database_url).await?;
    let rows = client
        .query(
            "select user_id from donat.auth_user where lower(user_email) = lower($1) \
             order by (password_hash is not null) desc, user_id",
            &[&email],
        )
        .await
        .context("looking the user up")?;
    let user_id: String = match rows.as_slice() {
        [] => bail!("nobody has the address `{email}`; create them with `donat auth user`"),
        [only] => only.get(0),
        // Several rows may share an address as long as at most one of them
        // has a password. Setting one on "the" row would be a guess.
        _ => bail!(
            "{} users have the address `{email}`; give one of them a password by accepting an \
             invitation instead",
            rows.len()
        ),
    };
    let hash = password::hash(new_password);
    client
        .execute(
            "update donat.auth_user set \
               password_hash = $2, sessions_valid_after = now(), \
               password_must_change = $3, last_breach_check_at = null, updated_at = now() \
             where user_id = $1",
            &[&user_id, &hash, &change_required],
        )
        .await
        .context("storing the password")?;
    Ok(user_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invitation_link_is_the_public_url_and_the_id() {
        assert_eq!(
            invitation_link("https://app.example.com/", "0b5c"),
            "https://app.example.com/invitation/0b5c"
        );
        assert_eq!(
            invitation_link("http://127.0.0.1:8080", "0b5c"),
            "http://127.0.0.1:8080/invitation/0b5c"
        );
    }

    #[test]
    fn an_address_is_lower_cased_and_must_look_like_one() {
        assert_eq!(
            normalized(" Ada@Example.Test ").expect("an address"),
            "ada@example.test"
        );
        assert!(normalized("ada").is_err());
    }
}
