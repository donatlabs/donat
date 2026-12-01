//! `donat.auth_user` and `donat.auth_invitation`: every statement the login
//! runs against them.
//!
//! Each public function is one decision made in one transaction — resolve a
//! single sign-on to a row, register somebody, accept an invitation — and
//! every failure here is a refused sign-in: a session is never issued for a
//! row that could not be read or written.
//!
//! The order a single sign-on looks for its row in:
//!
//! 1. the row already linked to this identity **of this provider**;
//! 2. a row whose `user_id` is this identifier and which nothing is linked to
//!    yet — somebody added by id before they first signed in;
//! 3. a row with the same address that nothing is linked to yet — somebody
//!    invited by email. Skipped when the provider says outright that the
//!    address is unverified; never matched against a row whose own address
//!    nobody verified (a self-registered one); and matched against a row that
//!    already has a password only when the provider positively says it
//!    verified the address.
//!
//! A row that is already linked to a *different* identity is never matched by
//! 2 or 3: an identity does not get to take a row over by sharing its name or
//! its address. The third rule's last clause is the same idea for accounts
//! that are in use: an address a provider merely repeats is enough to claim an
//! invitation nobody has taken up, and not enough to walk into an account
//! somebody signs in to.

use tokio_postgres::Row;

use super::claims::Identity;

/// What every read of a user selects. The eighth is the first second a
/// session for the row may be issued at — see
/// [`Standing::sessions_valid_after`]; the eleventh is whether the row's
/// password is due to be screened against breaches again at sign-in.
const COLUMNS: &str = "user_id, sso_user_id, user_email, user_alias, user_role, tenant_id, \
                       blocked, floor(extract(epoch from sessions_valid_after))::bigint + 1, \
                       sso_role, password_must_change, \
                       coalesce(last_breach_check_at <= now() - interval '1 day', true)";

/// The index of the column after [`COLUMNS`], where a read that also selects
/// the password hash finds it.
const HASH: usize = 11;

/// A row of `donat.auth_user`, as far as the login reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub user_id: String,
    pub sso_user_id: Option<String>,
    pub user_email: Option<String>,
    pub user_alias: Option<String>,
    pub user_role: Option<String>,
    pub tenant_id: Option<String>,
    pub blocked: bool,
    /// Unix seconds: a session for this row issued before this is refused,
    /// so one is never issued before it.
    pub sessions_valid_from: i64,
    /// The role the provider's answer resolved to at the last single sign-on.
    pub sso_role: Option<String>,
    /// The password is one somebody else knows — an operator set it, or it
    /// was found in a breach — and has to be changed before anything else.
    pub password_must_change: bool,
    /// The password was last screened against breaches at sign-in a day ago
    /// or more, or never.
    pub breach_recheck_due: bool,
}

impl User {
    fn from_row(row: &Row) -> Self {
        User {
            user_id: row.get(0),
            sso_user_id: row.get(1),
            user_email: row.get(2),
            user_alias: row.get(3),
            user_role: row.get(4),
            tenant_id: row.get(5),
            blocked: row.get(6),
            sessions_valid_from: row.get(7),
            sso_role: row.get(8),
            password_must_change: row.get(9),
            breach_recheck_due: row.get(10),
        }
    }

    /// The role somebody assigned to this row here, as opposed to one the
    /// provider gave it.
    ///
    /// A role the provider resolved is written to the row so that the session
    /// and the row agree — which would make it stick after the provider stops
    /// saying it. So a role equal to the provider's last answer is the
    /// provider's, and is not offered back as the row's own.
    pub fn assigned_role(&self) -> Option<&str> {
        match (&self.user_role, &self.sso_role) {
            (Some(role), Some(from_provider)) if role == from_provider => None,
            (role, _) => role.as_deref(),
        }
    }
}

/// What a single sign-on came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The person is this row, and their session is for this role.
    SignedIn { user: Box<User>, role: String },
    /// The person resolves to no role. Nothing was written.
    NoRole,
    /// The person's row is blocked. Nothing was written.
    Blocked,
}

#[derive(Debug)]
pub enum Error {
    Database(tokio_postgres::Error),
    /// The identity could be neither found nor inserted.
    Conflict,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Database(error) => write!(f, "{error}"),
            Error::Conflict => write!(f, "the identity could be neither found nor recorded"),
        }
    }
}

