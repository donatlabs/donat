//! The source-local credential table.
//!
//! Credential state lives in the same Postgres source as the Process that uses
//! the connector instance, so a credential and the work that needs it commit
//! against the same database and there is no second store to keep in step.
//!
//! Nothing in this module opens a sealed value. It moves opaque byte strings
//! in and out of columns, which is why its types can be `Debug`-printed in a
//! diagnostic without leaking anything — the sealed columns are still redacted,
//! because a ciphertext in a log is a ciphertext an attacker gets to keep.
//!
//! A row is a connector instance's or a deployment-held upstream's when
//! `holder` and `holder_tenant` are empty, and one person's upstream
//! credential otherwise (spec 021 §3). Every statement here names all six key
//! columns, so a person's row is never read, rotated or deleted in place of the
//! deployment's, or another person's.

use std::fmt;

use chrono::{DateTime, Utc};
use tokio_postgres::{GenericClient, Row};

use super::keys::CredentialIdentity;

/// One stored credential, exactly as the columns hold it.
pub struct CredentialRow {
    pub identity: CredentialIdentity,
    pub access_token_sealed: Vec<u8>,
    pub access_expires_at: DateTime<Utc>,
    pub refresh_token_sealed: Option<Vec<u8>>,
    pub scopes: Vec<String>,
    pub rotated_at: DateTime<Utc>,
    pub rotation_count: i64,
    /// Set once the provider refused the refresh token. The row is kept.
    pub unusable_reason: Option<String>,
}

impl fmt::Debug for CredentialRow {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CredentialRow")
            .field("identity", &self.identity)
            .field("access_token_sealed", &"redacted")
            .field("access_expires_at", &self.access_expires_at)
            .field("refresh_token_sealed", &self.refresh_token_sealed.is_some())
            .field("scopes", &self.scopes)
            .field("rotated_at", &self.rotated_at)
            .field("rotation_count", &self.rotation_count)
            .field("unusable_reason", &self.unusable_reason)
            .finish()
    }
}

impl CredentialRow {
    fn from_row(row: &Row) -> Self {
        Self {
            identity: CredentialIdentity {
                source: row.get("source"),
                connector: row.get("connector"),
                instance: row.get("instance"),
                subject: row.get("subject"),
                token_origin: row.get("token_origin"),
                holder_tenant: row.get("holder_tenant"),
                holder: row.get("holder"),
            },
            access_token_sealed: row.get("access_token"),
            access_expires_at: row.get("access_expires_at"),
            refresh_token_sealed: row.get("refresh_token"),
            scopes: row.get("scopes"),
            rotated_at: row.get("rotated_at"),
            rotation_count: row.get("rotation_count"),
            unusable_reason: row.get("unusable_reason"),
        }
    }
}

/// What an operator is allowed to see. There is no column here that a secret
/// could hide in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialSummary {
    pub connector: String,
    pub instance: String,
    pub subject: String,
    /// The person a per-person upstream credential is used for; empty for a
    /// deployment's.
    pub holder: String,
    /// That person's tenant; empty for a deployment's.
    pub holder_tenant: String,
    pub scopes: Vec<String>,
    pub token_origin: String,
    pub access_expires_at: DateTime<Utc>,
    pub rotated_at: DateTime<Utc>,
    pub rotation_count: i64,
    pub unusable_reason: Option<String>,
}

const COLUMNS: &str = "source, connector, instance, subject, holder_tenant, holder, access_token, \
                       access_expires_at, refresh_token, scopes, token_origin, rotated_at, \
                       rotation_count, unusable_reason";

/// The one row of an identity: parameters `$1`–`$6`.
const ONE_ROW: &str = "source = $1 AND connector = $2 AND instance = $3 AND subject = $4 \
                       AND holder_tenant = $5 AND holder = $6";

/// Read one credential without taking a lock. This is the fast path: an access
/// token that is comfortably fresh needs no transaction at all.
pub async fn read<C: GenericClient>(
    client: &C,
    identity: &CredentialIdentity,
) -> Result<Option<CredentialRow>, tokio_postgres::Error> {
    let row = client
        .query_opt(
            &format!("SELECT {COLUMNS} FROM donat.connector_credential WHERE {ONE_ROW}"),
            &[
                &identity.source,
                &identity.connector,
                &identity.instance,
                &identity.subject,
                &identity.holder_tenant,
                &identity.holder,
            ],
        )
        .await?;
    Ok(row.as_ref().map(CredentialRow::from_row))
}

