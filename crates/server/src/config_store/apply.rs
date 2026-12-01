//! The applier's side of the store (spec 022 phase 3): the release waiting to
//! be decided, and the decision — made current, or refused with the reason.
//! Only `donat apply` calls these; the serving process never moves the
//! current pointer.

use super::Document;
use super::db::connect;

/// The channel serving processes listen on for a new current release.
pub const CURRENT_CHANNEL: &str = "donat_config_current";

/// Who the journal names for what the applier decided.
pub const APPLIER: &str = "applier";

/// The release waiting for the applier, with its documents.
pub async fn queued(database_url: &str) -> anyhow::Result<Option<(i64, Vec<Document>)>> {
    let client = connect(database_url).await?;
    let Some(row) = client
        .query_opt(
            "SELECT number FROM donat_config.release WHERE state = 'queued'",
            &[],
        )
        .await?
    else {
        return Ok(None);
    };
    let number: i64 = row.get(0);
    let documents = client
        .query(
            "SELECT path, content FROM donat_config.release_document WHERE release = $1 ORDER BY path",
            &[&number],
        )
        .await?
        .iter()
        .map(|row| Document { path: row.get(0), content: row.get(1) })
        .collect();
    Ok(Some((number, documents)))
}

/// Make release `number` current, or refuse it with `refusal`; journalled,
/// and — when made current — announced on [`CURRENT_CHANNEL`]. A release no
/// longer queued is left as it is.
pub async fn decide(database_url: &str, number: i64, refusal: Option<&str>) -> anyhow::Result<()> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    transaction
        .batch_execute("LOCK TABLE donat_config.current IN EXCLUSIVE MODE")
        .await?;
    let still_queued = transaction
        .query_opt(
            "SELECT 1 FROM donat_config.release WHERE number = $1 AND state = 'queued' FOR UPDATE",
            &[&number],
        )
        .await?
        .is_some();
    if !still_queued {
        transaction.commit().await?;
        return Ok(());
    }
    match refusal {
        None => {
            transaction
                .execute(
                    "UPDATE donat_config.release SET state = 'applied', decided_at = now() WHERE number = $1",
                    &[&number],
                )
                .await?;
            transaction
                .execute(
                    "INSERT INTO donat_config.current (release) VALUES ($1)
                     ON CONFLICT (singleton) DO UPDATE SET release = EXCLUDED.release",
                    &[&number],
                )
                .await?;
            transaction
                .execute(
                    "INSERT INTO donat_config.journal (actor, action, release) VALUES ($1, 'applied', $2)",
                    &[&APPLIER, &number],
                )
                .await?;
            transaction
                .execute(
                    "SELECT pg_notify($1, $2)",
                    &[&CURRENT_CHANNEL, &number.to_string()],
                )
                .await?;
        }
        Some(refusal) => {
            transaction
                .execute(
                    "UPDATE donat_config.release SET state = 'refused', outcome = $2, decided_at = now() WHERE number = $1",
                    &[&number, &refusal],
                )
                .await?;
            transaction
                .execute(
                    "INSERT INTO donat_config.journal (actor, action, release) VALUES ($1, 'refused', $2)",
                    &[&APPLIER, &number],
                )
                .await?;
        }
    }
    transaction.commit().await?;
    Ok(())
}

/// Say on a release what a serving process found when it tried to serve it,
/// when that could not be done, and journal it: the release stays current,
/// and the process keeps serving the one before and tries again.
pub async fn report_unserved(database_url: &str, number: i64, problem: &str) -> anyhow::Result<()> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    transaction
        .execute(
            "UPDATE donat_config.release SET outcome = $2 WHERE number = $1",
            &[&number, &problem],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO donat_config.journal (actor, action, release) VALUES ('serving process', 'unserved', $1)",
            &[&number],
        )
        .await?;
    transaction.commit().await?;
    Ok(())
}

/// One applier at a time: a session lock held for as long as the returned
/// connection lives. A second applier waits here, and says so.
pub async fn hold_applier_lock(database_url: &str) -> anyhow::Result<tokio_postgres::Client> {
    let client = connect(database_url).await?;
    let key = "donat_config_applier";
    let taken: bool = client
        .query_one(
            "SELECT pg_try_advisory_lock(hashtextextended($1, 0))",
            &[&key],
        )
        .await?
        .get(0);
    if !taken {
        tracing::info!("another applier is running; waiting for it to stop");
        client
            .execute("SELECT pg_advisory_lock(hashtextextended($1, 0))", &[&key])
            .await?;
    }
    Ok(client)
}

/// Say on an applied release what the applier wants known about it — an
/// index it did not build — without changing what it decided.
pub async fn note(database_url: &str, number: i64, text: &str) -> anyhow::Result<()> {
    let client = connect(database_url).await?;
    client
        .execute(
            "UPDATE donat_config.release SET outcome = $2 WHERE number = $1",
            &[&number, &text],
        )
        .await?;
    Ok(())
}
