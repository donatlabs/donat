//! `donat approvals list` and `donat approvals forget`.
//!
//! A call that waited for a person's approval is kept in
//! `donat.approval_request`, with the session of the person who asked. No
//! role reads that table and no HTTP surface manages it, so the person who
//! operates a deployment reads and removes its rows here, at deploy time, with
//! the database access every other deploy-time step already needs — the
//! family of `donat memory` and `donat tenancy erase`. None of these commands
//! decides a request, changes a permission, a role or the metadata.
//!
//! `list` reads; what a call was made with may be a person's data, so it is
//! printed only when asked for. `forget --expired` runs the engine's sweep
//! once, for a database no engine sweeps any more — a deployment that removed
//! every `approval:`. `forget --subject` removes everything one person asked,
//! in every role and tenant — or one tenant, with `--tenant` — and clears
//! their name from what they decided: the erasure of a person.

use anyhow::{Context, Result};
use serde_json::Value as Json;
use uuid::Uuid;

/// Which requests a listing is about. Each part narrows; none is required.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub role: Option<String>,
    pub subject: Option<String>,
    pub tenant: Option<String>,
    pub status: Option<String>,
}

async fn connect(database_url: &str) -> Result<tokio_postgres::Client> {
    let (client, connection) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to the source database")?;
    // The connection task ends when the client is dropped at the end of the
    // command; a CLI process exits immediately afterwards.
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

/// Connect to `source`'s database and make sure it holds the table: saying
/// which command creates it beats a missing-relation error.
async fn store(database_url: &str, source: &str) -> Result<tokio_postgres::Client> {
    let client = connect(database_url).await?;
    let present: bool = client
        .query_one(
            "select to_regclass('donat.approval_request') is not null",
            &[],
        )
        .await
        .context("looking for donat.approval_request")?
        .get(0);
    if !present {
        anyhow::bail!(
            "source `{source}` has no donat.approval_request, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        );
    }
    Ok(client)
}

/// A value as one line of a terminal: a control character is shown as its
/// escape. A subject or a tenant is whatever a token said.
fn printable(value: &str) -> String {
    value
        .chars()
        .flat_map(|ch| {
            if ch.is_control() {
                ch.escape_default().collect::<Vec<_>>()
            } else {
                vec![ch]
            }
        })
        .collect()
}

/// `donat approvals list`: the requests the table holds, the most recent
/// first, a page at a time. Read-only. A waiting request past its expiry is
/// listed as expired, as every tool reports it.
pub async fn list(
    database_url: &str,
    source: &str,
    filter: &Filter,
    limit: i64,
    offset: i64,
    with_arguments: bool,
) -> Result<()> {
    let client = store(database_url, source).await?;
    const STATUS: &str =
        "case when status = 'pending' and expires_at <= now() then 'expired' else status end";
    let which = format!(
        "
  from donat.approval_request
 where ($1::text is null or requester_role = $1::text)
   and ($2::text is null or requester_subject = $2::text)
   and ($3::text is null or tenant = $3::text)
   and ($4::text is null or {STATUS} = $4::text)"
    );
    let total: i64 = client
        .query_one(
            &format!("select count(*){which}"),
            &[
                &filter.role,
                &filter.subject,
                &filter.tenant,
                &filter.status,
            ],
        )
        .await
        .context("counting the requests")?
        .get(0);
    let timestamp = |column: &str| {
        format!("to_char({column} at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
    };
    let rows = client
        .query(
            &format!(
                "select id, tool, arguments, requester_role, requester_subject, tenant,
                        {STATUS} as status, {created} as created, {expires} as expires,
                        {decided} as decided, decider_role, decider_subject{which}
                  order by created_at desc, id
                  limit $5::bigint offset $6::bigint",
                created = timestamp("created_at"),
                expires = timestamp("expires_at"),
                decided = timestamp("decided_at"),
            ),
            &[
                &filter.role,
                &filter.subject,
                &filter.tenant,
                &filter.status,
                &limit.max(0),
                &offset.max(0),
            ],
        )
        .await
        .context("reading the requests")?;
    if rows.is_empty() {
        println!("No requests found.");
        return Ok(());
    }
    for row in &rows {
        println!("{}", row.get::<_, Uuid>("id"));
        println!("  tool       {}", printable(row.get("tool")));
        println!(
            "  asked by   {} {}",
            printable(row.get("requester_role")),
            printable(row.get("requester_subject"))
        );
        let tenant: &str = row.get("tenant");
        if !tenant.is_empty() {
            println!("  tenant     {}", printable(tenant));
        }
        println!("  status     {}", row.get::<_, &str>("status"));
        println!("  requested  {}", row.get::<_, &str>("created"));
        println!("  expires    {}", row.get::<_, &str>("expires"));
        if let Some(decided) = row.get::<_, Option<&str>>("decided") {
            println!(
                "  decided    {decided} by {} {}",
                printable(row.get::<_, Option<&str>>("decider_role").unwrap_or("")),
                printable(row.get::<_, Option<&str>>("decider_subject").unwrap_or(""))
            );
        }
        if with_arguments {
            // As the call sent them: compact JSON, on one line.
            println!("  arguments  {}", row.get::<_, Json>("arguments"));
        }
    }
    let first = offset.max(0) + 1;
    let last = offset.max(0) + i64::try_from(rows.len()).unwrap_or(i64::MAX);
    println!("\nShowing {first}-{last} of {total} requests.");
    Ok(())
}

/// `donat approvals forget --subject`: remove everything one person asked, in
/// every role — and every tenant, or only `tenant` — decided or not, and clear
/// their name from every request they decided there: who decided is then
/// recorded by role alone. The two are one transaction. `confirm` has to
/// repeat the subject.
///
/// A request's arguments, a rejection's reason and a call's result are what
/// somebody wrote or the call returned; whether they name the person is not
/// something the engine can tell, so they go with the request they belong to
/// — removed when the person asked it, kept when the person only decided it.
pub async fn forget_subject(
    database_url: &str,
    source: &str,
    subject: &str,
    tenant: Option<&str>,
    confirm: Option<&str>,
) -> Result<()> {
    if confirm != Some(subject) {
        anyhow::bail!(
            "`--confirm` has to repeat the subject. A flag that is merely present is a flag \
             that gets pasted."
        );
    }
    let mut client = store(database_url, source).await?;
    let tx = client.transaction().await.context("starting the erasure")?;
    let forgotten = tx
        .execute(
            "delete from donat.approval_request
              where requester_subject = $1::text and ($2::text is null or tenant = $2::text)",
            &[&subject, &tenant],
        )
        .await
        .context("removing the requests")?;
    let cleared = tx
        .execute(
            "update donat.approval_request set decider_subject = null
              where decider_subject = $1::text and ($2::text is null or tenant = $2::text)",
            &[&subject, &tenant],
        )
        .await
        .context("clearing the person from what they decided")?;
    tx.commit().await.context("finishing the erasure")?;
    println!("Forgot {forgotten} request(s). Cleared the decider of {cleared}.");
    Ok(())
}

/// `donat approvals forget --expired`: what the engine's sweep does, once —
/// mark waiting requests past their expiry expired, and remove what was
/// decided or expired more than thirty days ago. Nothing waiting and not
/// expired is touched.
pub async fn forget_expired(database_url: &str, source: &str) -> Result<()> {
    let client = store(database_url, source).await?;
    let crate::mcp::SweptApprovals { expired, removed } =
        crate::mcp::remove_expired_approvals(&client, || false)
            .await
            .context("sweeping the requests")?;
    println!("Swept: {expired} expired, {removed} removed.");
    Ok(())
}