/// Read one credential *and hold it* until the surrounding transaction ends.
///
/// This is the entire single-flight mechanism. Under READ COMMITTED a
/// `SELECT … FOR UPDATE` that blocks on another transaction's lock re-reads
/// the row after that transaction commits, so the second claimer observes the
/// first one's refresh and does not perform a second exchange. It works across
/// processes and across binaries, which an in-process cache does not.
///
/// The surrounding transaction must be READ COMMITTED (Postgres' default): a
/// REPEATABLE READ transaction would abort here with a serialization failure
/// instead of seeing the new token.
pub async fn lock<C: GenericClient>(
    transaction: &C,
    identity: &CredentialIdentity,
) -> Result<Option<CredentialRow>, tokio_postgres::Error> {
    let row = transaction
        .query_opt(
            &format!("SELECT {COLUMNS} FROM donat.connector_credential WHERE {ONE_ROW} FOR UPDATE"),
            &[
                &identity.source,
                &identity.connector,
                &identity.instance,
                &identity.subject,
                &identity.holder_tenant,
                &identity.holder,
            ],
        )
        .await?;
    Ok(row.as_ref().map(CredentialRow::from_row))
}

/// Write the first credential for one identity, or replace it wholesale after
/// a fresh authorization.
///
/// A re-authorization resets `rotation_count` and clears any unusable mark:
/// this is a new grant, not a rotation of the old one.
#[allow(clippy::too_many_arguments)]
pub async fn upsert<C: GenericClient>(
    client: &C,
    identity: &CredentialIdentity,
    access_token_sealed: &[u8],
    access_expires_at: DateTime<Utc>,
    refresh_token_sealed: Option<&[u8]>,
    scopes: &[String],
) -> Result<(), tokio_postgres::Error> {
    let refresh: Option<&[u8]> = refresh_token_sealed;
    client
        .execute(
            "INSERT INTO donat.connector_credential (
                 source, connector, instance, subject, holder_tenant, holder,
                 access_token, access_expires_at, refresh_token, scopes,
                 token_origin, rotated_at, rotation_count
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), 0)
             ON CONFLICT (source, connector, instance, holder_tenant, holder, subject) DO UPDATE SET
                 access_token = excluded.access_token,
                 access_expires_at = excluded.access_expires_at,
                 refresh_token = excluded.refresh_token,
                 scopes = excluded.scopes,
                 token_origin = excluded.token_origin,
                 rotated_at = now(),
                 rotation_count = 0,
                 unusable_reason = NULL,
                 unusable_at = NULL",
            &[
                &identity.source,
                &identity.connector,
                &identity.instance,
                &identity.subject,
                &identity.holder_tenant,
                &identity.holder,
                &access_token_sealed,
                &access_expires_at,
                &refresh,
                &scopes,
                &identity.token_origin,
            ],
        )
        .await?;
    Ok(())
}

/// Commit a rotation and hand back exactly the bytes the row now holds.
///
/// `RETURNING` is the point: the value the caller goes on to use is the value
/// the database wrote, not a copy of what the provider said. Combined with the
/// caller committing before it opens them, that is what makes "the new refresh
/// token is committed before it is used" structural.
///
/// A `None` `refresh_token_sealed` leaves the stored one in place: a provider
/// that does not rotate simply keeps the token it already issued.
pub async fn rotate<C: GenericClient>(
    transaction: &C,
    identity: &CredentialIdentity,
    access_token_sealed: &[u8],
    access_expires_at: DateTime<Utc>,
    refresh_token_sealed: Option<&[u8]>,
    scopes: &[String],
) -> Result<Vec<u8>, tokio_postgres::Error> {
    let refresh: Option<&[u8]> = refresh_token_sealed;
    let row = transaction
        .query_one(
            &format!(
                "UPDATE donat.connector_credential SET
                     access_token = $7,
                     access_expires_at = $8,
                     refresh_token = COALESCE($9, refresh_token),
                     scopes = $10,
                     rotated_at = now(),
                     rotation_count = rotation_count + 1
                 WHERE {ONE_ROW}
                 RETURNING access_token"
            ),
            &[
                &identity.source,
                &identity.connector,
                &identity.instance,
                &identity.subject,
                &identity.holder_tenant,
                &identity.holder,
                &access_token_sealed,
                &access_expires_at,
                &refresh,
                &scopes,
            ],
        )
        .await?;
    Ok(row.get(0))
}

/// Mark a credential the provider refused. The row is kept so an operator can
/// see what happened; it is never refreshed again.
pub async fn mark_unusable<C: GenericClient>(
    transaction: &C,
    identity: &CredentialIdentity,
    reason: &str,
) -> Result<(), tokio_postgres::Error> {
    transaction
        .execute(
            &format!(
                "UPDATE donat.connector_credential
                 SET unusable_reason = $7, unusable_at = now()
                 WHERE {ONE_ROW}"
            ),
            &[
                &identity.source,
                &identity.connector,
                &identity.instance,
                &identity.subject,
                &identity.holder_tenant,
                &identity.holder,
                &reason,
            ],
        )
        .await?;
    Ok(())
}

