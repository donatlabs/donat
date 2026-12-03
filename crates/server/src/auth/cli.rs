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
//!
//! An access key for a service account — a row with a role and no password,
//! which `user` creates — is issued here too ([`key`]), for the same reason:
//! issuing a key for somebody else over HTTP would be a management API. The
//! key is signed with the deployment's session key and names its public URL
//! as the issuer, so this command needs the same `DONAT_AUTH_*` settings the
//! serving engine has.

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
    expires_in: Option<&str>,
) -> Result<Invited> {
    let email = normalized(email)?;
    let expires_in_seconds = expires_in.map(parse_expires_in).transpose()?;
    let mut client = connect(database_url).await?;
    let (user_id, invitation) = super::users::invite(
        &mut client,
        &email,
        role,
        user_id,
        tenant,
        expires_in_seconds,
    )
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

/// What `donat auth key` issued, for printing.
#[derive(Debug, PartialEq, Eq)]
pub struct IssuedKey {
    pub user_id: String,
    pub key_id: String,
    /// The key itself — shown once, and not kept anywhere.
    pub key: String,
    /// RFC 3339, UTC.
    pub expires_at: String,
}

/// The one row an address names, for a command that acts on it.
async fn the_user(client: &tokio_postgres::Client, email: &str) -> Result<super::users::User> {
    let mut rows = super::users::by_email(client, email)
        .await
        .map_err(|error| anyhow::anyhow!("{error}"))
        .with_context(|| format!("looking the user up ({SCHEMA_HINT})"))?;
    match rows.len() {
        0 => bail!("nobody has the address `{email}`; create them with `donat auth user`"),
        1 => Ok(rows.remove(0)),
        // Several rows may share an address as long as at most one of them
        // has a password. Acting on "the" row would be a guess.
        n => bail!("{n} users have the address `{email}`; this command will not guess which"),
    }
}

/// What `donat auth key` does when the row already has a live key of the
/// name asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenNamed {
    /// Refuse: the default, so a name is never reused by accident.
    Refuse,
    /// Issue nothing and succeed (`--if-missing`). The key in use is not
    /// shown again: it is kept nowhere.
    Keep,
    /// Revoke it, and the rotated one in its grace period, then issue a new
    /// one (`--replace`).
    Replace,
}

/// Issue an access key for the row with this address: a session of theirs,
/// for the role the row holds, that a program presents as a bearer.
///
/// For a service account — a row with a role and no password — that a script,
/// CI or an agent acts as. The row must hold a role, and that role must be one
/// the serving metadata declares when the key is used, or the key is refused
/// like any session for it.
///
/// `tenancy` is what the metadata says about tenancy: `Some(Some(variable))`,
/// the session variable `tenancy.yaml` scopes on; `Some(None)`, a deployment
/// without tenancy; `None`, metadata not read. With metadata not read, a row
/// that belongs to a tenant gets no key: the key could not carry the tenant
/// where the permissions read it.
pub async fn key(
    database_url: &str,
    config: &super::AuthConfig,
    email: &str,
    name: &str,
    expires_in_days: Option<i64>,
    tenancy: Option<Option<&str>>,
    when_named: WhenNamed,
) -> Result<Option<IssuedKey>> {
    let email = normalized(email)?;
    let Some(name) = super::keys::key_name(name) else {
        bail!(
            "a key needs a name of 1 to {} characters",
            super::keys::NAME_MAX
        );
    };
    let days = super::keys::lifetime_days(expires_in_days).map_err(anyhow::Error::msg)?;
    let client = connect(database_url).await?;
    let user = the_user(&client, &email).await?;
    if user.blocked {
        bail!("`{email}` is blocked; a key for them would be refused");
    }
    let Some(role) = user.user_role.clone() else {
        bail!(
            "`{email}` has no role, so there is nothing a key could carry; give them one with `donat auth user --role`"
        );
    };
    let tenancy_variable = match (&user.tenant_id, tenancy) {
        (Some(_), None) => bail!(
            "`{email}` belongs to a tenant; pass --metadata-dir so the key carries the tenant \
             under the variable tenancy.yaml scopes on"
        ),
        (_, Some(variable)) => variable,
        (None, None) => None,
    };
    let issued_at = super::issue_time(&user);
    let expires_at = issued_at + days * 86_400;
    // Nobody's session asks here; the row just read stands in for one, so a
    // change committed since — blocked, another role, sessions ended — still
    // refuses the key rather than being outlived by it.
    let asking = i64::try_from(issued_at).unwrap_or(i64::MAX);
    // A key of this name that has expired is no live key, though its row
    // keeps the name until it is revoked: revoke it, so the name is free.
    // Replacing a live one and issuing its successor is one transaction: a
    // failure between them leaves the old key working, not nothing at all.
    client
        .batch_execute("begin")
        .await
        .with_context(|| format!("recording the key ({SCHEMA_HINT})"))?;
    client
        .execute(
            "update donat.auth_key set revoke_at = now() \
             where user_id = $1 and name = $2 and revoke_at is null and expires_at <= now()",
            &[&user.user_id, &name],
        )
        .await
        .with_context(|| format!("retiring an expired key of that name ({SCHEMA_HINT})"))?;
    if when_named == WhenNamed::Replace {
        super::keys::revoke_by_name(&client, &user.user_id, &name)
            .await
            .with_context(|| format!("revoking the key it replaces ({SCHEMA_HINT})"))?;
    }
    let issued = super::keys::issue(
        &client,
        &user.user_id,
        &name,
        &role,
        issued_at,
        expires_at,
        asking,
    )
    .await
    .with_context(|| format!("recording the key ({SCHEMA_HINT})"));
    let ended = if matches!(issued, Ok(super::keys::Issue::Created(_))) {
        "commit"
    } else {
        "rollback"
    };
    client
        .batch_execute(ended)
        .await
        .with_context(|| format!("recording the key ({SCHEMA_HINT})"))?;
    let created = match issued? {
        super::keys::Issue::Created(created) => created,
        super::keys::Issue::NameTaken if when_named == WhenNamed::Keep => return Ok(None),
        super::keys::Issue::NameTaken => bail!(
            "`{email}` already has a live key named `{name}`; revoke it with `donat auth revoke-key`, \
             pass --replace or --if-missing, or choose another name"
        ),
        super::keys::Issue::SessionEnded => bail!(
            "`{email}` changed while the key was being issued (blocked, given another role, or \
             their sessions ended); run the command again"
        ),
    };
    let key = super::session::mint_key(
        config,
        &user,
        &role,
        tenancy_variable,
        issued_at,
        &super::session::Key {
            id: &created.key_id,
            expires_at,
        },
    );
    Ok(Some(IssuedKey {
        user_id: user.user_id,
        key_id: created.key_id,
        key,
        expires_at: created.expires_at,
    }))
}

