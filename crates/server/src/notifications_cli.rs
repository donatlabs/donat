//! `donat notifications forget`: remove one person's bindings (spec 023).
//!
//! A binding is a person's address — a chat — kept for their person, role
//! and tenant, with the codes they asked for and the notices they were owed.
//! No role reads these tables and no HTTP surface manages them, so the person
//! who operates a deployment removes them here, at deploy time, with the
//! database access every other deploy-time step already needs — the family of
//! `donat memory forget` and `donat approvals forget`. `donat memory forget
//! --subject` removes them too, as part of a person's erasure.

use anyhow::{Context, Result};

async fn connect(database_url: &str) -> Result<tokio_postgres::Client> {
    let (client, connection) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to the source database")?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

/// What forgetting one person removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Forgotten {
    pub bindings: u64,
    pub codes: u64,
    pub deliveries: u64,
}

/// Remove, on `client`, everything notifications keep about `subject`: their
/// bindings, with what was still owed to them, their codes, and every delivery
/// that names them. Nothing when the tables are not there.
pub(crate) async fn forget_on(
    client: &impl tokio_postgres::GenericClient,
    subject: &str,
) -> Result<Option<Forgotten>> {
    let present: bool = client
        .query_one(
            "select to_regclass('donat.notification_binding') is not null",
            &[],
        )
        .await
        .context("looking for donat.notification_binding")?
        .get(0);
    if !present {
        return Ok(None);
    }
    let deliveries = client
        .execute(
            "delete from donat.notification_delivery where recipient_subject = $1::text",
            &[&subject],
        )
        .await
        .context("removing the deliveries")?;
    let bindings = client
        .execute(
            "delete from donat.notification_binding where subject = $1::text",
            &[&subject],
        )
        .await
        .context("removing the bindings")?;
    let codes = client
        .execute(
            "delete from donat.notification_code where subject = $1::text",
            &[&subject],
        )
        .await
        .context("removing the codes")?;
    Ok(Some(Forgotten {
        bindings,
        codes,
        deliveries,
    }))
}

/// `donat notifications forget --subject`: remove one person's bindings,
/// codes and deliveries, in every role and tenant. `confirm` has to repeat
/// the subject.
pub async fn forget_subject(
    database_url: &str,
    source: &str,
    subject: &str,
    confirm: Option<&str>,
) -> Result<()> {
    if confirm != Some(subject) {
        anyhow::bail!(
            "`--confirm` has to repeat the subject. A flag that is merely present is a flag \
             that gets pasted."
        );
    }
    let mut client = connect(database_url).await?;
    let tx = client.transaction().await.context("starting the erasure")?;
    let Some(forgotten) = forget_on(&tx, subject).await? else {
        anyhow::bail!(
            "source `{source}` has no donat.notification_binding, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        );
    };
    tx.commit().await.context("finishing the erasure")?;
    println!(
        "Forgot {} binding(s), {} code(s), {} delivery(ies).",
        forgotten.bindings, forgotten.codes, forgotten.deliveries
    );
    Ok(())
}