impl From<tokio_postgres::Error> for Error {
    fn from(error: tokio_postgres::Error) -> Self {
        Error::Database(error)
    }
}

fn is_unique_violation(error: &tokio_postgres::Error) -> bool {
    error.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION)
}

// ------------------------------------------------------------ single sign-on

/// What the provider resolved about one sign-in, beside who it is.
pub struct Decision<'a> {
    /// The provider this run was started with.
    pub provider: &'a str,
    /// The role the provider's own answer resolved to, if any.
    pub from_provider: Option<&'a str>,
}

/// Resolve `identity` to a row, decide its role, and record the sign-in.
///
/// `decide` is given the role somebody assigned to the row here (if there is
/// a row, and it holds one that is not merely the provider's last answer) and
/// answers with the role the session is for, or `None` to refuse. It is
/// called at most once, inside the transaction, so the role it sees is the
/// one the write is based on.
pub async fn sign_in(
    client: &mut deadpool_postgres::Client,
    identity: &Identity,
    decision: &Decision<'_>,
    decide: impl FnOnce(Option<&str>) -> Option<String>,
) -> Result<Outcome, Error> {
    let transaction = client.transaction().await?;

    let existing =
        match find_linked_or_unclaimed(&transaction, decision.provider, &identity.id).await? {
            Some(user) => Some(user),
            None => find_invited_by_email(&transaction, identity).await?,
        };
    if existing.as_ref().is_some_and(|user| user.blocked) {
        return Ok(Outcome::Blocked);
    }

    let Some(role) = decide(existing.as_ref().and_then(User::assigned_role)) else {
        // Dropping the transaction rolls it back; nothing was written anyway.
        return Ok(Outcome::NoRole);
    };

    let user = match existing {
        Some(user) => update(&transaction, &user, identity, decision, &role).await?,
        None => insert(&transaction, identity, decision, &role).await?,
    };
    transaction.commit().await?;
    Ok(Outcome::SignedIn {
        user: Box::new(user),
        role,
    })
}

/// Steps 1 and 2: the row linked to this identity of this provider, else the
/// unlinked row carrying the identifier as its `user_id`. Locked, so two
/// sign-ins of one person do not both decide to link or insert.
async fn find_linked_or_unclaimed(
    transaction: &deadpool_postgres::Transaction<'_>,
    provider: &str,
    sso_user_id: &str,
) -> Result<Option<User>, Error> {
    let row = transaction
        .query_opt(
            &format!(
                "select {COLUMNS} from donat.auth_user \
                 where (sso_provider = $1 and sso_user_id = $2) \
                    or (user_id = $2 and sso_user_id is null) \
                 order by (sso_user_id is not null) desc \
                 limit 1 for update"
            ),
            &[&provider, &sso_user_id],
        )
        .await?;
    Ok(row.as_ref().map(User::from_row))
}

/// Step 3: an unlinked row with the same, verified address.
async fn find_invited_by_email(
    transaction: &deadpool_postgres::Transaction<'_>,
    identity: &Identity,
) -> Result<Option<User>, Error> {
    let Some(email) = &identity.email else {
        return Ok(None);
    };
    // An explicit "not verified" from the provider blocks the match outright.
    if identity.email_verified == Some(false) {
        return Ok(None);
    }
    // A provider that says nothing about verification is one the deployment
    // chose to trust with addresses when it configured it — enough to claim
    // an invitation nobody has taken up. An account somebody already signs in
    // to with a password takes a positive statement.
    let positively_verified = identity.email_verified == Some(true);
    let row = transaction
        .query_opt(
            &format!(
                "select {COLUMNS} from donat.auth_user \
                 where lower(user_email) = lower($1) and sso_user_id is null and email_verified \
                   and (password_hash is null or $2) \
                 order by user_id limit 1 for update"
            ),
            &[email, &positively_verified],
        )
        .await?;
    Ok(row.as_ref().map(User::from_row))
}

/// Whether somebody other than `user_id` already holds `email`.
async fn email_is_somebody_elses(
    transaction: &deadpool_postgres::Transaction<'_>,
    email: &str,
    user_id: &str,
) -> Result<bool, Error> {
    let row = transaction
        .query_one(
            "select exists (select 1 from donat.auth_user \
             where lower(user_email) = lower($1) and user_id <> $2)",
            &[&email, &user_id],
        )
        .await?;
    Ok(row.get(0))
}

