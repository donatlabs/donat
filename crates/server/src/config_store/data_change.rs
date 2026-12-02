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

/// What makes a role more than the application's tables' writer — for it or
/// any role it is a member of, inherited or not (`SET ROLE` reaches every
/// one): superuser, bypassing row security, reading or writing the server's
/// files or running its programs, any use of the engine's own schemas
/// (`donat_config`, `donat`), creating anything in any schema (a function a
/// trigger runs as whoever writes the table next).
const REACHES: &str = "
WITH member AS (
    SELECT r.oid, r.rolname, r.rolsuper, r.rolbypassrls
      FROM pg_catalog.pg_roles r
     WHERE pg_catalog.pg_has_role(current_user, r.oid, 'MEMBER')
)
SELECT m.rolname || ' is a superuser' FROM member m WHERE m.rolsuper
UNION ALL
SELECT m.rolname || ' bypasses row security' FROM member m WHERE m.rolbypassrls
UNION ALL
SELECT 'it is a member of ' || m.rolname FROM member m
 WHERE m.rolname IN ('pg_read_server_files', 'pg_write_server_files', 'pg_execute_server_program')
UNION ALL
SELECT m.rolname || ' may use schema ' || n.nspname
  FROM member m, pg_catalog.pg_namespace n
 WHERE n.nspname IN ('donat_config', 'donat')
   AND pg_catalog.has_schema_privilege(m.oid, n.oid, 'USAGE')
UNION ALL
SELECT m.rolname || ' may create in schema ' || n.nspname
  FROM member m, pg_catalog.pg_namespace n
 WHERE pg_catalog.has_schema_privilege(m.oid, n.oid, 'CREATE')
";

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
    let reaches: Vec<String> = data
        .query(REACHES, &[])
        .await
        .context("reading what the data-change role may do")?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if !reaches.is_empty() {
        let more = match reaches.len() {
            0..=3 => String::new(),
            n => format!(" (and {} more)", n - 3),
        };
        return Ok(Ran::Refused(format!(
            "{VARIABLE} names a role that is not bounded to the application's tables: {}{more}; data changes run as a role with none of that",
            reaches
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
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
        // The transaction it runs in, to ask afterwards whether anything of
        // it committed: SQL that says COMMIT ends it part-way.
        let xid: String = transaction
            .query_one("SELECT pg_catalog.pg_current_xact_id()::text", &[])
            .await?
            .get(0);
        let outcome = match transaction.batch_execute(&change.sql).await {
            Ok(()) => transaction.commit().await,
            Err(error) => {
                let _ = transaction.rollback().await;
                Err(error)
            }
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
                // Did any of it commit? Asked on a connection of its own.
                let committed = match super::db::connect(&data_url).await {
                    Ok(asker) => asker
                        .query_one(
                            "SELECT pg_catalog.pg_xact_status($1::text::xid8) = 'committed'",
                            &[&xid],
                        )
                        .await
                        .map(|row| row.get::<_, bool>(0))
                        .ok(),
                    Err(_) => None,
                };
                if committed != Some(false) || error.as_db_error().is_none() {
                    // Part of it may have run: left `started`, never run
                    // again until a person has looked.
                    return Ok(Ran::Refused(format!(
                        "data change `{}` stopped part-way and may have changed data ({}); check, then run `donat config data-change --forget {}` and publish again",
                        change.path, error, change.path
                    )));
                }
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
