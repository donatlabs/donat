//! Data changes (spec 022): `data/<n>-<slug>.sql` documents of a release, run
//! once each, in path order, by the applier — never by a serving process —
//! over [`VARIABLE`], a database role with rights on the application's
//! tables and none on `donat_config`, so what an editor's SQL can do is
//! bounded by the database, whatever it says. `SET ROLE` would not bound it:
//! the SQL could `RESET ROLE`.
//!
//! Run once: a change is recorded `started` in the store before it runs and
//! `done` once its transaction committed. A change left `started` — the
//! applier stopped between the two — is not run again; the release is
//! refused until a person checks and says ([`forget_started`]).

use anyhow::Context;
use sha2::{Digest, Sha256};

use super::Document;

/// Where data changes run: a role that can change the application's tables
/// and cannot reach `donat_config`.
pub const VARIABLE: &str = "DONAT_DATA_CHANGE_DATABASE_URL";

/// A data change the release carries that has not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub path: String,
    pub digest: String,
    pub sql: String,
}

/// Whether a document is a data change.
pub fn is_data_change(path: &str) -> bool {
    path.starts_with("data/") && path.ends_with(".sql") && !path[5..].contains('/')
}

fn digest(sql: &str) -> String {
    let hex: String = Sha256::digest(sql.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256:{hex}")
}

/// What a release's data changes ask, against what has run: the ones still
/// to run, in path order — or why the release is refused (a change that ran
/// and is now different, one left `started`, no [`VARIABLE`]).
pub async fn pending(
    store_url: &str,
    documents: &[Document],
) -> anyhow::Result<Result<Vec<Pending>, Vec<String>>> {
    let mut changes: Vec<&Document> = documents
        .iter()
        .filter(|document| is_data_change(&document.path))
        .collect();
    if changes.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    let client = super::db::connect(store_url).await?;
    let ran: std::collections::HashMap<String, (String, String)> = client
        .query(
            "SELECT path, digest, state FROM donat_config.data_change",
            &[],
        )
        .await
        .context("reading the data changes that ran")?
        .iter()
        .map(|row| (row.get(0), (row.get(1), row.get(2))))
        .collect();
    let mut pending = Vec::new();
    let mut refusals = Vec::new();
    for change in changes {
        let digest = digest(&change.content);
        match ran.get(&change.path) {
            Some((_, state)) if state == "started" => refusals.push(format!(
                "data change `{}` was started and not seen to finish (the applier stopped while it ran); check whether it changed the data, then run `donat config data-change --forget {}` and publish again",
                change.path, change.path
            )),
            Some((ran, _)) if ran != &digest => refusals.push(format!(
                "data change `{}` ran already and is now different; a data change that ran is never changed — add a new one",
                change.path
            )),
            Some(_) => {}
            None => pending.push(Pending {
                path: change.path.clone(),
                digest,
                sql: change.content.clone(),
            }),
        }
    }
    if !pending.is_empty() && std::env::var(VARIABLE).map_or(true, |url| url.is_empty()) {
        refusals.push(format!(
            "the release has data changes and {VARIABLE} is not set: name a database role that may change the application's tables and has no access to donat_config"
        ));
    }
    Ok(if refusals.is_empty() {
        Ok(pending)
    } else {
        Err(refusals)
    })
}

/// What running the data changes came to.
#[derive(Debug)]
pub enum Ran {
    /// Each ran and is recorded `done`.
    Done(Vec<String>),
    /// The release is refused, and why; nothing of the failing change stays.
    Refused(String),
}

/// Run `pending` in order, each in its own transaction over [`VARIABLE`],
/// recorded `started` before and `done` after.
pub async fn run(store_url: &str, release: i64, pending: &[Pending]) -> anyhow::Result<Ran> {
    if pending.is_empty() {
        return Ok(Ran::Done(Vec::new()));
    }
    let data_url = std::env::var(VARIABLE).with_context(|| format!("{VARIABLE} is not set"))?;
    let store = super::db::connect(store_url).await?;
    let mut data = super::db::connect(&data_url)
        .await
        .with_context(|| format!("connecting over {VARIABLE}"))?;
    // The bound is the database's: a role that reaches the store could move
    // the current release or read what the store keeps.
    let reaches: bool = data
        .query_one(
            "SELECT has_schema_privilege(current_user, 'donat_config', 'USAGE')",
            &[],
        )
        .await?
        .get(0);
    if reaches {
        return Ok(Ran::Refused(format!(
            "{VARIABLE} names a role that can reach donat_config; data changes run as one that cannot (no USAGE on the schema)"
        )));
    }
    let mut done = Vec::new();
    for change in pending {
        store
            .execute(
                "INSERT INTO donat_config.data_change (path, digest, release, state) VALUES ($1, $2, $3, 'started')",
                &[&change.path, &change.digest, &release],
            )
            .await?;
        let transaction = data.transaction().await?;
        transaction
            .batch_execute("SET LOCAL lock_timeout = '5s'; SET LOCAL statement_timeout = '300s'")
            .await?;
        let outcome = match transaction.batch_execute(&change.sql).await {
            Ok(()) => transaction.commit().await,
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => {
                store
                    .execute(
                        "UPDATE donat_config.data_change SET state = 'done', at = now() WHERE path = $1",
                        &[&change.path],
                    )
                    .await?;
                done.push(change.path.clone());
            }
            Err(error) => {
                // Rolled back: it did not run, and may run again once fixed.
                store
                    .execute(
                        "DELETE FROM donat_config.data_change WHERE path = $1 AND state = 'started'",
                        &[&change.path],
                    )
                    .await?;
                let said = match error.as_db_error() {
                    Some(db) => db.message().to_string(),
                    None => error.to_string(),
                };
                return Ok(Ran::Refused(format!(
                    "data change `{}` failed and changed nothing: {said}",
                    change.path
                )));
            }
        }
    }
    Ok(Ran::Done(done))
}

/// A person checked a change left `started`: forget it, so the release that
/// carries it runs it again (or, if it did run, they removed it first).
pub async fn forget_started(store_url: &str, path: &str) -> anyhow::Result<bool> {
    let client = super::db::connect(store_url).await?;
    Ok(client
        .execute(
            "DELETE FROM donat_config.data_change WHERE path = $1 AND state = 'started'",
            &[&path],
        )
        .await?
        > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_change_is_a_sql_file_directly_under_data() {
        assert!(is_data_change("data/001-fill-labels.sql"));
        assert!(!is_data_change("data/nested/001.sql"));
        assert!(!is_data_change("data/readme.md"));
        assert!(!is_data_change("databases/x.sql"));
    }
}