/// The address a provider's answer may put on a row: the one it gave, unless
/// it said outright that it has not verified it. An address nobody stands
/// behind is not recorded at all — recorded, it would sit in the way of the
/// person who really owns it.
fn recordable_email(identity: &Identity) -> Option<&str> {
    match identity.email_verified {
        Some(false) => None,
        _ => identity.email.as_deref(),
    }
}

/// Record a single sign-on on a row that already exists.
///
/// The link is set if it was missing. The address follows the provider unless
/// the provider gave none it stands behind or somebody else holds it. The
/// name is filled only while it is empty. The role is whatever was decided,
/// and what the provider itself resolved is noted beside it.
async fn update(
    transaction: &deadpool_postgres::Transaction<'_>,
    user: &User,
    identity: &Identity,
    decision: &Decision<'_>,
    role: &str,
) -> Result<User, Error> {
    let email = match recordable_email(identity) {
        None => user.user_email.clone(),
        Some(email) if user.user_email.as_deref() == Some(email) => Some(email.to_string()),
        Some(email) => {
            if email_is_somebody_elses(transaction, email, &user.user_id).await? {
                user.user_email.clone()
            } else {
                Some(email.to_string())
            }
        }
    };
    let row = transaction
        .query_one(
            &format!(
                "update donat.auth_user set \
                   sso_provider = coalesce(sso_provider, $2), \
                   sso_user_id = coalesce(sso_user_id, $3), \
                   user_email = $4, \
                   user_alias = coalesce(nullif(user_alias, ''), $5), \
                   user_role = $6, \
                   sso_role = $7, \
                   updated_at = now() \
                 where user_id = $1 \
                 returning {COLUMNS}"
            ),
            &[
                &user.user_id,
                &decision.provider,
                &identity.id,
                &email,
                &identity.alias,
                &role,
                &decision.from_provider,
            ],
        )
        .await?;
    Ok(User::from_row(&row))
}

/// Create the row for somebody seen for the first time.
///
/// Their `user_id` starts out as the provider's identifier — unless that
/// name is taken by a row which is somebody else, in which case they get a
/// generated one: two providers issuing the same identifier are two people.
async fn insert(
    transaction: &deadpool_postgres::Transaction<'_>,
    identity: &Identity,
    decision: &Decision<'_>,
    role: &str,
) -> Result<User, Error> {
    let email = match recordable_email(identity) {
        Some(email) => {
            if email_is_somebody_elses(transaction, email, &identity.id).await? {
                None
            } else {
                Some(email.to_string())
            }
        }
        None => None,
    };
    let metadata = serde_json::json!({ "auth_provider": decision.provider }).to_string();
    let statement = |user_id: &str| {
        format!(
            "insert into donat.auth_user \
               (user_id, sso_provider, sso_user_id, user_email, user_alias, user_role, sso_role, \
                metadata) \
             values ({user_id}, $1, $2, $3, $4, $5, $6, $7::text::jsonb) \
             on conflict do nothing \
             returning {COLUMNS}"
        )
    };
    let parameters: [&(dyn tokio_postgres::types::ToSql + Sync); 7] = [
        &decision.provider,
        &identity.id,
        &email,
        &identity.alias,
        &role,
        &decision.from_provider,
        &metadata,
    ];
    if let Some(row) = transaction.query_opt(&statement("$2"), &parameters).await? {
        return Ok(User::from_row(&row));
    }
    // Nothing was inserted. Either this same person signed in twice at once
    // and their row is there now, or the identifier is the `user_id` of a row
    // that is somebody else.
    if let Some(user) =
        find_linked_or_unclaimed(transaction, decision.provider, &identity.id).await?
    {
        if user.blocked {
            return Err(Error::Conflict);
        }
        return update(transaction, &user, identity, decision, role).await;
    }
    match transaction
        .query_opt(&statement("gen_random_uuid()::text"), &parameters)
        .await?
    {
        Some(row) => Ok(User::from_row(&row)),
        None => Err(Error::Conflict),
    }
}

// ------------------------------------------------------------------ password