/// Revoke the row's keys of this name now: the live one, and a rotated one
/// still in its grace period. A serving replica that checked the key in the
/// last few seconds learns it when it next looks — within the few seconds it
/// remembers a key for.
pub async fn revoke_key(database_url: &str, email: &str, name: &str) -> Result<String> {
    let email = normalized(email)?;
    let client = connect(database_url).await?;
    let user = the_user(&client, &email).await?;
    let revoked = super::keys::revoke_by_name(&client, &user.user_id, name.trim())
        .await
        .with_context(|| format!("revoking the key ({SCHEMA_HINT})"))?;
    if revoked == 0 {
        bail!("`{email}` has no live key named `{}`", name.trim());
    }
    Ok(user.user_id)
}

/// Block or unblock a user. A blocked row signs nobody in, and every session,
/// key and connected application it held is ended — within the few seconds a
/// serving replica remembers one for. Nothing is deleted, but unblocking does
/// not bring back what the block ended: the person signs in again, and a key
/// is issued again.
pub async fn set_blocked(database_url: &str, email: &str, blocked: bool) -> Result<String> {
    let email = normalized(email)?;
    let client = connect(database_url).await?;
    let user = the_user(&client, &email).await?;
    client
        .execute(
            "update donat.auth_user set blocked = $2 where user_id = $1",
            &[&user.user_id, &blocked],
        )
        .await
        .with_context(|| format!("blocking the user ({SCHEMA_HINT})"))?;
    Ok(user.user_id)
}

/// Delete a user and everything of the engine's login that hangs off the
/// row — sessions, keys, devices, grants, connected applications. `confirm`
/// must repeat the address. What else the deployment keeps about the person
/// (an agent's memory, approvals) is removed by its own command, under the
/// user id this returns.
pub async fn delete(database_url: &str, email: &str, confirm: &str) -> Result<String> {
    let email = normalized(email)?;
    if normalized(confirm).ok().as_deref() != Some(email.as_str()) {
        bail!("--confirm must repeat the address `{email}`: deleting a person cannot be undone");
    }
    let client = connect(database_url).await?;
    let user = the_user(&client, &email).await?;
    client
        .execute(
            "delete from donat.auth_user where user_id = $1",
            &[&user.user_id],
        )
        .await
        .with_context(|| format!("deleting the user ({SCHEMA_HINT})"))?;
    Ok(user.user_id)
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

/// `--expires-in`: `"1h"`, `"30m"`, `"45s"`, `"7d"`, or a bare number of
/// seconds — at least a minute, at most ninety days.
fn parse_expires_in(raw: &str) -> Result<u64> {
    let raw = raw.trim();
    let (digits, unit) = match raw.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((index, _)) => raw.split_at(index),
        None => (raw, "s"),
    };
    let amount: u64 = digits.parse().map_err(|_| {
        anyhow::anyhow!(
            "--expires-in {raw:?}: expected a number and a unit, such as `1h`, `30m` or `7d`"
        )
    })?;
    let multiplier = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        other => anyhow::bail!("--expires-in {raw:?}: unknown unit `{other}`; use s, m, h or d"),
    };
    // A number too large to multiply is outside the bounds, not wrapped back into them.
    let seconds = amount.saturating_mul(multiplier);
    if !(60..=90 * 24 * 60 * 60).contains(&seconds) {
        anyhow::bail!("--expires-in {raw:?}: a link lasts between a minute and ninety days");
    }
    Ok(seconds)
}

#[cfg(test)]
mod expires_in_tests {
    use super::parse_expires_in;

    #[test]
    fn a_life_is_a_number_and_a_unit_within_bounds() {
        assert_eq!(parse_expires_in("1h").unwrap(), 3_600);
        assert_eq!(parse_expires_in(" 30m ").unwrap(), 1_800);
        assert_eq!(parse_expires_in("90d").unwrap(), 90 * 86_400);
        assert_eq!(parse_expires_in("120").unwrap(), 120);
        for bad in ["", "1w", "h", "30", "91d", "-1h", "213503982334601d"] {
            assert!(parse_expires_in(bad).is_err(), "{bad:?} must be refused");
        }
    }
}