/// Everything an operator may list, for one source.
pub async fn list<C: GenericClient>(
    client: &C,
    source: &str,
) -> Result<Vec<CredentialSummary>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT connector, instance, subject, holder, holder_tenant, scopes, token_origin, \
                    access_expires_at, rotated_at, rotation_count, unusable_reason
             FROM donat.connector_credential
             WHERE source = $1
             ORDER BY connector, instance, holder_tenant, holder, subject",
            &[&source],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| CredentialSummary {
            connector: row.get("connector"),
            instance: row.get("instance"),
            subject: row.get("subject"),
            holder: row.get("holder"),
            holder_tenant: row.get("holder_tenant"),
            scopes: row.get("scopes"),
            token_origin: row.get("token_origin"),
            access_expires_at: row.get("access_expires_at"),
            rotated_at: row.get("rotated_at"),
            rotation_count: row.get("rotation_count"),
            unusable_reason: row.get("unusable_reason"),
        })
        .collect())
}

/// The provider accounts the deployment holds for one connector instance (or
/// deployment-held upstream): its rows with no holder.
///
/// The request path needs this because an activity names an *instance*, and the
/// credential row is keyed by instance plus the provider's own account. Spec
/// 011 §9 keeps one instance to one account, so the expected answer is exactly
/// one; returning the list rather than an `Option` lets the caller say which of
/// "none" and "more than one" it found.
pub async fn subjects<C: GenericClient>(
    client: &C,
    source: &str,
    connector: &str,
    instance: &str,
) -> Result<Vec<String>, tokio_postgres::Error> {
    subjects_of(client, source, connector, instance, "", "").await
}

/// The provider accounts one holder has for one instance: the deployment's
/// when `holder_tenant` and `holder` are empty, else one person's in one
/// tenant. One account per holder, as one per instance before.
pub async fn subjects_of<C: GenericClient>(
    client: &C,
    source: &str,
    connector: &str,
    instance: &str,
    holder_tenant: &str,
    holder: &str,
) -> Result<Vec<String>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT subject FROM donat.connector_credential
             WHERE source = $1 AND connector = $2 AND instance = $3
               AND holder_tenant = $4 AND holder = $5
             ORDER BY subject",
            &[&source, &connector, &instance, &holder_tenant, &holder],
        )
        .await?;
    Ok(rows.iter().map(|row| row.get("subject")).collect())
}

/// Delete one credential. Returns whether a row was there.
pub async fn delete<C: GenericClient>(
    client: &C,
    identity: &CredentialIdentity,
) -> Result<bool, tokio_postgres::Error> {
    let deleted = client
        .execute(
            &format!("DELETE FROM donat.connector_credential WHERE {ONE_ROW}"),
            &[
                &identity.source,
                &identity.connector,
                &identity.instance,
                &identity.subject,
                &identity.holder_tenant,
                &identity.holder,
            ],
        )
        .await?;
    Ok(deleted > 0)
}

/// Delete every row one holder has for one instance — a person disconnecting
/// their own account at an upstream (ADR api-surfaces/033). The holder is never
/// empty here: a deployment's row is not a person's to remove.
pub async fn delete_holder<C: GenericClient>(
    client: &C,
    source: &str,
    connector: &str,
    instance: &str,
    holder_tenant: &str,
    holder: &str,
) -> Result<u64, tokio_postgres::Error> {
    if holder.is_empty() {
        return Ok(0);
    }
    client
        .execute(
            "DELETE FROM donat.connector_credential
             WHERE source = $1 AND connector = $2 AND instance = $3
               AND holder_tenant = $4 AND holder = $5",
            &[&source, &connector, &instance, &holder_tenant, &holder],
        )
        .await
}

/// The instances among `instances` one holder has a usable credential for,
/// each with the provider account (`subject`) it is — what
/// `describe_upstreams` says of a person's own accounts, in one statement.
pub async fn connected_accounts<C: GenericClient>(
    client: &C,
    source: &str,
    connector: &str,
    instances: &[String],
    holder_tenant: &str,
    holder: &str,
) -> Result<Vec<(String, String)>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT instance, subject FROM donat.connector_credential
             WHERE source = $1 AND connector = $2 AND instance = ANY($3)
               AND holder_tenant = $4 AND holder = $5 AND unusable_reason IS NULL
             ORDER BY instance, subject",
            &[&source, &connector, &instances, &holder_tenant, &holder],
        )
        .await?;
    Ok(rows.iter().map(|row| (row.get(0), row.get(1))).collect())
}