/// The row a password login is checked against: the one row with this address
/// that has a password at all.
pub async fn find_for_password(
    client: &deadpool_postgres::Client,
    email: &str,
) -> Result<Option<(User, String)>, Error> {
    let row = client
        .query_opt(
            &format!(
                "select {COLUMNS}, password_hash from donat.auth_user \
                 where lower(user_email) = lower($1) and password_hash is not null"
            ),
            &[&email],
        )
        .await?;
    Ok(row.map(|row| (User::from_row(&row), row.get(HASH))))
}

/// The row again, if it still holds the hash a password was just checked
/// against.
///
/// Checking a password takes a moment, and the row can change in it: the
/// password replaced, the sessions ended. A session is issued for the row as
/// it is *after* the check — and for nobody, when the hash that was proven is
/// no longer the row's.
pub async fn reread_after_verification(
    client: &deadpool_postgres::Client,
    user_id: &str,
    verified_hash: &str,
) -> Result<Option<User>, Error> {
    let row = client
        .query_opt(
            &format!(
                "select {COLUMNS} from donat.auth_user \
                 where user_id = $1 and password_hash = $2"
            ),
            &[&user_id, &verified_hash],
        )
        .await?;
    Ok(row.as_ref().map(User::from_row))
}

/// One row by id, with its password hash when it has one.
pub async fn find_by_id(
    client: &deadpool_postgres::Client,
    user_id: &str,
) -> Result<Option<(User, Option<String>)>, Error> {
    let row = client
        .query_opt(
            &format!("select {COLUMNS}, password_hash from donat.auth_user where user_id = $1"),
            &[&user_id],
        )
        .await?;
    Ok(row.map(|row| (User::from_row(&row), row.get(HASH))))
}

/// Every row with this address, the one with a password first.
///
/// For the deploy-time commands that act on "the user with this address":
/// several rows may share one as long as at most one has a password, and a
/// command that would have to guess between them says so instead.
pub async fn by_email(client: &tokio_postgres::Client, email: &str) -> Result<Vec<User>, Error> {
    let rows = client
        .query(
            &format!(
                "select {COLUMNS} from donat.auth_user where lower(user_email) = lower($1) \
                 order by (password_hash is not null) desc, user_id"
            ),
            &[&email],
        )
        .await?;
    Ok(rows.iter().map(User::from_row).collect())
}

/// What registering somebody came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Registration {
    Registered(Box<User>),
    /// A row already holds this address — whether or not it has a password.
    /// Registering beside it would make two people of one address.
    EmailTaken,
}

/// Create a row for somebody who registered themselves.
///
/// Its address is unverified: nobody has checked that the person who typed it
/// reads mail there, so it is never matched by a single sign-on and never
/// adopted by a deploy-time command.
pub async fn register(
    client: &mut deadpool_postgres::Client,
    email: &str,
    alias: Option<&str>,
    role: &str,
    password_hash: &str,
) -> Result<Registration, Error> {
    let transaction = client.transaction().await?;
    // Serialise registrations of one address: the uniqueness that matters
    // here ("no row at all holds it") is wider than any index.
    transaction
        .execute(
            "select pg_advisory_xact_lock(hashtextextended(lower($1), 0))",
            &[&email],
        )
        .await?;
    let taken: bool = transaction
        .query_one(
            "select exists (select 1 from donat.auth_user where lower(user_email) = lower($1))",
            &[&email],
        )
        .await?
        .get(0);
    if taken {
        return Ok(Registration::EmailTaken);
    }
    let row = transaction
        .query_one(
            &format!(
                "insert into donat.auth_user \
                   (user_email, email_verified, user_alias, user_role, password_hash, metadata) \
                 values ($1, false, $2, $3, $4, '{{\"auth_provider\": \"signup\"}}'::jsonb) \
                 returning {COLUMNS}"
            ),
            &[&email, &alias, &role, &password_hash],
        )
        .await?;
    transaction.commit().await?;
    Ok(Registration::Registered(Box::new(User::from_row(&row))))
}

