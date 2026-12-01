//! `donat_config` in the deployment's database: written by deploy-time
//! commands in phase 1, read by `serve`, `validate` and `migrate`.

use anyhow::Context;

use super::{Document, digest};

pub(super) async fn connect(database_url: &str) -> anyhow::Result<tokio_postgres::Client> {
    let (client, connection) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to the deployment's database")?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

/// What `init` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Initialized {
    /// Release `n` was written and made current.
    Created(i64),
    /// A current release exists; nothing was written.
    AlreadyCurrent(i64),
}

/// Make `documents` the first release, unless a release is already current.
/// One transaction; the pointer's table is locked so two concurrent runs make
/// one release.
pub async fn init(
    database_url: &str,
    documents: &[Document],
    actor: &str,
) -> anyhow::Result<Initialized> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    transaction
        .batch_execute("LOCK TABLE donat_config.current IN EXCLUSIVE MODE")
        .await
        .context("is `donat migrate` applied? donat_config is missing")?;
    if let Some(row) = transaction
        .query_opt("SELECT release FROM donat_config.current", &[])
        .await?
    {
        transaction.commit().await?;
        return Ok(Initialized::AlreadyCurrent(row.get(0)));
    }
    let number: i64 = transaction
        .query_one(
            "INSERT INTO donat_config.release (digest, created_by) VALUES ($1, $2) RETURNING number",
            &[&digest(documents), &actor],
        )
        .await?
        .get(0);
    for document in documents {
        transaction
            .execute(
                "INSERT INTO donat_config.release_document (release, path, content) VALUES ($1, $2, $3)",
                &[&number, &document.path, &document.content],
            )
            .await
            .with_context(|| format!("storing {}", document.path))?;
    }
    transaction
        .execute(
            "INSERT INTO donat_config.current (release) VALUES ($1)",
            &[&number],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO donat_config.journal (actor, action, release) VALUES ($1, 'initialized', $2)",
            &[&actor, &number],
        )
        .await?;
    transaction.commit().await?;
    Ok(Initialized::Created(number))
}

/// The current release: its number, the digest of the documents read, the
/// documents, and the digest stored with it when that is not the same — the
/// documents were changed after the release was made.
pub struct Current {
    pub number: i64,
    pub digest: String,
    pub stored_digest: Option<String>,
    pub documents: Vec<Document>,
}

/// The current release, or `None` while there is none.
pub async fn current_release(database_url: &str) -> anyhow::Result<Option<Current>> {
    let client = connect(database_url).await?;
    let Some(row) = client
        .query_opt(
            "SELECT r.number, r.digest FROM donat_config.current c
             JOIN donat_config.release r ON r.number = c.release",
            &[],
        )
        .await
        .context("reading donat_config.current; is `donat migrate` applied?")?
    else {
        return Ok(None);
    };
    let number: i64 = row.get(0);
    let documents: Vec<Document> = client
        .query(
            "SELECT path, content FROM donat_config.release_document WHERE release = $1 ORDER BY path",
            &[&number],
        )
        .await?
        .iter()
        .map(|row| Document { path: row.get(0), content: row.get(1) })
        .collect();
    let computed = digest(&documents);
    let stored: String = row.get(1);
    Ok(Some(Current {
        number,
        stored_digest: (stored != computed).then_some(stored),
        digest: computed,
        documents,
    }))
}

/// What to say when a command needs a release and there is none.
pub const NO_CURRENT_RELEASE: &str =
    "no current release: run `donat config init --editor <role>` first";