/// Replace somebody's password, and end every session issued before now.
///
/// The person chose it, so it is no longer one they must change; and it is a
/// new password, so it has not been screened at sign-in yet.
///
/// Answers with the first second sessions are valid from again (see
/// [`Standing::sessions_valid_after`]), as the database's clock has it, so
/// the caller can issue the one session that should survive — the one
/// changing the password — without depending on two clocks agreeing. `None`
/// when the row is gone.
pub async fn set_password(
    client: &deadpool_postgres::Client,
    user_id: &str,
    password_hash: &str,
) -> Result<Option<i64>, Error> {
    let row = client
        .query_opt(
            "update donat.auth_user set \
               password_hash = $2, sessions_valid_after = clock_timestamp(), \
               password_must_change = false, last_breach_check_at = null, updated_at = now() \
             where user_id = $1 \
             returning floor(extract(epoch from sessions_valid_after))::bigint + 1",
            &[&user_id, &password_hash],
        )
        .await?;
    Ok(row.map(|row| row.get(0)))
}

/// End every session the row holds, wherever it is held.
pub async fn end_sessions(client: &deadpool_postgres::Client, user_id: &str) -> Result<(), Error> {
    client
        .execute(
            "update donat.auth_user set sessions_valid_after = clock_timestamp(), updated_at = now() \
             where user_id = $1",
            &[&user_id],
        )
        .await?;
    Ok(())
}

/// Record that the row's password was screened against breaches at sign-in,
/// and — when it was found in one — that it must now be changed.
///
/// `password_hash` is the hash that was proven: a password replaced while the
/// screening ran is a different password, and what was found about the old
/// one is not written onto it.
pub async fn record_breach_screening(
    client: &deadpool_postgres::Client,
    user_id: &str,
    password_hash: &str,
    breached: bool,
) -> Result<(), Error> {
    client
        .execute(
            "update donat.auth_user set \
               last_breach_check_at = now(), \
               password_must_change = password_must_change or $3 \
             where user_id = $1 and password_hash = $2",
            &[&user_id, &password_hash, &breached],
        )
        .await?;
    Ok(())
}

// --------------------------------------------------------------- invitations

/// An invitation that can still be accepted, and whose row it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub user: User,
    /// `invitation`, or `recovery` for a link the person asked for.
    pub purpose: String,
}

/// The open invitation with this id, if there is one.
///
/// Open also means the row's address is still the one the link was made for:
/// a link reaches whoever reads that mailbox, and a row whose address has
/// been changed since is not theirs to set a password on — or to be called
/// verified by.
pub async fn invitation(
    client: &deadpool_postgres::Client,
    id: &uuid::Uuid,
) -> Result<Option<Invitation>, Error> {
    let row = client
        .query_opt(
            &format!(
                "select {COLUMNS}, i.purpose from donat.auth_invitation i \
                 join donat.auth_user u using (user_id) \
                 where i.id = $1::text::uuid and i.accepted_at is null \
                   and i.expires_at > now() and not u.blocked \
                   and lower(u.user_email) is not distinct from lower(i.email)"
            ),
            &[&id.to_string()],
        )
        .await?;
    Ok(row.map(|row| Invitation {
        user: User::from_row(&row),
        purpose: row.get("purpose"),
    }))
}

/// Minutes between two recovery links for one account. Asking again sooner
/// records nothing: the link already sent is the answer.
const RECOVERY_SPACING_MINUTES: i32 = 5;
/// Recovery links one account is recorded in a day, whoever asks and whichever
/// replica they ask. Counted from the table, so it holds across all of them.
const RECOVERY_LINKS_A_DAY: i64 = 5;

/// Record a recovery link for whoever signs in with a password at `email`.
///
/// A recovery link is an invitation the person asked for themselves: the
/// same right — choose the password of one row, once — for an hour rather
/// than a week. It is recorded only for a row that already signs in with a
/// password and is not blocked; somebody who only ever signed in through a
/// provider is not handed a second way in by whoever can read their mail.
///
/// Anybody can ask about anybody's address, so what a stranger can do with
/// that is bounded here, in the table, where every replica agrees: nothing
/// within [`RECOVERY_SPACING_MINUTES`] of the last link, and no more than
/// [`RECOVERY_LINKS_A_DAY`] in a day. A link already sent is never withdrawn
/// by a later request — the stranger does not get to cancel the one the
/// person is about to use. Using any of them withdraws the rest.
///
/// Answers whose account a link was recorded for, if one was — for the
/// journal, written after the caller's answer was sent; the caller says the
/// same thing either way. The engine sends no mail — the row is the event, and a
/// deployment's own event trigger on `donat.auth_invitation` delivers it.
pub async fn start_recovery(
    client: &mut deadpool_postgres::Client,
    email: &str,
) -> Result<Option<String>, Error> {
    let transaction = client.transaction().await?;
    // The row is locked first, so two requests for one account take turns
    // and the second sees what the first recorded.
    let Some(target) = transaction
        .query_opt(
            "select user_id from donat.auth_user \
             where lower(user_email) = $1 and password_hash is not null and not blocked \
             for update",
            &[&email],
        )
        .await?
    else {
        return Ok(None);
    };
    let user_id: String = target.get(0);
    transaction
        .execute(
            "delete from donat.auth_invitation \
             where user_id = $1 and purpose = 'recovery' \
               and created_at <= now() - interval '1 day'",
            &[&user_id],
        )
        .await?;
    let recorded = transaction
        .execute(
            "insert into donat.auth_invitation (user_id, purpose, expires_at) \
             select $1::text, 'recovery', now() + interval '1 hour' \
             where not exists ( \
                     select 1 from donat.auth_invitation \
                     where user_id = $1 and purpose = 'recovery' \
                       and created_at > now() - make_interval(mins => $2)) \
               and (select count(*) from donat.auth_invitation \
                    where user_id = $1 and purpose = 'recovery') < $3",
            &[&user_id, &RECOVERY_SPACING_MINUTES, &RECOVERY_LINKS_A_DAY],
        )
        .await?;
    transaction.commit().await?;
    Ok((recorded > 0).then_some(user_id))
}

/// What accepting an invitation came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Acceptance {
    Accepted(Box<User>),
    /// The invitation is not open — unknown, used, expired, or for a blocked
    /// row.
    NotOpen,
    /// Another row already signs in with a password at this row's address, so
    /// this one cannot be given a password too.
    EmailTaken,
}

/// Accept an invitation: give its row a password, once.
///
/// One transaction spends the invitation, sets the password, ends every
/// session the row held and withdraws every other invitation still open for
/// it. So a link cannot be used twice even by two requests at once; whoever
/// held a session under the old password — or under none — no longer does;
/// and an older link that leaked cannot be used to set the password again.
pub async fn accept_invitation(
    client: &mut deadpool_postgres::Client,
    id: &uuid::Uuid,
    password_hash: &str,
    alias: Option<&str>,
) -> Result<Acceptance, Error> {
    let transaction = client.transaction().await?;
    let spent = transaction
        .query_opt(
            "update donat.auth_invitation i set accepted_at = now() \
             from donat.auth_user u \
             where u.user_id = i.user_id and i.id = $1::text::uuid and i.accepted_at is null \
               and i.expires_at > now() and not u.blocked \
               and lower(u.user_email) is not distinct from lower(i.email) \
             returning i.user_id",
            &[&id.to_string()],
        )
        .await?;
    let Some(spent) = spent else {
        return Ok(Acceptance::NotOpen);
    };
    let user_id: String = spent.get(0);
    transaction
        .execute(
            "delete from donat.auth_invitation where user_id = $1 and accepted_at is null",
            &[&user_id],
        )
        .await?;
    // The invitation reached this person at the address on the row, so
    // accepting it is what verifies the address.
    let updated = transaction
        .query_one(
            &format!(
                "update donat.auth_user set \
                   password_hash = $2, \
                   password_must_change = false, \
                   last_breach_check_at = null, \
                   email_verified = true, \
                   user_alias = coalesce(nullif(user_alias, ''), $3), \
                   sessions_valid_after = clock_timestamp(), \
                   updated_at = now() \
                 where user_id = $1 \
                 returning {COLUMNS}"
            ),
            &[&user_id, &password_hash, &alias],
        )
        .await;
    let row = match updated {
        Ok(row) => row,
        // One password per address. The transaction is abandoned, so the
        // invitation is not spent: it becomes usable once the addresses are
        // sorted out.
        Err(error) if is_unique_violation(&error) => return Ok(Acceptance::EmailTaken),
        Err(error) => return Err(error.into()),
    };
    transaction.commit().await?;
    Ok(Acceptance::Accepted(Box::new(User::from_row(&row))))
}

/// Why a deploy-time command will not touch the row an address resolves to.
#[derive(Debug)]
pub enum EnsureError {
    Database(tokio_postgres::Error),
    /// The only row holding the address is one somebody registered themselves:
    /// nobody has checked that it is theirs. Giving *that* row a role or a
    /// tenant would hand them to whoever typed the address first.
    Unverified {
        user_id: String,
    },
}

impl std::fmt::Display for EnsureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EnsureError::Database(error) => write!(f, "{error}"),
            EnsureError::Unverified { user_id } => write!(
                f,
                "the address belongs to user `{user_id}`, who registered it themselves and whom \
                 nobody has verified; this command will not give that account a role or a \
                 tenant. If it really is theirs, set `email_verified` on the row first; if it \
                 is not, delete the row"
            ),
        }
    }
}

impl std::error::Error for EnsureError {}

impl From<tokio_postgres::Error> for EnsureError {
    fn from(error: tokio_postgres::Error) -> Self {
        EnsureError::Database(error)
    }
}

/// Create the row for `email`, or find the one that is there.
///
/// For the deploy-time `donat auth` commands. An existing row keeps what it
/// has unless a value is given here; it is never re-pointed at another
/// identity, and running this twice is the same as running it once.
async fn ensure(
    transaction: &tokio_postgres::Transaction<'_>,
    email: &str,
    role: Option<&str>,
    user_id: Option<&str>,
    tenant_id: Option<&str>,
) -> Result<String, EnsureError> {
    // One address, one decision at a time: without this, two runs for the
    // same new person would each find nobody and each insert a row.
    transaction
        .execute(
            "select pg_advisory_xact_lock(hashtextextended(lower($1), 0))",
            &[&email],
        )
        .await?;
    let existing = transaction
        .query_opt(
            "select user_id, email_verified from donat.auth_user \
             where lower(user_email) = lower($1) \
             order by email_verified desc, (password_hash is not null) desc, user_id \
             limit 1 for update",
            &[&email],
        )
        .await?;
    match existing {
        Some(row) => {
            let existing_id: String = row.get(0);
            if !row.get::<_, bool>(1) {
                return Err(EnsureError::Unverified {
                    user_id: existing_id,
                });
            }
            transaction
                .execute(
                    "update donat.auth_user set \
                       user_role = coalesce($2, user_role), \
                       tenant_id = coalesce($3, tenant_id), \
                       updated_at = now() \
                     where user_id = $1",
                    &[&existing_id, &role, &tenant_id],
                )
                .await?;
            Ok(existing_id)
        }
        None => Ok(transaction
            .query_one(
                "insert into donat.auth_user (user_id, user_email, user_role, tenant_id, metadata) \
                 values (coalesce($1, gen_random_uuid()::text), lower($2), $3, $4, \
                         '{\"auth_provider\": \"invitation\"}'::jsonb) \
                 returning user_id",
                &[&user_id, &email, &role, &tenant_id],
            )
            .await?
            .get(0)),
    }
}

/// [`ensure`], on its own: `donat auth user`.
pub async fn ensure_user(
    client: &mut tokio_postgres::Client,
    email: &str,
    role: Option<&str>,
    user_id: Option<&str>,
    tenant_id: Option<&str>,
) -> Result<String, EnsureError> {
    let transaction = client.transaction().await?;
    let resolved = ensure(&transaction, email, role, user_id, tenant_id).await?;
    transaction.commit().await?;
    Ok(resolved)
}

/// Create (or find) the row for `email` and the invitation for it:
/// `donat auth invite`.
///
/// One open invitation per person. Running the command again while the
/// last link is still good hands back that link rather than minting a
/// second live one — a deploy step that retries, a provisioner that was
/// woken twice, each print the same secret, and there is one secret to
/// revoke. `expires_in_seconds` bounds a new link's life; without it the
/// table's default (seven days) stands. An existing link keeps its own.
pub async fn invite(
    client: &mut tokio_postgres::Client,
    email: &str,
    role: Option<&str>,
    user_id: Option<&str>,
    tenant_id: Option<&str>,
    expires_in_seconds: Option<u64>,
) -> Result<(String, uuid::Uuid), EnsureError> {
    let transaction = client.transaction().await?;
    let resolved = ensure(&transaction, email, role, user_id, tenant_id).await?;
    let open: Option<String> = transaction
        .query_opt(
            // Only a link that would still let them in: the address it was
            // sent to is still theirs, and they are not blocked — the same
            // conditions accepting it checks. Otherwise a new one is made.
            "select i.id::text from donat.auth_invitation i \
             join donat.auth_user u on u.user_id = i.user_id \
             where i.user_id = $1 and i.purpose = 'invitation' \
               and i.accepted_at is null and i.expires_at > now() \
               and lower(u.user_email) is not distinct from lower(i.email) \
               and not u.blocked \
             order by i.expires_at desc limit 1",
            &[&resolved],
        )
        .await?
        .map(|row| row.get(0));
    let invitation: String = match open {
        Some(id) => id,
        None => {
            let seconds = expires_in_seconds.map(|seconds| seconds as f64);
            transaction
                .query_one(
                    "insert into donat.auth_invitation (user_id, expires_at) \
                     values ($1, now() + coalesce(make_interval(secs => $2), interval '7 days')) \
                     returning id::text",
                    &[&resolved, &seconds],
                )
                .await?
                .get(0)
        }
    };
    transaction.commit().await?;
    Ok((
        resolved,
        invitation
            .parse()
            .expect("the database returned the uuid it generated"),
    ))
}

// ------------------------------------------------------------------ liveness

/// What a session is checked against on every request that carries one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub user_role: Option<String>,
    pub tenant_id: Option<String>,
    pub blocked: bool,
    /// Unix seconds; a session issued before this is refused.
    ///
    /// The second *after* the one the row records. A session's issue time has
    /// one-second resolution, so a session issued in the same second as the
    /// moment sessions were ended cannot be told from one issued just before
    /// it — and the safe reading is that it was.
    pub sessions_valid_after: i64,
}

/// The standing of one user, or `None` when the row is gone.
pub async fn standing(
    client: &deadpool_postgres::Client,
    user_id: &str,
) -> Result<Option<Standing>, Error> {
    let row = client
        .query_opt(
            "select user_role, tenant_id, blocked, \
                    floor(extract(epoch from sessions_valid_after))::bigint + 1 \
             from donat.auth_user where user_id = $1",
            &[&user_id],
        )
        .await?;
    Ok(row.map(|row| Standing {
        user_role: row.get(0),
        tenant_id: row.get(1),
        blocked: row.get(2),
        sessions_valid_after: row.get(3),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(role: Option<&str>, sso_role: Option<&str>) -> User {
        User {
            user_id: "user-1".to_string(),
            sso_user_id: None,
            user_email: None,
            user_alias: None,
            user_role: role.map(str::to_string),
            tenant_id: None,
            blocked: false,
            sessions_valid_from: 1,
            password_must_change: false,
            breach_recheck_due: true,
            sso_role: sso_role.map(str::to_string),
        }
    }

    #[test]
    fn a_role_the_provider_gave_is_not_the_rows_own() {
        // Somebody assigned it here: it stands on its own.
        assert_eq!(
            user(Some("operator"), None).assigned_role(),
            Some("operator")
        );
        // The provider said `staff` and somebody then made them `operator`.
        assert_eq!(
            user(Some("operator"), Some("staff")).assigned_role(),
            Some("operator")
        );
        // The row's role is exactly what the provider last said: it is the
        // provider's, and goes when the provider stops saying it.
        assert_eq!(user(Some("staff"), Some("staff")).assigned_role(), None);
        assert_eq!(user(None, None).assigned_role(), None);
    }

    fn identity(email: Option<&str>, verified: Option<bool>) -> Identity {
        Identity {
            id: "s".to_string(),
            email: email.map(str::to_string),
            email_verified: verified,
            alias: None,
        }
    }

    #[test]
    fn an_address_the_provider_does_not_stand_behind_is_not_recorded() {
        assert_eq!(
            recordable_email(&identity(Some("a@b.test"), Some(true))),
            Some("a@b.test")
        );
        assert_eq!(
            recordable_email(&identity(Some("a@b.test"), None)),
            Some("a@b.test")
        );
        assert_eq!(
            recordable_email(&identity(Some("a@b.test"), Some(false))),
            None
        );
        assert_eq!(recordable_email(&identity(None, Some(true))), None);
    }
}
